//! Opt-in lenient MMIO on RP2350: real APB/AHB slaves that the model does
//! not decode act as plain registers, while address holes keep faulting.

use mimop::board::{FaultPolicy, MmioPolicy};
use mimop::time::Tick;
use mimop_rp_common::write_kind::WriteKind;
use mimop_rp2350::cpu::CpuState;
use mimop_rp2350::leniency::Leniency;
use mimop_rp2350::system::{CpuCore, Rp2350System};

const PC: u32 = 0x2000_0000;
/// `TBMAN_BASE` in pico-sdk `addressmap.h`: an APB slave with no model.
const TBMAN: u32 = 0x4016_0000;
/// A reserved word in a modelled slave, to check warning order across blocks.
const TRNG: u32 = 0x400f_0000;
/// Gap between ADC (0x400a0000) and PWM (0x400a8000): not a slave.
const HOLE: u32 = 0x4011_0000;
const USB_DPRAM: u32 = 0x5010_0000;
const OTP_DATA: u32 = 0x4013_0000;

const STR: u16 = 0x6008;
const LDR: u16 = 0x6808;
const STRB: u16 = 0x7008;
const LDRB: u16 = 0x7808;
const STRH: u16 = 0x8008;
const LDRH: u16 = 0x8808;
/// `stm.w r1!, {r2, r3}` / `ldm.w r1, {r2, r3}` (probe_words path).
const STM: [u16; 2] = [0xE881, 0x000C];
const LDM: [u16; 2] = [0xE891, 0x000C];

fn system(policy: MmioPolicy) -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    cpu(&mut sys).set_sp_main(0x2008_0000);
    sys.set_mmio_policy(policy);
    sys
}

fn cpu(sys: &mut Rp2350System) -> &mut CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        panic!("test requires an ARM core");
    };
    state
}

fn exec0(sys: &mut Rp2350System, instruction: u16) {
    sys.bus.sram_mut().load(PC, &instruction.to_le_bytes());
    cpu(sys).set_pc(PC);
    sys.step_one();
    assert!(
        !sys.is_halted(),
        "instruction {instruction:#06x} halted: {:?}",
        sys.halt_reason()
    );
}

fn exec_thumb2(sys: &mut Rp2350System, instruction: [u16; 2]) {
    let bytes: Vec<u8> = instruction.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus.sram_mut().load(PC, &bytes);
    cpu(sys).set_pc(PC);
    sys.step_one();
    assert!(
        !sys.is_halted(),
        "instruction {instruction:?} halted: {:?}",
        sys.halt_reason()
    );
}

fn write32(sys: &mut Rp2350System, address: u32, value: u32) {
    cpu(sys).r[0] = value;
    cpu(sys).r[1] = address;
    exec0(sys, STR);
}

fn read32(sys: &mut Rp2350System, address: u32) -> u32 {
    cpu(sys).r[1] = address;
    exec0(sys, LDR);
    cpu(sys).r[0]
}

fn write8(sys: &mut Rp2350System, address: u32, value: u8) {
    cpu(sys).r[0] = u32::from(value);
    cpu(sys).r[1] = address;
    exec0(sys, STRB);
}

fn read8(sys: &mut Rp2350System, address: u32) -> u8 {
    cpu(sys).r[1] = address;
    exec0(sys, LDRB);
    cpu(sys).r[0] as u8
}

fn write16(sys: &mut Rp2350System, address: u32, value: u16) {
    cpu(sys).r[0] = u32::from(value);
    cpu(sys).r[1] = address;
    exec0(sys, STRH);
}

fn read16(sys: &mut Rp2350System, address: u32) -> u16 {
    cpu(sys).r[1] = address;
    exec0(sys, LDRH);
    cpu(sys).r[0] as u16
}

