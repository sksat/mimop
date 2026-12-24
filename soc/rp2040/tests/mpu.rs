use essiun_core::{
    board::{FaultPolicy, MmioPolicy},
    debug::DebugTarget,
    state::SaveState,
    time::Tick,
};
use essiun_rp2040::{core::RpScs, cpu::CpuState, system::Rp2040System as System};

#[path = "../../tests/pmsav6_contract.rs"]
mod pmsav6_contract;
use pmsav6_contract::*;

const SP: u32 = 0x2004_0000;
const HALT_CONTEXT: &str = " at core 0 PC=0x20000100, tick=0";

trait Core0 {
    fn cpu(&self) -> &CpuState;
    fn cpu_mut(&mut self) -> &mut CpuState;
    fn scs(&self) -> &RpScs;
}

impl Core0 for System {
    fn cpu(&self) -> &CpuState {
        &self.core0.cpu
    }
    fn cpu_mut(&mut self) -> &mut CpuState {
        &mut self.core0.cpu
    }
    fn scs(&self) -> &RpScs {
        &self.core0.scs
    }
}

fn new_system() -> System {
    System::new()
}

fn reset(s: &mut System) {
    s.reset();
}

fn write_ppb(s: &mut System, a: u32, v: u32) {
    assert!(s.write_ppb(0, a, v));
}

fn tick(s: &System) -> Tick {
    s.current_tick
}

fn peek32(s: &System, a: u32) -> Option<u32> {
    let mut b = [0; 4];
    (s.read_memory(a, &mut b) == 4).then(|| u32::from_le_bytes(b))
}

fn lockup(s: &System) -> Option<String> {
    s.lockup_report().map(|r| r.cause)
}

fn assert_unstack_lockup(s: &System) {
    assert!(lockup(s).is_some());
}

fn clear_event(s: &mut System) {
    s.core0.clear_event();
}

fn assert_event(s: &System) {
    assert!(s.core0.event_register());
}

fn assert_step(s: &mut System) {
    assert!(s.step_one().is_some());
}

fn assert_invalid_write(s: &mut System, a: u32, v: u32) {
    // Invalid PPB writes halt the RP2040, so isolate the probe from instruction execution.
    let mut probe = s.fork().unwrap();
    assert!(!probe.write_ppb(0, a, v));
    assert!(probe.is_halted());
    assert_eq!(probe.scs().mpu(), s.scs().mpu());
}

fn assert_reserved_write(s: &mut System, a: u32) {
    assert!(!s.write_ppb(0, a, 42));
}

fn assert_fetch_context(r: &str) {
    assert!(r.contains("200001fe"), "{r}");
}

fn assert_frame_context(s: &System) {
    assert!(s.lockup_report().is_none());
    assert!(s.halt_reason().unwrap().contains("core 0"));
    #[cfg(feature = "profile")]
    if s.cpu().ipsr == 0 {
        assert_eq!(s.profile.irq_entries, 0);
    }
}

fn run_peripheral_fetch(s: &mut System) {
    s.periph.sio.write(1, 0x54, 0xbf00_bf00);
    s.run_until(Tick(1));
    assert_eq!(s.periph.sio.read(0, 0x50) & 1, 1, "fetch popped the FIFO");
}

#[test]
fn subword_mpu_access_is_unmapped() {
    check_subword_access("Unmapped");
}

#[test]
fn unprivileged_ppb_sio_and_special_registers() {
    check_unprivileged(0xd000_0000);
}

#[test]
fn cpu_mpu_registers_are_independent() {
    let mut s = program(&[0x6008, 0x680a, 0x684b]);
    s.launch_core1(PC | 1, SP - 256, PC - 256);
    for (i, c) in [&mut s.core0, &mut s.core1].into_iter().enumerate() {
        c.cpu.r[0] = i as u32 + 2;
        c.cpu.r[1] = CTRL + 4;
    }
    s.run_until(Tick(3));
    assert_eq!(s.core0.cpu.r[2], 2);
    assert_eq!(s.core1.cpu.r[2], 3);
    assert_eq!(s.core0.cpu.r[3], 2);
    assert_eq!(s.core1.cpu.r[3], 3);
    let mut b = [0; 4];
    assert_eq!(s.read_memory(CTRL - 4, &mut b), 4);
    assert_eq!(u32::from_le_bytes(b), 8 << 8);
}

#[test]
fn dma_ignores_cpu_regions() {
    use essiun_rp2040::bus::WriteKind;
    let mut s = program(&[0xe7fe]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.bus.sram_mut().write32(DATA, 42);
    for (a, v) in [(0, DATA), (4, DATA + 4), (8, 1), (12, 9 | (63 << 15))] {
        s.dma.write_reg(a, v, WriteKind::Normal);
    }
    s.run_until(Tick(20));
    assert_eq!(s.bus.sram().read32(DATA + 4), Some(42));
}

#[test]
fn denied_fetch_never_pops_fifo_and_mpu_only_code_is_not_cached() {
    let mut s = program(&[]);
    s.periph.sio.fifo.drain_rx(0);
    s.periph.sio.write(1, 0x54, 0xbf00_bf00);
    s.core0.cpu.pc = 0xd000_0058;
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    enable(&mut s, 1);
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("AccessViolation"));
    assert_eq!(s.periph.sio.read(0, 0x50) & 1, 1);

    let mut s = program(&[]);
    s.periph.sio.fifo.drain_rx(0);
    region(&mut s, 0, 0xd000_0000, RW);
    enable(&mut s, 1);
    for value in [1, 2] {
        s.periph.sio.write(1, 0x54, 0x2000 | value);
        s.core0.cpu.pc = 0xd000_0058;
        s.step_one();
        assert_eq!(s.core0.cpu.r[0], value);
    }
}

