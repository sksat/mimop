//! Fault step F2 — CPU-level guarantees behind precise BusFault / UNALIGNED
//! / DIVBYZERO / STKOF.
//!
//! These tests drive `execute_one` on a `MockBus` wrapped by [`ScbBus`]
//! (which answers the two SCB registers the executor reads over the bus:
//! CCR for UNALIGN_TRP / DIV_0_TRP / STKOFHFNMIGN and CPACR for the FPU
//! gate) and pin:
//!
//! * no partial commit: a multi-access instruction (STM / PUSH / STRD /
//!   LDM / VPUSH / VSTM / split unaligned STR) whose *later* access faults
//!   performs **no** bus access at all (every access is preflighted with
//!   `BusAccessor::probe`), and leaves registers / base / SP untouched;
//! * UNALIGNED: always-aligned instructions (LDRD / LDM / LDREX / VLDR)
//!   report `BusError::Alignment` regardless of CCR.UNALIGN_TRP; plain
//!   LDR / STRH split when UNALIGN_TRP = 0 and trap when it is 1;
//! * DIVBYZERO: SDIV / UDIV by zero give 0 with DIV_0_TRP = 0 and fault
//!   (without writing Rd) with DIV_0_TRP = 1;
//! * STKOF: MSPLIM / PSPLIM via MRS / MSR; an SP write below the active
//!   limit faults without retiring (SP unchanged, nothing stored); MSR MSP
//!   is not limit-checked;
//! * instruction-fetch bus errors are reported as `FetchError`.
//!
//! Encodings from `arm-none-eabi-as -mcpu=cortex-m33 -mthumb`.

use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, MockBus};
use essiun_rp2350::cpu::coproc::CoprocPorts;
use essiun_rp2350::cpu::decode_cache::DecodeCache;
use essiun_rp2350::cpu::execute::{CpuError, execute_one, execute_one_cached};
use essiun_rp2350::cpu::state::{CpuState, ExecMode, Registers};

const BASE: u32 = 0x2000_0000;
const SIZE: u32 = 0x4_2000;
const END: u32 = BASE + SIZE;
const SP: u32 = 0x2004_0000;
const DATA: u32 = 0x2000_1000;

const CCR: u32 = 0xE000_ED14;
const CPACR: u32 = 0xE000_ED88;
const FPDSCR: u32 = 0xE000_EF3C;
const UNALIGN_TRP: u32 = 1 << 3;
const DIV_0_TRP: u32 = 1 << 4;
const STKOFHFNMIGN: u32 = 1 << 10;

/// `MockBus` plus the SCB registers the executor reads over the bus.
struct ScbBus {
    mem: MockBus,
    ccr: u32,
    cpacr: u32,
    fpdscr: u32,
    read_fault: Option<u32>,
    write_fault: Option<u32>,
    /// Accesses that reached the MMIO window (`MMIO..MMIO + 0x100`).
    mmio_log: Vec<(BusAccessKind, u32)>,
}

/// A device window that, like `SystemBus` routing to a peripheral, accepts
/// word accesses at *any* offset (it does not check alignment itself), so
/// only the executor's own MemA check can raise UNALIGNED there.
const MMIO: u32 = 0xD000_0000;

fn in_mmio(address: u32) -> bool {
    (MMIO..MMIO + 0x100).contains(&address)
}

impl ScbBus {
    fn scb(&self, address: u32) -> Option<u32> {
        match address {
            CCR => Some(self.ccr),
            CPACR => Some(self.cpacr),
            FPDSCR => Some(self.fpdscr),
            _ => None,
        }
    }
}