/// Minimal bare-metal ELF: vector table + a `b .` at the reset vector.
fn spin_elf() -> Vec<u8> {
    let base = 0x2000_0000u32;
    let mut segment = Vec::new();
    segment.extend_from_slice(&0x2004_2000u32.to_le_bytes());
    segment.extend_from_slice(&(base + 9).to_le_bytes());
    segment.extend_from_slice(&0xe7feu16.to_le_bytes());

    let mut elf = vec![0x7f, b'E', b'L', b'F', 1, 1, 1, 0];
    elf.extend_from_slice(&[0; 8]);
    elf.extend_from_slice(&2u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&base.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&52u16.to_le_bytes());
    elf.extend_from_slice(&32u16.to_le_bytes());
    elf.extend_from_slice(&1u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&84u32.to_le_bytes());
    elf.extend_from_slice(&base.to_le_bytes());
    elf.extend_from_slice(&base.to_le_bytes());
    elf.extend_from_slice(&(segment.len() as u32).to_le_bytes());
    elf.extend_from_slice(&(segment.len() as u32).to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes());
    elf.extend_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(&segment);
    elf
}

#[test]
fn strict_is_the_default_and_unmodelled_slave_access_halts_as_before() {
    let mut sys = Rp2350System::new();
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    cpu(&mut sys).set_sp_main(0x2008_0000);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Strict);
    assert!(sys.lenient_mmio_warnings().is_empty());

    cpu(&mut sys).r[1] = TBMAN;
    sys.bus.sram_mut().load(PC, &LDR.to_le_bytes());
    cpu(&mut sys).set_pc(PC);
    sys.step_one();

    assert!(sys.is_halted());
    let reason = sys.halt_reason().unwrap();
    assert!(reason.contains("Unmapped"), "{reason}");
    assert!(sys.lenient_mmio_warnings().is_empty());
}

#[test]
fn lenient_registers_replicate_before_atomic_aliases() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);

    write32(&mut sys, TBMAN, 0x1122_3344);
    assert_eq!(read32(&mut sys, TBMAN), 0x1122_3344);

    write8(&mut sys, TBMAN + 1, 0xaa);
    assert_eq!(read32(&mut sys, TBMAN), 0xaaaa_aaaa);
    write16(&mut sys, TBMAN + 2, 0xbbcc);
    assert_eq!(read32(&mut sys, TBMAN), 0xbbcc_bbcc);
    assert_eq!(read8(&mut sys, TBMAN + 1), 0xbb);
    assert_eq!(read16(&mut sys, TBMAN), 0xbbcc);

    write32(&mut sys, TBMAN, 0x1122_3344);
    write8(&mut sys, TBMAN + 0x1001, 0xff);
    assert_eq!(read32(&mut sys, TBMAN), 0xeedd_ccbb);
    write8(&mut sys, TBMAN + 0x2002, 0xf0);
    assert_eq!(read32(&mut sys, TBMAN), 0xfefd_fcfb);
    write8(&mut sys, TBMAN + 0x3003, 0x0f);
    assert_eq!(read32(&mut sys, TBMAN), 0xf0f0_f0f0);
    assert_eq!(read32(&mut sys, TBMAN + 0x1000), 0xf0f0_f0f0);

    write8(&mut sys, TBMAN + 0x4001, 0x12);
    assert_eq!(read32(&mut sys, TBMAN), 0x1200);
    write16(&mut sys, TBMAN + 0x6002, 0x3456);
    assert_eq!(read32(&mut sys, TBMAN + 0x4000), 0x3456_1200);

    assert!(!sys.is_halted());
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

#[test]
fn first_narrow_alias_write_warning_keeps_original_address_and_width() {
    let mut sys = system(MmioPolicy::Lenient);
    write8(&mut sys, TBMAN + 0x1001, 0xa5);

    assert_eq!(read32(&mut sys, TBMAN), 0xa5a5_a5a4);
    assert_eq!(
        sys.lenient_mmio_warnings(),
        vec![
            "lenient MMIO: unmodelled register 0x40160000 in TBMAN (0x40160000) treated as a plain register; first access: write8 at 0x40161001, tick 0, pc 0x20000000"
        ]
    );
}

