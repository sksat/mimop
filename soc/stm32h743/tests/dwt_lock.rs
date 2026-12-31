//! Software lock of the DWT. DDI 0489 lists the registers of the Cortex-M7,
//! DDI 0553B D1.2.64 and D1.2.65 define them.
mod common;
use common::program;
use mimop::debug::DebugTarget;
use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_stm32h743::system::Stm32h743System as System;

const DEMCR: u32 = 0xe000_edfc;
const CTRL: u32 = 0xe000_1000;
const CYCCNT: u32 = 0xe000_1004;
const LAR: u32 = 0xe000_1fb0;
const LSR: u32 = 0xe000_1fb4;
const KEY: u32 = 0xc5ac_ce55;

fn start_counter(s: &mut System) {
    s.cpu_write32(DEMCR, 1 << 24).unwrap();
    s.cpu_write32(CYCCNT, 5).unwrap();
    s.cpu_write32(CTRL, 1).unwrap();
}
fn debug_read(s: &mut System, address: u32) -> u32 {
    let mut b = [0; 4];
    assert_eq!(s.read_memory_mut(address, &mut b), 4);
    u32::from_le_bytes(b)
}

#[test]
fn locked_registers_ignore_writes_until_the_key() {
    let mut s = program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(LSR), Ok(3));
    start_counter(&mut s);
    s.run_until(Tick(100));
    assert_eq!(s.cpu_read32(CTRL), Ok(0));
    assert_eq!(s.cpu_read32(CYCCNT), Ok(0));

    s.cpu_write32(LAR, KEY).unwrap();
    assert_eq!(s.cpu_read32(LSR), Ok(1));
    start_counter(&mut s);
    s.run_until(Tick(150));
    assert_eq!(s.cpu_read32(CYCCNT), Ok(55));

    s.cpu_write32(LAR, 0).unwrap();
    s.cpu_write32(CTRL, 0).unwrap();
    s.cpu_write32(CYCCNT, 0).unwrap();
    s.run_until(Tick(160));
    assert_eq!((s.cpu_read32(LSR), s.cpu_read32(CYCCNT)), (Ok(3), Ok(65)));
}

#[test]
fn a_system_reset_keeps_the_lock_and_power_on_sets_it() {
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(LAR, KEY).unwrap();
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(LSR), Ok(1));
    let mut copy = System::new(None);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(copy.cpu_read32(LSR), Ok(1));
    s.cpu_write32(LAR, 1).unwrap();
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(LSR), Ok(3));
}

#[test]
fn a_debugger_passes_the_lock_without_seeing_it() {
    let mut s = program(&[0xe7fe]);
    assert_eq!(debug_read(&mut s, LSR), 0);
    for (address, value) in [(DEMCR, 1u32 << 24), (LAR, KEY), (CYCCNT, 7), (CTRL, 1)] {
        assert_eq!(s.write_memory(address, &value.to_le_bytes()), 4);
    }
    s.run_until(Tick(20));
    assert_eq!(debug_read(&mut s, CYCCNT), 27);
    assert_eq!(s.cpu_read32(LSR), Ok(3));
}