impl BusAccessor<()> for ScbBus {
    fn read8(&mut self, ctx: &(), address: u32) -> Result<u8, BusError> {
        self.mem.read8(ctx, address)
    }
    fn read16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
        self.mem.read16(ctx, address)
    }
    fn read32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
        if self.read_fault == Some(address) {
            return Err(BusError::Unmapped { address });
        }
        if in_mmio(address) {
            self.mmio_log.push((BusAccessKind::Read, address));
            return Ok(0x1234_5678);
        }
        match self.scb(address) {
            Some(v) => Ok(v),
            None => self.mem.read32(ctx, address),
        }
    }
    fn write8(&mut self, ctx: &(), address: u32, value: u8) -> Result<(), BusError> {
        self.mem.write8(ctx, address, value)
    }
    fn write16(&mut self, ctx: &(), address: u32, value: u16) -> Result<(), BusError> {
        self.mem.write16(ctx, address, value)
    }
    fn write32(&mut self, ctx: &(), address: u32, value: u32) -> Result<(), BusError> {
        if self.write_fault == Some(address) {
            return Err(BusError::Unmapped { address });
        }
        if in_mmio(address) {
            self.mmio_log.push((BusAccessKind::Write, address));
            return Ok(());
        }
        self.mem.write32(ctx, address, value)
    }
    fn probe(
        &self,
        ctx: &(),
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if in_mmio(address) {
            return Ok(());
        }
        self.mem.probe(ctx, address, width, kind)
    }
}

fn setup(halfwords: &[u16]) -> (CpuState, ScbBus) {
    let mut mem = MockBus::new(BASE, SIZE as usize);
    for (i, hw) in halfwords.iter().enumerate() {
        mem.load(BASE + 2 * i as u32, &hw.to_le_bytes());
    }
    let state = CpuState {
        reg: {
            let mut reg = Registers::default();
            reg.set_sp_main(SP);
            reg.set_lr(0x1111_1111);
            reg.set_pc(BASE);
            reg
        },
        ..Default::default()
    };
    let bus = ScbBus {
        mem,
        ccr: 0x0000_0201,
        cpacr: 0x00F0_0000,
        fpdscr: 0,
        read_fault: None,
        write_fault: None,
        mmio_log: Vec::new(),
    };
    (state, bus)
}

/// Data accesses (anything but the instruction fetch at `BASE..BASE+0x100`)
/// the last `execute_one` performed.
fn data_accesses(bus: &ScbBus) -> Vec<(BusAccessKind, u32)> {
    bus.mem
        .access_log()
        .iter()
        .filter(|a| !(BASE..BASE + 0x100).contains(&a.address))
        .map(|a| (a.kind, a.address))
        .collect()
}

/// Execute one instruction expecting `err`; assert that it did not retire
/// (registers identical) and made no data access at all.
fn expect_fault_no_side_effects(state: &mut CpuState, bus: &mut ScbBus, err: CpuError) {
    expect_named_fault_no_side_effects(state, bus, err, "");
}

/// [`expect_fault_no_side_effects`] naming the case in every assert.
fn expect_named_fault_no_side_effects(
    state: &mut CpuState,
    bus: &mut ScbBus,
    err: CpuError,
    name: &str,
) {
    let before = state.reg.clone();
    bus.mem.clear_log();
    assert_eq!(execute_one(state, bus, &()).unwrap_err(), err, "{name}");
    assert_eq!(state.reg.r, before.r, "{name}: core registers changed");
    assert_eq!(state.reg.sp_main(), before.sp_main(), "{name}: MSP changed");
    assert_eq!(
        state.reg.sp_process(),
        before.sp_process(),
        "{name}: PSP changed"
    );
    assert_eq!(state.reg.lr(), before.lr(), "{name}: LR changed");
    assert_eq!(state.reg.pc(), before.pc(), "{name}: PC moved");
    assert_eq!(state.reg.s, before.s, "{name}: S registers changed");
    assert_eq!(
        state.reg.control(),
        before.control(),
        "{name}: CONTROL changed"
    );
    assert_eq!(
        data_accesses(bus),
        vec![],
        "{name}: a faulting instruction touched memory"
    );
}

fn unmapped(address: u32) -> CpuError {
    CpuError::BusError(BusError::Unmapped { address })
}

fn misaligned(address: u32, width: AccessWidth) -> CpuError {
    CpuError::BusError(BusError::Alignment { address, width })
}

// ---------------------------------------------------------------------------
// Precise BusFault: no partial commit
// ---------------------------------------------------------------------------