#[test]
fn lenient_mode_still_halts_on_a_bus_hole() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        cpu(&mut sys).r[1] = HOLE;
        sys.bus.sram_mut().load(PC, &LDR.to_le_bytes());
        cpu(&mut sys).set_pc(PC);
        sys.step_one();

        assert!(sys.is_halted(), "{policy:?}");
        assert!(
            sys.halt_reason().unwrap().contains("Unmapped"),
            "{policy:?}"
        );
        assert!(sys.lenient_mmio_warnings().is_empty(), "{policy:?}");
    }
}

#[test]
fn usb_dpram_is_plain_storage_and_the_next_window_is_a_hole() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        write32(&mut sys, USB_DPRAM, 0x1122_3344);
        write32(&mut sys, USB_DPRAM + 0x0ffc, 0xaabb_ccdd);
        write8(&mut sys, USB_DPRAM + 1, 0xaa);

        assert_eq!(read32(&mut sys, USB_DPRAM), 0x1122_aa44);
        assert_eq!(read32(&mut sys, USB_DPRAM + 0x0ffc), 0xaabb_ccdd);

        cpu(&mut sys).r[1] = USB_DPRAM + 0x1000;
        sys.bus.sram_mut().load(PC, &LDR.to_le_bytes());
        cpu(&mut sys).set_pc(PC);
        sys.step_one();

        assert!(sys.is_halted(), "{policy:?}");
        assert!(
            sys.halt_reason().unwrap().contains("Unmapped"),
            "{policy:?}: {:?}",
            sys.halt_reason()
        );
    }
}

#[test]
fn direct_elf_uses_hardware_registers_under_both_policies() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        assert_eq!(read32(&mut sys, 0x400e_8000), 0xaa0);
        cpu(&mut sys).r[1] = 0x400e_8018;
        exec_thumb2(&mut sys, LDM);
        assert_eq!(cpu(&mut sys).r[2], 8);
        assert_eq!(cpu(&mut sys).r[3], 0x8001_1000);
        write32(&mut sys, 0x400e_8004, 0);
        assert_eq!(read32(&mut sys, 0x400e_801c), 0x8101_1000);
        write32(&mut sys, 0x400e_b01c, 1 << 24);
        assert_eq!(read32(&mut sys, 0x400e_801c), 0x8001_1000);

        assert_eq!(read32(&mut sys, 0x4010_001c), 0xb1);
        write32(&mut sys, 0x4010_001c, 0xa1);
        assert_eq!(read32(&mut sys, 0x4010_0000), 1);
        assert_eq!(read32(&mut sys, 0x4010_001c), 0xb1);
        write32(&mut sys, 0x4010_001c, 0x5afe_00a1);
        assert_eq!(read32(&mut sys, 0x4010_001c), 0xa1);
        assert_eq!(read32(&mut sys, 0x4010_0038), 0);
        assert_eq!(read32(&mut sys, 0x4010_00a8), 1);
        assert_eq!(read32(&mut sys, 0x4006_0000), 4);
        assert_eq!(read32(&mut sys, TRNG + 0x100), 15);
        assert_eq!(read32(&mut sys, 0x400f_8000), 0x1206);
        assert_eq!(read32(&mut sys, 0x4012_0124), 0);
        assert_eq!(read32(&mut sys, 0x4015_8000), 0x5bad);
        assert_eq!(read32(&mut sys, OTP_DATA), 0);
        assert_eq!(read8(&mut sys, OTP_DATA + 0x2001), 0);
        assert!(sys.lenient_mmio_warnings().is_empty());
    }
}

#[test]
fn lenient_otp_programming_still_halts() {
    let mut sys = system(MmioPolicy::Lenient);
    cpu(&mut sys).r[1] = OTP_DATA;
    sys.bus.sram_mut().load(PC, &STR.to_le_bytes());
    cpu(&mut sys).set_pc(PC);
    sys.step_one();
    assert_eq!(sys.halt_reason(), Some("OTP programming is not modelled"));
    assert!(sys.lenient_mmio_warnings().is_empty());
}