#[test]
fn protected_cpu1_retries_a_contended_store() {
    let mut s = program(&[0x6008, 0xe7fe]);
    s.launch_core1(PC | 1, SP - 256, PC - 256);
    s.core0.cpu.r[0] = 42;
    s.core1.cpu.r[0] = 43;
    s.core1.cpu.r[1] = DATA;
    assert!(s.write_ppb(1, CTRL, 5));
    s.step_one();
    assert_eq!(s.core1.cpu.pc, PC);
    assert_eq!(s.bus.sram().read32(DATA), Some(42));
    s.step_one();
    assert_eq!(s.core1.cpu.pc, PC + 2);
    assert_eq!(s.bus.sram().read32(DATA), Some(43));
}

#[test]
fn disabled_mpu_is_programmed_under_both_mmio_policies() {
    for mmio in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        // The batched path reaches the registers only by replaying the instruction.
        let mut s = program(&[0x6008, 0x680a, 0xc903, 0xe7fe]);
        s.set_mmio_policy(mmio);
        s.core0.cpu.r[0] = 7;
        s.core0.cpu.r[1] = CTRL + 4;
        s.run_until(Tick(3));
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        assert_eq!(s.core0.scs.read_mpu(CTRL + 4), Some(7));
        assert_eq!(s.core0.cpu.r[2], 7);
        assert_eq!((s.core0.cpu.r[0], s.core0.cpu.r[1]), (7, 7));
        assert_eq!(s.core0.cpu.pc, PC + 6);

        for (off, val, msg) in [(0, 2, "HFNMIENA"), (4, 8, "RNR"), (8, 24, "RBAR")] {
            let mut s = program(&[0x6008]);
            s.set_mmio_policy(mmio);
            s.core0.cpu.r[0] = val;
            s.core0.cpu.r[1] = CTRL + off;
            s.run_until(Tick(4));
            let r = s.halt_reason().unwrap();
            assert!(r.contains(msg) && r.contains("20000100"), "{r}");
            assert_eq!(s.core0.cpu.pc, PC);
        }
    }
}

#[test]
fn mpu_loop_firmware_stays_unprivileged() {
    let Some(elf) = essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "mpu_loop")
    else {
        return;
    };
    let mut s = System::new();
    s.load_elf(&elf).unwrap();
    s.run_until(Tick(2000));
    assert_eq!((s.core0.cpu.ipsr, s.core0.cpu.control), (0, 1));
    assert_eq!(s.core0.scs.read_mpu(CTRL), Some(5));
    assert_ne!(s.bus.sram().read32(0x2001_0000), Some(0));
    assert!(s.batched_ticks() > 1900);
    assert!(s.fused_ticks() > 1800);
}

#[test]
fn restore_unprivileged_ppb_and_core1_mpu() {
    for (core, mpu) in [(0, false), (1, false), (1, true)] {
        let mut s = program(&[0x6808]);
        if core == 1 {
            s.core0.cpu.pc = PC + 16;
            s.bus.sram_mut().load(PC + 16, &0xe7feu16.to_le_bytes());
            s.launch_core1(PC | 1, SP - 256, PC - 256);
        }
        if mpu {
            s.core1.cpu.r[1] = DATA;
            s.write_ppb(1, CTRL + 8, DATA);
            s.write_ppb(1, CTRL + 12, 15);
            s.write_ppb(1, CTRL, 5);
        } else {
            assert!(s.write_register(core, 22, 1));
            if core == 0 {
                s.core0.cpu.r[1] = CTRL;
            } else {
                s.core1.cpu.r[1] = CTRL;
            }
        }
        let mut restored = System::new();
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        for mut x in [restored, s.fork().unwrap()] {
            x.step_one();
            let c = if core == 0 { &x.core0 } else { &x.core1 };
            assert_eq!(c.cpu.ipsr, 3, "core {core}, MPU {mpu}");
        }
    }
}

#[test]
fn restore_rejects_invalid_mpu() {
    use essiun_core::state::{StateCodec, StateError};
    let mut s = program(&[]);
    let base = 0x2345_6700u32;
    region(&mut s, 0, base, RW);
    s.write_ppb(0, CTRL + 4, 7);
    enable(&mut s, 5);
    let bytes = s.save_state_with(StateCodec::Postcard).unwrap();
    let marker = postcard::to_allocvec(&(5u32, 7u32, base, RW)).unwrap();
    let mut offsets = bytes
        .windows(marker.len())
        .enumerate()
        .filter(|(_, w)| *w == marker);
    let start = offsets.next().unwrap().0;
    assert!(offsets.next().is_none());
    // Keep the encoded length fixed so only MPU validation can reject the bank.
    for (rnr, attr) in [(8u32, RW), (7, RW | 1 << 6)] {
        let mut corrupt = bytes.clone();
        let replacement = postcard::to_allocvec(&(5u32, rnr, base, attr)).unwrap();
        corrupt[start..start + marker.len()].copy_from_slice(&replacement);
        let (body, crc) = corrupt.split_at_mut(bytes.len() - 4);
        crc.copy_from_slice(&crc32fast::hash(body).to_le_bytes());
        assert!(matches!(
            System::new().restore_state(&corrupt),
            Err(StateError::InvalidState(_))
        ));
    }
}
