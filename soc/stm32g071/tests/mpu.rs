use essiun_core::{
    board::{FaultPolicy, MmioPolicy},
    debug::DebugTarget,
    state::SaveState,
    time::Tick,
};
use essiun_stm32g071::system::Stm32g071System as System;

#[path = "../../tests/pmsav6_contract.rs"]
mod pmsav6_contract;
use pmsav6_contract::*;

const SP: u32 = 0x2000_8000;
const HALT_CONTEXT: &str = " at PC=0x20000100, tick=0";

fn new_system() -> System {
    System::new(None)
}

fn reset(s: &mut System) {
    s.bus_mut().load_flash(4, &(PC | 1).to_le_bytes());
    s.reset().unwrap();
}

fn write_ppb(s: &mut System, a: u32, v: u32) {
    s.cpu_write32(a, v).unwrap();
}

fn tick(s: &System) -> Tick {
    s.current_tick()
}

fn peek32(s: &System, a: u32) -> Option<u32> {
    s.peek(a, 4)
}

fn lockup(s: &System) -> Option<&str> {
    s.halt_reason().filter(|r| r.contains("lockup"))
}

fn assert_unstack_lockup(s: &System) {
    assert_eq!(s.halt_reason(), Some("lockup: unstacking fault"));
}

fn assert_step(s: &mut System) {
    assert!(s.step_one());
}

fn assert_invalid_write(s: &mut System, a: u32, v: u32) {
    assert!(matches!(
        s.cpu_write32(a, v),
        Err(essiun_core::bus::BusError::AccessViolation { .. })
    ));
}

fn assert_reserved_write(s: &mut System, a: u32) {
    assert!(matches!(
        s.cpu_write32(a, 42),
        Err(essiun_core::bus::BusError::Unmapped { .. })
    ));
}

fn assert_fetch_context(r: &str) {
    assert!(r.ends_with(" at 0x20000200"), "{r}");
}

fn assert_frame_context(s: &System) {
    assert!(!s.halt_reason().unwrap().contains("lockup"));
}

fn clear_event(_: &mut System) {}

fn assert_event(_: &System) {}

fn run_peripheral_fetch(s: &mut System) {
    s.run_until(Tick(1));
}

#[test]
fn subword_mpu_access_reports_alignment() {
    check_subword_access("Alignment");
}

#[test]
fn flash_alias_permissions_use_fetch_address() {
    for base in [0, 0x0800_0000] {
        let mut s = program(&[]);
        s.bus_mut().load_flash(0, &0x2007u16.to_le_bytes());
        region(&mut s, 0, base, RW);
        enable(&mut s, 1);
        s.cpu_mut().pc = base;
        s.step_one();
        assert_eq!(s.cpu().r[0], 7);
        s.cpu_mut().pc = base ^ 0x0800_0000;
        s.step_one();
        assert_eq!(s.cpu().ipsr, 3);
    }
}

#[test]
fn raw_access_ignores_regions() {
    let mut s = program(&[0x6808]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.cpu_write32(DATA, 42).unwrap();
    assert_eq!(s.cpu_read32(DATA), Ok(42));
    let mut bytes = [0; 4];
    assert_eq!(s.read_memory(DATA, &mut bytes), 4);
    assert_eq!(u32::from_le_bytes(bytes), 42);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
}

#[test]
fn observed_frame_faults_enter_hardfault() {
    use essiun_core::exec_observe::{ExecEvent, RecordingObserver};
    for tail in [false, true] {
        let mut s = program(&[0xdf00]);
        if tail {
            s.cpu_mut().control = 2;
            s.cpu_mut().sp_process = SP - 256;
            s.step_one();
            assert_eq!(s.cpu().ipsr, 11);
        }
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        let mut obs = RecordingObserver::default();
        s.step_one_observed(&mut obs);
        let expected = if tail { PC + 64 } else { PC + 2 };
        assert!(
            matches!(obs.events.as_slice(), [
            ExecEvent::Retired { .. },
            ExecEvent::ExceptionEntry { exception: 3, return_pc, handler_pc, .. }
        ] if *return_pc == expected && *handler_pc == PC + 64),
            "{:?}",
            obs.events
        );
    }
}

#[test]
fn dma_ignores_cpu_regions() {
    let mut s = program(&[0xe7fe]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    for (a, v) in [
        (DATA, 42),
        (0x4002_1038, 1),
        (0x4002_0010, DATA),
        (0x4002_0014, DATA + 4),
        (0x4002_000c, 1),
        (0x4002_0008, 1 | 1 << 14),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(4));
    assert_eq!(s.cpu_read32(DATA + 4), Ok(42));
}

#[test]
fn restored_unprivileged_ppb_access_is_denied() {
    let mut s = program(&[0x6808]);
    s.cpu_mut().control = 1;
    s.cpu_mut().r[1] = CTRL;
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    let mut restored = System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    for mut x in [restored, s.fork().unwrap()] {
        x.run_until(Tick(2));
        let reason = x.halt_reason().unwrap();
        assert!(
            reason.contains("PrivilegeViolation") && reason.ends_with(" at 0xe000ed94"),
            "{reason}"
        );
    }
}

#[test]
fn invalid_hardfault_vector_locks_up() {
    for ctrl in [0, 5] {
        let mut s = program(&[0x6808]);
        s.cpu_write32(PC - 256 + 12, PC + 64).unwrap();
        s.cpu_mut().r[1] = 0x6000_0000;
        enable(&mut s, ctrl);
        s.step_one();
        assert_eq!(
            s.halt_reason(),
            Some("lockup: invalid exception vector Thumb state")
        );
    }
}

#[test]
fn debugger_mpu_register_round_trip() {
    let mut s = program(&[]);
    for (address, value) in [
        (CTRL + 4, 6u32),
        (CTRL + 8, DATA),
        (CTRL + 12, RW),
        (CTRL, 5),
    ] {
        assert_eq!(
            s.write_memory(address, &value.to_le_bytes()),
            4,
            "write at {address:#x}"
        );
    }
    for (address, value) in [
        (CTRL - 4, 0x800),
        (CTRL, 5),
        (CTRL + 4, 6),
        (CTRL + 8, DATA | 6),
        (CTRL + 12, RW),
    ] {
        let mut bytes = [0; 4];
        assert_eq!(s.read_memory_mut(address, &mut bytes), 4);
        assert_eq!(u32::from_le_bytes(bytes), value);
    }
}