#[test]
fn stm_whose_third_word_is_unmapped_writes_nothing() {
    let (mut s, mut bus) = setup(&[0xC00E]); // stmia r0!, {r1, r2, r3}
    s.r[0] = END - 8;
    s.r[1] = 0xAA;
    s.r[2] = 0xBB;
    s.r[3] = 0xCC;
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
    assert_eq!(bus.mem.peek_u32(END - 8), 0);
    assert_eq!(bus.mem.peek_u32(END - 4), 0);
}

#[test]
fn push_crossing_the_end_of_memory_writes_nothing() {
    let (mut s, mut bus) = setup(&[0xB40F]); // push {r0, r1, r2, r3}
    s.set_sp_main(END + 8);
    s.r[0] = 1;
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
    assert_eq!(bus.mem.peek_u32(END - 8), 0);
}

#[test]
fn push_w_crossing_the_end_of_memory_writes_nothing() {
    let (mut s, mut bus) = setup(&[0xE92D, 0x4FF0]); // push.w {r4-r11, lr}
    s.set_sp_main(END + 4);
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
}

#[test]
fn strd_whose_second_word_is_unmapped_writes_nothing() {
    let (mut s, mut bus) = setup(&[0xE9C0, 0x1200]); // strd r1, r2, [r0]
    s.r[0] = END - 4;
    s.r[1] = 0x1234;
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
    assert_eq!(bus.mem.peek_u32(END - 4), 0);
}

#[test]
fn faulting_strex_restores_the_local_monitor() {
    // ldrex r0, [r1]; strex r2, r0, [r1]. The failed exclusive write
    // happens after STREX clears the local monitor.
    let (mut s, mut bus) = setup(&[0xE851, 0x0F00, 0xE841, 0x0200]);
    s.r[1] = DATA;
    bus.mem.load(DATA, &41u32.to_le_bytes());
    execute_one(&mut s, &mut bus, &()).unwrap();
    let reserved = s.local_monitor;
    assert!(reserved.is_some());

    bus.write_fault = Some(DATA);
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(DATA));
    assert_eq!(s.local_monitor, reserved);

    bus.write_fault = None;
    s.r[0] = 42;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.r[2], 0, "the original reservation still permits STREX");
    assert_eq!(bus.mem.peek_u32(DATA), 42);
}

#[test]
fn ldm_whose_third_word_is_unmapped_reads_nothing_and_keeps_the_base() {
    let (mut s, mut bus) = setup(&[0xC80E]); // ldmia r0!, {r1, r2, r3}
    s.r[0] = END - 8;
    bus.mem.load(END - 8, &0x55u32.to_le_bytes());
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
}

#[test]
fn vpush_crossing_the_end_of_memory_writes_nothing() {
    let (mut s, mut bus) = setup(&[0xED2D, 0x0A04]); // vpush {s0-s3}
    s.set_sp_main(END + 8);
    s.s[0] = 0x3F80_0000;
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
    assert_eq!(s.control() & 0x04, 0, "FPCA not set by a faulting VPUSH");
}

#[test]
fn vldm_whose_last_word_is_unmapped_keeps_s_registers_and_base() {
    let (mut s, mut bus) = setup(&[0xECB0, 0x0A04]); // vldmia r0!, {s0-s3}
    s.r[0] = END - 12;
    bus.mem.load(END - 12, &0x4000_0000u32.to_le_bytes());
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
}

#[test]
fn vldm_read_failure_after_first_word_restores_fp_registers() {
    // The probe succeeds, but the second read fails after S0 was loaded.
    let (mut s, mut bus) = setup(&[0xECB0, 0x0A02]); // vldmia r0!, {s0-s1}
    s.r[0] = DATA;
    s.s[0] = 0x1111_1111;
    s.s[1] = 0x2222_2222;
    s.fpscr = 0x0800_0000;
    s.set_control(0x04);
    bus.mem.load(DATA, &0x3F80_0000u32.to_le_bytes());
    bus.read_fault = Some(DATA + 4);
    let before = s.reg.clone();
    assert_eq!(execute_one(&mut s, &mut bus, &()), Err(unmapped(DATA + 4)));
    assert_eq!(data_accesses(&bus), vec![(BusAccessKind::Read, DATA)]);
    assert_eq!(s.reg, before);
}

