use essiun_core::exec_observe::{ExecEvent, NoObserver, RecordingObserver};
use essiun_core::state::SaveState;
use essiun_stm32f411::system::Stm32f411System;

const BASE: u32 = 0x0800_0040;

fn machine() -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&(BASE | 1).to_le_bytes());
    for (i, word) in [0xf000u16, 0xf802, 0x2001, 0xe7fe, 0x2002, 0x4770]
        .iter()
        .enumerate()
    {
        flash[0x40 + i * 2..0x42 + i * 2].copy_from_slice(&word.to_le_bytes());
    }
    sys.bus_mut().load_flash(0, &flash);
    sys.reset().unwrap();
    sys
}

#[test]
fn bl_return_stream_uses_instruction_start_addresses() {
    let mut sys = machine();
    let mut obs = RecordingObserver::default();
    for _ in 0..4 {
        assert!(sys.step_one_observed(&mut obs));
    }
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: BASE + 8,
                tick: 1,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: BASE + 10,
                tick: 2,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: BASE + 4,
                tick: 3,
                ticks: 1
            },
        ]
    );
}

#[test]
fn observed_steps_preserve_machine_state() {
    let mut plain = machine();
    let mut observed = machine();
    let mut obs = NoObserver;
    for _ in 0..16 {
        assert_eq!(plain.step_one(), observed.step_one_observed(&mut obs));
    }
    assert_eq!(plain.save_state().unwrap(), observed.save_state().unwrap());
}

#[test]
fn firmware_reset_retires_store_and_rearms_observation() {
    fn resetting_machine() -> Stm32f411System {
        let mut sys = machine();
        sys.bus_mut().load_flash(0x40, &0x6008u16.to_le_bytes());
        sys.cpu_mut().r[0] = 0x05fa_0004;
        sys.cpu_mut().r[1] = 0xe000_ed0c;
        sys
    }

    let mut plain = resetting_machine();
    let mut observed = resetting_machine();
    let mut obs = RecordingObserver::default();
    for _ in 0..2 {
        assert_eq!(plain.step_one(), observed.step_one_observed(&mut obs));
    }
    assert_eq!(plain.save_state().unwrap(), observed.save_state().unwrap());
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::CoreReset {
                core: 0,
                pc: BASE,
                tick: 0
            },
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 1,
                ticks: 1
            },
        ]
    );
}

#[test]
fn svc_retirement_precedes_exception_entry() {
    let mut sys = machine();
    sys.bus_mut()
        .load_flash(11 * 4, &(0x0800_0081u32).to_le_bytes());
    sys.bus_mut().load_flash(0x40, &0xdf00u16.to_le_bytes());
    sys.bus_mut().load_flash(0x80, &0xe7feu16.to_le_bytes());
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 11,
                return_pc: BASE + 2,
                handler_pc: 0x0800_0080,
                tick: 1
            },
        ]
    );
}

#[test]
fn undefined_instruction_enters_fault_without_retirement() {
    let mut sys = machine();
    sys.bus_mut()
        .load_flash(3 * 4, &(0x0800_0081u32).to_le_bytes());
    sys.bus_mut().load_flash(0x40, &0xde00u16.to_le_bytes());
    sys.bus_mut().load_flash(0x80, &0xe7feu16.to_le_bytes());
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [ExecEvent::ExceptionEntry {
            core: 0,
            exception: 3,
            return_pc: BASE,
            handler_pc: 0x0800_0080,
            tick: 1,
        }]
    );
}

#[test]
fn boundary_entry_uses_frame_before_handler_push() {
    let mut sys = machine();
    sys.bus_mut()
        .load_flash(14 * 4, &(0x0800_0081u32).to_le_bytes());
    sys.bus_mut().load_flash(0x80, &0xb510u16.to_le_bytes()); // push {r4, lr}
    sys.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 14,
                return_pc: BASE,
                handler_pc: 0x0800_0080,
                tick: 0
            },
            ExecEvent::Retired {
                core: 0,
                pc: 0x0800_0080,
                tick: 0,
                ticks: 1
            },
        ]
    );
}

#[test]
fn psp_thread_entry_reads_psp_frame() {
    let mut sys = machine();
    sys.bus_mut()
        .load_flash(14 * 4, &(0x0800_0081u32).to_le_bytes());
    sys.bus_mut().load_flash(0x80, &0xe7feu16.to_le_bytes());
    sys.cpu_mut().set_sp_process(0x2001_0000);
    sys.cpu_mut().set_control_bits(2);
    sys.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events[0],
        ExecEvent::ExceptionEntry {
            core: 0,
            exception: 14,
            return_pc: BASE,
            handler_pc: 0x0800_0080,
            tick: 0,
        }
    );
}

#[test]
fn tail_chain_reports_original_interrupted_pc() {
    let mut sys = machine();
    sys.bus_mut()
        .load_flash(14 * 4, &0x0800_0081u32.to_le_bytes());
    sys.bus_mut()
        .load_flash(15 * 4, &0x0800_00a1u32.to_le_bytes());
    sys.bus_mut().load_flash(0x80, &0x4770u16.to_le_bytes());
    sys.bus_mut().load_flash(0xa0, &0xe7feu16.to_le_bytes());
    sys.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    let mut obs = RecordingObserver::default();
    sys.step_one_observed(&mut obs);
    sys.cpu_write32(0xe000_ed04, 1 << 26).unwrap();
    sys.step_one_observed(&mut obs);
    assert!(obs.events.windows(2).any(|pair| matches!(
        pair,
        [
            ExecEvent::ExceptionReturn {
                return_pc: BASE,
                ..
            },
            ExecEvent::ExceptionEntry {
                exception: 15,
                return_pc: BASE,
                handler_pc: 0x0800_00a0,
                ..
            }
        ]
    )));
}

#[test]
fn boundary_handler_svc_records_both_entries() {
    let mut sys = machine();
    sys.bus_mut()
        .load_flash(14 * 4, &0x0800_0081u32.to_le_bytes());
    sys.bus_mut()
        .load_flash(11 * 4, &0x0800_00a1u32.to_le_bytes());
    sys.bus_mut().load_flash(0x80, &0xdf00u16.to_le_bytes());
    sys.bus_mut().load_flash(0xa0, &0xe7feu16.to_le_bytes());
    sys.cpu_write32(0xe000_ed20, 0x00ff_0000).unwrap();
    sys.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    let mut obs = RecordingObserver::default();
    sys.step_one_observed(&mut obs);
    assert_eq!(
        obs.events,
        [
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 14,
                return_pc: BASE,
                handler_pc: 0x0800_0080,
                tick: 0
            },
            ExecEvent::Retired {
                core: 0,
                pc: 0x0800_0080,
                tick: 0,
                ticks: 1
            },
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 11,
                return_pc: 0x0800_0082,
                handler_pc: 0x0800_00a0,
                tick: 1
            },
        ]
    );
}