#[test]
fn direct_elf_sysresetreq_restarts_only_the_requesting_core() {
    let mut sys = system(MmioPolicy::Lenient);
    sys.load_elf(&spin_elf()).unwrap();
    write32(&mut sys, 0x4010_001c, 0x5afe_00a1);
    write32(&mut sys, TBMAN, 123);
    write32(&mut sys, 0xe000_ed10, 4);
    assert_eq!(sys.scs0.read(0xd10), 4);
    write32(&mut sys, 0xe000_ed0c, 0x05fa_0004);
    assert_eq!(sys.scs0.read(0xd10), 0);
    assert_eq!(cpu(&mut sys).reg.pc(), PC + 8);
    assert_eq!(read32(&mut sys, TBMAN), 123);
    assert_eq!(read32(&mut sys, 0x4010_001c), 0xa1);
}

#[test]
fn multiword_access_uses_the_lenient_probe_path_and_still_rejects_holes() {
    let mut sys = system(MmioPolicy::Lenient);
    cpu(&mut sys).r[1] = TBMAN;
    cpu(&mut sys).r[2] = 0x1234_5678;
    cpu(&mut sys).r[3] = 0xaabb_ccdd;
    exec_thumb2(&mut sys, STM);
    assert_eq!(read32(&mut sys, TBMAN), 0x1234_5678);
    assert_eq!(read32(&mut sys, TBMAN + 4), 0xaabb_ccdd);

    cpu(&mut sys).r[1] = TBMAN;
    cpu(&mut sys).r[2] = 0;
    cpu(&mut sys).r[3] = 0;
    exec_thumb2(&mut sys, LDM);
    assert_eq!(cpu(&mut sys).r[2], 0x1234_5678);
    assert_eq!(cpu(&mut sys).r[3], 0xaabb_ccdd);

    // A hole is rejected by the same probe before any word is performed.
    cpu(&mut sys).r[1] = HOLE;
    sys.bus.sram_mut().load(PC, &LDM[0].to_le_bytes());
    sys.bus.sram_mut().load(PC + 2, &LDM[1].to_le_bytes());
    cpu(&mut sys).set_pc(PC);
    sys.step_one();
    assert!(sys.is_halted());
    assert!(sys.halt_reason().unwrap().contains("Unmapped"));
}

#[test]
fn alignment_errors_are_not_papered_over_by_lenient_mode() {
    let mut sys = system(MmioPolicy::Lenient);
    // LDRD is MemA: its preflight checks word alignment before any probe.
    let ldrd: [u16; 2] = [0xE9D1, 0x2300];
    let bytes: Vec<u8> = ldrd.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    cpu(&mut sys).r[1] = TBMAN + 2;
    sys.bus.sram_mut().load(PC, &bytes);
    cpu(&mut sys).set_pc(PC);
    sys.step_one();

    assert!(sys.is_halted());
    assert!(
        sys.halt_reason().unwrap().contains("Alignment"),
        "{:?}",
        sys.halt_reason()
    );
}

#[test]
fn warnings_are_recorded_once_per_register_with_the_first_tick() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 1);
    write32(&mut sys, TBMAN + 0x1000, 2);
    read32(&mut sys, TBMAN + 0x2004);
    read32(&mut sys, TBMAN + 4);
    write32(&mut sys, TRNG, 3);

    let warnings = sys.lenient_mmio_warnings();
    assert_eq!(warnings.len(), 3);
    assert_eq!(
        warnings[0],
        "lenient MMIO: unmodelled register 0x40160000 in TBMAN (0x40160000) treated as a plain register; first access: write32 at 0x40160000, tick 0, pc 0x20000000"
    );
    assert_eq!(
        warnings[1],
        "lenient MMIO: unmodelled register 0x40160004 in TBMAN (0x40160000) treated as a plain register; first access: read32 at 0x40162004, tick 2, pc 0x20000000"
    );
    assert!(warnings[2].contains("register 0x400f0000 in TRNG (0x400f0000)"));
    assert!(warnings[2].ends_with("first access: write32 at 0x400f0000, tick 4, pc 0x20000000"));
}