#[test]
fn fp_context_initialization_then_vldr_fault_restores_fpscr_and_control() {
    let (mut s, mut bus) = setup(&[0xED91, 0x0A00]); // vldr s0, [r1]
    s.r[1] = END;
    s.s[0] = 0x1234_5678;
    s.fpscr = 0x0800_0000;
    bus.fpdscr = 0x0100_0000;
    let before = s.reg.clone();
    assert_eq!(execute_one(&mut s, &mut bus, &()), Err(unmapped(END)));
    assert_eq!(s.reg, before);
}

#[test]
fn faulting_non_vfp_pop_restores_integer_registers_sp_and_apsr() {
    let (mut s, mut bus) = setup(&[0xBC0F]); // pop {r0-r3}
    s.set_sp_main(DATA);
    s.r[0] = 0x1111_1111;
    s.r[1] = 0x2222_2222;
    s.reg.apsr.n = true;
    s.reg.apsr.c = true;
    bus.mem.load(DATA, &0x3333_3333u32.to_le_bytes());
    bus.read_fault = Some(DATA + 4);
    let before = s.reg.clone();
    assert_eq!(execute_one(&mut s, &mut bus, &()), Err(unmapped(DATA + 4)));
    assert_eq!(data_accesses(&bus), vec![(BusAccessKind::Read, DATA)]);
    assert_eq!(s.reg, before);
}

#[test]
fn multi_word_loads_and_stores_crossing_the_end_touch_nothing() {
    for (code, name, reg, addr) in [
        (&[0xED80u16, 0x0B00][..], "vstr d0, [r0]", 0u8, END - 4),
        (&[0xED90, 0x0B00][..], "vldr d0, [r0]", 0, END - 4),
        (&[0xE890, 0x000E][..], "ldmia.w r0, {r1-r3}", 0, END - 8),
        (&[0xBC0F][..], "pop {r0-r3}", 13, END - 8),
        (&[0xE9D0, 0x2300][..], "ldrd r2, r3, [r0]", 0, END - 4),
    ] {
        let (mut s, mut bus) = setup(code);
        if reg == 13 {
            s.set_sp_main(addr);
        } else {
            s.r[reg as usize] = addr;
        }
        s.s[0] = 0x3F80_0000;
        s.s[1] = 0x4000_0000;
        expect_named_fault_no_side_effects(&mut s, &mut bus, unmapped(END), name);
        assert_eq!(bus.mem.peek_u32(END - 4), 0, "{name}: partial store");
    }
}

#[test]
fn split_unaligned_str_crossing_the_end_writes_nothing() {
    let (mut s, mut bus) = setup(&[0x6008]); // str r0, [r1]
    s.r[0] = 0xDDCC_BBAA;
    s.r[1] = END - 2;
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
    assert_eq!(bus.mem.peek_u16(END - 2), 0);
}

#[test]
fn split_unaligned_ldr_crossing_the_end_reads_nothing() {
    let (mut s, mut bus) = setup(&[0x6808]); // ldr r0, [r1]
    s.r[1] = END - 1;
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(END));
}

#[test]
fn single_store_to_unmapped_address_reports_it() {
    let (mut s, mut bus) = setup(&[0x6008]); // str r0, [r1]
    s.r[1] = 0x3000_0000;
    expect_fault_no_side_effects(&mut s, &mut bus, unmapped(0x3000_0000));
}

#[test]
fn instruction_fetch_bus_error_is_a_fetch_error() {
    let (mut s, mut bus) = setup(&[]);
    s.set_pc(0x3000_0000);
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(
        err,
        CpuError::FetchError(BusError::Unmapped {
            address: 0x3000_0000
        })
    );
    // Second halfword of a 32-bit instruction straddling the end.
    let (mut s, mut bus) = setup(&[]);
    bus.mem.load(END - 2, &0xF8D1u16.to_le_bytes()); // ldr.w prefix
    s.set_pc(END - 2);
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(
        err,
        CpuError::FetchError(BusError::Unmapped { address: END })
    );
    assert_eq!(s.pc(), END - 2);
}

// ---------------------------------------------------------------------------
// UNALIGNED
// ---------------------------------------------------------------------------

#[test]
fn unaligned_ldr_splits_without_trap_and_faults_with_unalign_trp() {
    let (mut s, mut bus) = setup(&[0x6808]); // ldr r0, [r1]
    bus.mem.load(DATA, &[0x11, 0x22, 0x33, 0x44, 0x55]);
    s.r[1] = DATA + 1;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.r[0], 0x5544_3322);

    let (mut s, mut bus) = setup(&[0x6808]);
    bus.ccr |= UNALIGN_TRP;
    s.r[1] = DATA + 1;
    expect_fault_no_side_effects(&mut s, &mut bus, misaligned(DATA + 1, AccessWidth::Word));
    // Aligned accesses are unaffected by the trap.
    let (mut s, mut bus) = setup(&[0x6808]);
    bus.ccr |= UNALIGN_TRP;
    s.r[1] = DATA;
    execute_one(&mut s, &mut bus, &()).unwrap();
}

#[test]
fn unalign_trp_traps_halfword_stores_but_not_bytes() {
    let (mut s, mut bus) = setup(&[0x8008]); // strh r0, [r1]
    bus.ccr |= UNALIGN_TRP;
    s.r[1] = DATA + 1;
    expect_fault_no_side_effects(
        &mut s,
        &mut bus,
        misaligned(DATA + 1, AccessWidth::HalfWord),
    );
    let (mut s, mut bus) = setup(&[0x7808]); // ldrb r0, [r1]
    bus.ccr |= UNALIGN_TRP;
    s.r[1] = DATA + 1;
    execute_one(&mut s, &mut bus, &()).unwrap();
}

#[test]
fn ldr_w_unaligned_traps_with_unalign_trp() {
    let (mut s, mut bus) = setup(&[0xF8D1, 0x0000]); // ldr.w r0, [r1]
    bus.ccr |= UNALIGN_TRP;
    s.r[1] = DATA + 2;
    expect_fault_no_side_effects(&mut s, &mut bus, misaligned(DATA + 2, AccessWidth::Word));
}

#[test]
fn always_aligned_instructions_fault_without_unalign_trp() {
    for (code, name, reg, addr) in [
        (&[0xE9D0u16, 0x2300][..], "ldrd r2, r3, [r0]", 0u8, DATA + 2),
        (&[0xC80E][..], "ldmia r0!, {r1-r3}", 0, DATA + 1),
        (&[0xE851, 0x0F00][..], "ldrex r0, [r1]", 1, DATA + 2),
        (&[0xED91, 0x0A00][..], "vldr s0, [r1]", 1, DATA + 2),
        (&[0xED91, 0x0B00][..], "vldr d0, [r1]", 1, DATA + 2),
        (&[0xECB0, 0x0A04][..], "vldmia r0!, {s0-s3}", 0, DATA + 2),
        (&[0xE9C0, 0x1200][..], "strd r1, r2, [r0]", 0, DATA + 2),
    ] {
        let (mut s, mut bus) = setup(code);
        s.r[reg as usize] = addr;
        let before = s.reg.clone();
        bus.mem.clear_log();
        let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
        assert!(
            matches!(err, CpuError::BusError(BusError::Alignment { address, .. }) if address == addr),
            "{name}: {err:?}"
        );
        assert_eq!(s.reg.r, before.r, "{name}: registers changed");
        assert_eq!(s.reg.s, before.s, "{name}");
        assert_eq!(data_accesses(&bus), vec![], "{name}: memory touched");
    }
}