#[test]
fn dma_and_cpu_share_lenient_registers() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 0xdead_beef);
    sys.bus.sram_mut().load(PC, &0xe7fe_u16.to_le_bytes());
    cpu(&mut sys).set_pc(PC);

    let destination = 0x2000_3000;
    sys.bus
        .sram_mut()
        .load(destination, &0x1234_5678u32.to_le_bytes());
    sys.dma.write_reg(0x00, TBMAN, WriteKind::Normal);
    sys.dma.write_reg(0x04, destination, WriteKind::Normal);
    sys.dma.write_reg(0x08, 1, WriteKind::Normal);
    sys.dma
        .write_reg(0x0c, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
    for _ in 0..3 {
        sys.step_one();
    }
    assert_eq!(sys.bus.sram().read32(destination), Some(0xdead_beef));
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    sys.bus
        .sram_mut()
        .load(destination, &0x1234_5678u32.to_le_bytes());
    sys.dma.write_reg(0x00, destination, WriteKind::Normal);
    sys.dma.write_reg(0x04, TBMAN, WriteKind::Normal);
    sys.dma.write_reg(0x08, 1, WriteKind::Normal);
    sys.dma
        .write_reg(0x0c, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
    for _ in 0..3 {
        sys.step_one();
    }
    assert_eq!(read32(&mut sys, TBMAN), 0x1234_5678);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

#[test]
fn watchdog_reset_restores_documented_values_but_keeps_policy_and_warnings() {
    let mut sys = system(MmioPolicy::Lenient);
    sys.load_elf(&spin_elf()).unwrap();
    assert_eq!(read32(&mut sys, TBMAN), 1);
    write32(&mut sys, TBMAN, 0xdead_beef);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    sys.periph
        .sysctrl
        .watchdog
        .write(0, 1 << 31, WriteKind::Set, 0);
    sys.step_one();

    assert_eq!(read32(&mut sys, TBMAN), 1);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);
    use mimop::state::SaveState;
    let bytes = sys.save_state().unwrap();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Lenient);
    assert_eq!(
        restored.lenient_mmio_warnings(),
        sys.lenient_mmio_warnings()
    );
    assert_eq!(restored.save_state().unwrap(), bytes);
}

#[test]
fn firmware_reload_drops_values_and_warning_history_but_keeps_policy() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 0xdead_beef);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);

    sys.load_elf(&spin_elf()).unwrap();

    assert!(sys.lenient_mmio_warnings().is_empty());
    assert_eq!(read32(&mut sys, TBMAN), 1);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
    assert!(sys.lenient_mmio_warnings()[0].contains("first access: read32 at 0x40160000"));
    assert_eq!(sys.mmio_policy(), MmioPolicy::Lenient);

    write32(&mut sys, TBMAN, 0xcafe_babe);
    let warnings = sys.lenient_mmio_warnings();
    assert!(sys.load_elf(&[]).is_err());
    assert_eq!(read32(&mut sys, TBMAN), 0xcafe_babe);
    assert_eq!(sys.lenient_mmio_warnings(), warnings);
}

#[test]
fn fresh_system_uses_documented_reset_values_without_warning_history() {
    let mut sys = system(MmioPolicy::Lenient);
    assert!(sys.lenient_mmio_warnings().is_empty());
    assert_eq!(read32(&mut sys, TBMAN), 1);
    assert_eq!(sys.lenient_mmio_warnings().len(), 1);
}