#[test]
fn vfp_single_word_accesses_check_alignment_before_reaching_a_device() {
    // VLDR / VSTR (single and double) are MemA: an unaligned address is
    // UNALIGNED even when the target (an MMIO window) would accept the
    // access, and the device must not see it.
    for (code, name) in [
        (&[0xED91u16, 0x0A00][..], "vldr s0, [r1]"),
        (&[0xED81, 0x0A00][..], "vstr s0, [r1]"),
        (&[0xED91, 0x0B00][..], "vldr d0, [r1]"),
        (&[0xED81, 0x0B00][..], "vstr d0, [r1]"),
    ] {
        let (mut s, mut bus) = setup(code);
        s.r[1] = MMIO + 1;
        s.s[0] = 0xAAAA_AAAA;
        let before = s.reg.clone();
        let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
        assert!(
            matches!(err, CpuError::BusError(BusError::Alignment { address, .. }) if address == MMIO + 1),
            "{name}: {err:?}"
        );
        assert_eq!(s.reg.s, before.s, "{name}");
        assert_eq!(bus.mmio_log, vec![], "{name}: device touched");
    }
    // Aligned, the same instructions do reach the device.
    let (mut s, mut bus) = setup(&[0xED91, 0x0A00]);
    s.r[1] = MMIO + 4;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.s[0], 0x1234_5678);
    assert_eq!(bus.mmio_log, vec![(BusAccessKind::Read, MMIO + 4)]);
}

#[test]
fn exclusive_and_acquire_release_accesses_check_alignment_before_reaching_a_device() {
    // LDREX / STREX / LDA / STL are MemA as well.
    for (code, name) in [
        (&[0xE851u16, 0x0F00][..], "ldrex r0, [r1]"),
        (&[0xE841, 0x0200][..], "strex r2, r0, [r1]"),
        (&[0xE8D1, 0x0FAF][..], "lda r0, [r1]"),
        (&[0xE8C1, 0x0FAF][..], "stl r0, [r1]"),
    ] {
        let (mut s, mut bus) = setup(code);
        s.r[1] = MMIO + 2;
        let before = s.reg.clone();
        let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
        assert!(
            matches!(err, CpuError::BusError(BusError::Alignment { address, .. }) if address == MMIO + 2),
            "{name}: {err:?}"
        );
        assert_eq!(s.reg.r, before.r, "{name}: registers changed");
        assert_eq!(bus.mmio_log, vec![], "{name}: device touched");
    }
    // Aligned LDA / STL do reach the device.
    let (mut s, mut bus) = setup(&[0xE8D1, 0x0FAF, 0xE8C1, 0x0FAF]);
    s.r[1] = MMIO + 8;
    execute_one(&mut s, &mut bus, &()).unwrap();
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.r[0], 0x1234_5678);
    assert_eq!(
        bus.mmio_log,
        vec![
            (BusAccessKind::Read, MMIO + 8),
            (BusAccessKind::Write, MMIO + 8)
        ]
    );
}

// ---------------------------------------------------------------------------
// DIVBYZERO
// ---------------------------------------------------------------------------

#[test]
fn divide_by_zero_returns_zero_unless_div_0_trp() {
    for (code, name) in [
        (&[0xFB90u16, 0xF2F1][..], "sdiv r2, r0, r1"),
        (&[0xFBB0, 0xF2F1][..], "udiv r2, r0, r1"),
    ] {
        let (mut s, mut bus) = setup(code);
        s.r[0] = 100;
        s.r[2] = 0xDEAD;
        execute_one(&mut s, &mut bus, &()).unwrap();
        assert_eq!(s.r[2], 0, "{name}: result 0 without the trap");

        let (mut s, mut bus) = setup(code);
        bus.ccr |= DIV_0_TRP;
        s.r[0] = 100;
        s.r[2] = 0xDEAD;
        expect_fault_no_side_effects(&mut s, &mut bus, CpuError::DivideByZero);
        assert_eq!(s.r[2], 0xDEAD, "{name}");

        // Non-zero divisor with the trap enabled divides normally.
        let (mut s, mut bus) = setup(code);
        bus.ccr |= DIV_0_TRP;
        s.r[0] = 100;
        s.r[1] = 7;
        execute_one(&mut s, &mut bus, &()).unwrap();
        assert_eq!(s.r[2], 14, "{name}");
    }
}