fn lenient_equivalence_system_arm() -> Rp2350System {
    let mut sys = system(MmioPolicy::Lenient);
    let code: [u16; 13] = [
        0x46c0, 0x46c0, 0x6008, // str r0, [r1]
        0x7014, // strb r4, [r2]
        0x46c0, 0x602e, // str r6, [r5] (atomic SET alias)
        0x601f, // str r7, [r3]
        0x46c0, 0x680c, // ldr r4, [r1]
        0x6815, // ldr r5, [r2]
        0x681e, // ldr r6, [r3]
        0x7810, // ldrb r0, [r2]
        0xe7fa, // Repeat reads to verify warning deduplication.
    ];
    let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
    sys.bus.sram_mut().load(PC, &bytes);
    cpu(&mut sys).set_pc(PC);
    cpu(&mut sys).r[..8].copy_from_slice(&[
        0x1122_3344,
        TBMAN,
        TBMAN + 4,
        TRNG,
        0xaa,
        TBMAN + 0x2000,
        0xf0,
        0xaabb_ccdd,
    ]);
    sys
}

#[test]
fn lenient_step_one_and_run_until_agree_arm() {
    const STEPS: u64 = 300;
    let mut stepped = lenient_equivalence_system_arm();
    let mut batched = lenient_equivalence_system_arm();
    for _ in 0..STEPS {
        assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
    }
    batched.run_until(Tick(STEPS));

    assert!(!batched.is_halted(), "{:?}", batched.halt_reason());
    assert_eq!(batched.current_tick(), Tick(STEPS));
    assert_eq!(stepped.current_tick(), batched.current_tick());
    let stepped_cpu = match &stepped.core0 {
        CpuCore::Arm(state) => format!("{state:?}"),
        CpuCore::RiscV(_) => unreachable!(),
    };
    let batched_cpu = match &batched.core0 {
        CpuCore::Arm(state) => format!("{state:?}"),
        CpuCore::RiscV(_) => unreachable!(),
    };
    assert_eq!(stepped_cpu, batched_cpu);
    let expected_warnings = [
        "lenient MMIO: unmodelled register 0x40160000 in TBMAN (0x40160000) treated as a plain register; first access: write32 at 0x40160000, tick 2, pc 0x20000004",
        "lenient MMIO: unmodelled register 0x40160004 in TBMAN (0x40160000) treated as a plain register; first access: write8 at 0x40160004, tick 3, pc 0x20000006",
        "lenient MMIO: unmodelled register 0x400f0000 in TRNG (0x400f0000) treated as a plain register; first access: write32 at 0x400f0000, tick 6, pc 0x2000000c",
    ];
    assert_eq!(stepped.lenient_mmio_warnings(), expected_warnings);
    assert_eq!(batched.lenient_mmio_warnings(), expected_warnings);
}

#[test]
fn strict_fuses_while_lenient_steps_cpu_instructions() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        let code = [0x46c0_u16, 0xe7fd];
        let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
        sys.bus.sram_mut().load(PC, &bytes);
        cpu(&mut sys).set_pc(PC);
        sys.run_until(Tick(300));
        assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
        if policy == MmioPolicy::Strict {
            assert!(sys.fused_ticks() > 0);
        } else {
            assert_eq!(sys.fused_ticks(), 0);
            assert_eq!(sys.batched_ticks(), 0);
        }
    }
}

#[test]
fn switching_policy_back_to_strict_restores_the_original_halt() {
    let mut sys = system(MmioPolicy::Lenient);
    write32(&mut sys, TBMAN, 0xdead_beef);
    sys.set_mmio_policy(MmioPolicy::Strict);
    assert_eq!(sys.mmio_policy(), MmioPolicy::Strict);

    cpu(&mut sys).r[1] = TBMAN;
    sys.bus.sram_mut().load(PC, &LDR.to_le_bytes());
    cpu(&mut sys).set_pc(PC);
    sys.step_one();

    assert!(sys.is_halted());
    assert!(sys.halt_reason().unwrap().contains("Unmapped"));
}

#[test]
fn lenient_state_round_trips_and_forks() {
    use mimop::state::SaveState;
    let mut sys = system(MmioPolicy::Lenient);
    let before_warning = sys.save_state().unwrap();
    let mut early_restored = system(MmioPolicy::Strict);
    early_restored.restore_state(&before_warning).unwrap();
    assert_eq!(early_restored.mmio_policy(), MmioPolicy::Lenient);
    assert!(early_restored.lenient_mmio_warnings().is_empty());
    assert_eq!(early_restored.save_state().unwrap(), before_warning);
    write32(&mut sys, TBMAN, 0x1234_5678);
    let warnings = sys.lenient_mmio_warnings();
    let bytes = sys.save_state().unwrap();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Lenient);
    assert_eq!(restored.lenient_mmio_warnings(), warnings);
    assert_eq!(restored.save_state().unwrap(), bytes);
    let mut fork = restored.fork().unwrap();
    write32(&mut fork, TBMAN, 0xabcdef01);
    assert_eq!(read32(&mut restored, TBMAN), 0x1234_5678);
}

#[test]
fn lenient_saved_run_matches_uninterrupted_run() {
    use mimop::state::SaveState;
    let mut uninterrupted = lenient_equivalence_system_arm();
    let mut split = lenient_equivalence_system_arm();
    uninterrupted.run_until(Tick(20));
    split.run_until(Tick(7));
    let bytes = split.save_state().unwrap();
    let mut restored = system(MmioPolicy::Strict);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    restored.run_until(Tick(20));
    assert_eq!(
        restored.lenient_mmio_warnings(),
        uninterrupted.lenient_mmio_warnings()
    );
    assert_eq!(
        restored.save_state().unwrap(),
        uninterrupted.save_state().unwrap()
    );
}

#[test]
fn strict_state_restores_as_strict() {
    use mimop::state::SaveState;
    let strict = system(MmioPolicy::Strict);
    let bytes = strict.save_state().unwrap();
    let mut restored = system(MmioPolicy::Lenient);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.mmio_policy(), MmioPolicy::Strict);
    assert_eq!(restored.save_state().unwrap(), bytes);
}

#[test]
fn strict_and_lenient_match_dual_core_sram_writes() {
    const DATA: u32 = 0x2000_0200;
    let setup = |policy| {
        let mut sys = system(policy);
        let code = [STR, 0x3001, 0xe7fc];
        let bytes: Vec<u8> = code.iter().flat_map(|insn| insn.to_le_bytes()).collect();
        sys.bus.sram_mut().load(PC, &bytes);
        let pc1 = PC + 0x100;
        sys.bus.sram_mut().load(pc1, &bytes);
        cpu(&mut sys).set_pc(PC);
        cpu(&mut sys).r[0] = 1;
        cpu(&mut sys).r[1] = DATA;
        sys.launch_core1(pc1 | 1, 0x2008_0000 - 0x1000, 0);
        let CpuCore::Arm(core1) = &mut sys.core1 else {
            panic!("ARM core required")
        };
        core1.r[0] = 2;
        core1.r[1] = DATA;
        sys
    };
    let mut strict = setup(MmioPolicy::Strict);
    let mut lenient = setup(MmioPolicy::Lenient);
    for _ in 0..60 {
        assert!(strict.step_one(), "{:?}", strict.halt_reason());
        assert!(lenient.step_one(), "{:?}", lenient.halt_reason());
    }
    assert_eq!(strict.current_tick(), lenient.current_tick());
    assert_eq!(
        format!("{:?}", strict.core0),
        format!("{:?}", lenient.core0)
    );
    assert_eq!(
        format!("{:?}", strict.core1),
        format!("{:?}", lenient.core1)
    );
    assert_eq!(
        strict.bus.read32_memory(DATA),
        lenient.bus.read32_memory(DATA)
    );
    assert!(lenient.lenient_mmio_warnings().is_empty());
}