#[test]
fn cached_divide_trap_keeps_all_registers() {
    for code in [[0xFB90u16, 0xF2F1], [0xFBB0, 0xF2F1]] {
        let (mut state, mut bus) = setup(&code);
        bus.ccr |= DIV_0_TRP;
        state.r[0] = 100;
        state.r[1] = 0;
        state.r[2] = 0xDEAD;
        state.set_sp_process(DATA);
        let before = state.reg.clone();
        let mut cache = DecodeCache::new();
        let result = execute_one_cached(
            &mut state,
            &mut bus,
            &(),
            &mut CoprocPorts::default(),
            &mut cache,
        );
        assert_eq!(result, Err(CpuError::DivideByZero));
        assert_eq!(state.reg, before);
        // Re-run through a populated cache slot: the hit has the same
        // rollback-free metadata and fault behavior as the fill.
        let result = execute_one_cached(
            &mut state,
            &mut bus,
            &(),
            &mut CoprocPorts::default(),
            &mut cache,
        );
        assert_eq!(result, Err(CpuError::DivideByZero));
        assert_eq!(state.reg, before);
    }
}

// ---------------------------------------------------------------------------
// STKOF
// ---------------------------------------------------------------------------

#[test]
fn msplim_and_psplim_are_readable_and_writable_with_res0_low_bits() {
    // msr msplim, r0 ; mrs r1, msplim ; msr psplim, r0 ; mrs r2, psplim
    let (mut s, mut bus) = setup(&[
        0xF380, 0x880A, 0xF3EF, 0x810A, 0xF380, 0x880B, 0xF3EF, 0x820B,
    ]);
    s.r[0] = 0x2003_0007;
    for _ in 0..4 {
        execute_one(&mut s, &mut bus, &()).unwrap();
    }
    assert_eq!(s.msplim, 0x2003_0000);
    assert_eq!(s.psplim, 0x2003_0000);
    assert_eq!(s.r[1], 0x2003_0000);
    assert_eq!(s.r[2], 0x2003_0000);
}

fn stkof(sp: u32, limit: u32) -> CpuError {
    CpuError::StackLimit { sp, limit }
}

#[test]
fn sub_sp_below_msplim_faults_without_moving_sp() {
    let (mut s, mut bus) = setup(&[0xB082, 0xB082]); // sub sp, #8 ; sub sp, #8
    s.msplim = SP - 8;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.sp_main(), SP - 8, "reaching the limit exactly is fine");
    expect_fault_no_side_effects(&mut s, &mut bus, stkof(SP - 16, SP - 8));
}

#[test]
fn push_below_msplim_faults_and_stores_nothing() {
    let (mut s, mut bus) = setup(&[0xB40F]); // push {r0-r3}
    s.msplim = SP - 8;
    s.r[0] = 0x77;
    expect_fault_no_side_effects(&mut s, &mut bus, stkof(SP - 16, SP - 8));
    assert_eq!(bus.mem.peek_u32(SP - 8), 0);
}

#[test]
fn sp_writeback_stores_below_the_limit_store_nothing() {
    for (code, name, sp_after) in [
        (&[0xF84Du16, 0x0D04][..], "str.w r0, [sp, #-4]!", SP - 4),
        (&[0xE92D, 0x4FF0][..], "push.w {r4-r11, lr}", SP - 36),
        (&[0xED2D, 0x0A04][..], "vpush {s0-s3}", SP - 16),
        (&[0xE96D, 0x0102][..], "strd r0, r1, [sp, #-8]!", SP - 8),
    ] {
        let (mut s, mut bus) = setup(code);
        s.msplim = SP;
        s.r[0] = 0x77;
        expect_named_fault_no_side_effects(&mut s, &mut bus, stkof(sp_after, SP), name);
    }
}