#[test]
fn powman_watchdog_selection_requires_clocks_or_earlier() {
    for (stage, expected) in [(6, 0xa1), (5, 0xb1)] {
        let mut sys = system(MmioPolicy::Strict);
        sys.load_elf(&spin_elf()).unwrap();
        write32(&mut sys, 0x4010_001c, 0x5afe_00a1);
        write32(&mut sys, 0x4010_00b0, 42);
        write32(&mut sys, 0x4010_0030, 0x5afe_0010);
        write32(&mut sys, 0x4001_8008, 1 << stage);
        sys.inject_watchdog_reset();
        assert_eq!(read32(&mut sys, 0x4010_001c), expected);
        assert_eq!(read32(&mut sys, 0x4010_00b0), 42);
    }
}

#[test]
fn scr_cpu_bus_masks_reserved_bits() {
    let mut sys = system(MmioPolicy::Lenient);
    assert_eq!(read32(&mut sys, 0xe000_ed10), 0);
    write32(&mut sys, 0xe000_ed10, u32::MAX);
    assert_eq!(read32(&mut sys, 0xe000_ed10), 0x1e);
}

#[test]
fn scr_deep_sleep_leniency_requires_sleep_entry() {
    const SEV: u16 = 0xbf40;
    const WFE: u16 = 0xbf20;
    const WFI: u16 = 0xbf30;
    for instruction in [WFE, WFI] {
        for deep in [false, true] {
            let mut sys = system(MmioPolicy::Lenient);
            write32(&mut sys, 0xe000_ed10, u32::from(deep) << 2);
            exec0(&mut sys, SEV);
            exec0(&mut sys, WFE);
            let reported =
                |sys: &Rp2350System| sys.leniencies().contains(&Leniency::DeepSleepAsSleep);
            assert!(!reported(&sys));
            exec0(&mut sys, instruction);
            assert_eq!(reported(&sys), deep);
        }
    }
}

#[test]
fn usb_registers_and_reset_reach_the_device_under_both_policies() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut sys = system(policy);
        let regs = 0x5011_0000;
        assert_eq!(read32(&mut sys, regs + 0x40), 4);
        assert_eq!(read32(&mut sys, regs + 0x88), 248);
        write32(&mut sys, regs + 0x3088, 8);
        assert_eq!(read32(&mut sys, regs + 0x88), 240);
        for offset in [0x108, 0x10c, 0x110] {
            assert_eq!(read32(&mut sys, regs + offset), 0);
        }
        write32(&mut sys, regs + 0x2094, 32);
        assert_eq!(read32(&mut sys, regs + 0x98), 32);
        write16(&mut sys, USB_DPRAM + 2, 0xabcd);
        write32(&mut sys, 0x4002_2000, 1 << 28);
        write32(&mut sys, regs + 0x40, 1);
        assert_eq!(read32(&mut sys, regs + 0x40), 4);
        assert_eq!(read32(&mut sys, regs + 0x98), 0);
        assert_eq!(read16(&mut sys, USB_DPRAM + 2), 0xabcd);
    }
}

#[test]
fn usb_host_mode_stops_the_writer() {
    let mut sys = system(MmioPolicy::Strict);
    cpu(&mut sys).r[0] = 3;
    cpu(&mut sys).r[1] = 0x5011_0040;
    sys.bus.sram_mut().load(PC, &STR.to_le_bytes());
    cpu(&mut sys).set_pc(PC);
    sys.step_one();
    assert_eq!(sys.halt_reason(), Some("unsupported: USBCTRL host mode"));
}

#[test]
fn leniency_cannot_bypass_usbctrl_permissions() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        for addr in [USB_DPRAM, 0x5011_2094] {
            let mut sys = system(policy);
            write32(&mut sys, 0x4006_3048, 0xacce_0010);
            cpu(&mut sys).r[0] = 32;
            cpu(&mut sys).r[1] = addr;
            sys.bus.sram_mut().load(PC, &STR.to_le_bytes());
            cpu(&mut sys).set_pc(PC);
            sys.step_one();
            assert!(sys.is_halted());
            assert_eq!(sys.lenient_mmio_warning_count(), 0);
        }
    }
}