#[test]
fn sp_writeback_below_the_limit_is_checked_before_any_access() {
    // SP already below the limit: even an SP-*incrementing* writeback
    // (POP, LDM SP!, VSTMIA SP!) or a decrementing load (LDMDB SP!) faults
    // STKOF before touching memory (no store, no read side effect).
    const LIM: u32 = SP + 0x100;
    for (code, name, sp_after, limit) in [
        (&[0xBC03u16][..], "pop {r0, r1}", SP + 8, LIM),
        (&[0xE8BD, 0x0003][..], "ldmia.w sp!, {r0, r1}", SP + 8, LIM),
        (&[0xECAD, 0x0A02][..], "vstmia sp!, {s0-s1}", SP + 8, LIM),
        (&[0xECBD, 0x0A02][..], "vpop {s0-s1}", SP + 8, LIM),
        (&[0xE93D, 0x0003][..], "ldmdb sp!, {r0, r1}", SP - 8, SP),
    ] {
        let (mut s, mut bus) = setup(code);
        s.msplim = limit;
        s.s[0] = 0x77;
        bus.mem.load(SP, &0x55u32.to_le_bytes());
        expect_named_fault_no_side_effects(&mut s, &mut bus, stkof(sp_after, limit), name);
        assert_eq!(bus.mem.peek_u32(SP), 0x55, "{name}: stored");
    }
}

#[test]
fn register_sp_writes_are_limit_checked() {
    // mov sp, r0
    let (mut s, mut bus) = setup(&[0x4685]);
    s.msplim = 0x2003_0000;
    s.r[0] = 0x2002_FFF8;
    expect_fault_no_side_effects(&mut s, &mut bus, stkof(0x2002_FFF8, 0x2003_0000));
    // add sp, r1 with a "negative" r1
    let (mut s, mut bus) = setup(&[0x448D]);
    s.msplim = SP - 4;
    s.r[1] = (-8i32) as u32;
    expect_fault_no_side_effects(&mut s, &mut bus, stkof(SP - 8, SP - 4));
    // ldr.w r0, [sp], #-16 (post-indexed SP writeback)
    let (mut s, mut bus) = setup(&[0xF85D, 0x0910]);
    s.msplim = SP - 8;
    let before = s.reg.clone();
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(err, stkof(SP - 16, SP - 8));
    assert_eq!(s.reg.r, before.r, "the load did not retire");
    assert_eq!(s.sp_main(), SP);
}

#[test]
fn msr_msp_is_not_limit_checked() {
    let (mut s, mut bus) = setup(&[0xF380, 0x8808]); // msr msp, r0
    s.msplim = SP;
    s.r[0] = SP - 0x100;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.sp_main(), SP - 0x100);
}

#[test]
fn psplim_applies_to_thread_mode_on_psp_and_msplim_to_handler_mode() {
    // sub sp, #8 on PSP (Thread, SPSEL = 1): PSPLIM applies, MSPLIM not.
    let (mut s, mut bus) = setup(&[0xB082]);
    s.set_control(0x02);
    s.set_sp_process(0x2003_0000);
    s.psplim = 0x2003_0000;
    s.msplim = 0x2004_0000; // would fail if (wrongly) consulted
    expect_fault_no_side_effects(&mut s, &mut bus, stkof(0x2002_FFF8, 0x2003_0000));
    // Handler mode always uses MSP / MSPLIM.
    let (mut s, mut bus) = setup(&[0xB082]);
    s.set_mode(ExecMode::Handler);
    s.set_control(0x02);
    s.psplim = 0x2004_0000;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.sp_main(), SP - 8);
}

#[test]
fn stkofhfnmign_lets_hardfault_handlers_ignore_the_limit() {
    let (mut s, mut bus) = setup(&[0xB082]); // sub sp, #8
    s.set_mode(ExecMode::Handler);
    s.exception_number = 3;
    s.msplim = SP;
    expect_fault_no_side_effects(&mut s, &mut bus, stkof(SP - 8, SP));
    let (mut s, mut bus) = setup(&[0xB082]);
    bus.ccr |= STKOFHFNMIGN;
    s.set_mode(ExecMode::Handler);
    s.exception_number = 3;
    s.msplim = SP;
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.sp_main(), SP - 8, "ignored at priority -1");
    // ... but not in an ordinary handler.
    let (mut s, mut bus) = setup(&[0xB082]);
    bus.ccr |= STKOFHFNMIGN;
    s.set_mode(ExecMode::Handler);
    s.exception_number = 16;
    s.msplim = SP;
    expect_fault_no_side_effects(&mut s, &mut bus, stkof(SP - 8, SP));
}
