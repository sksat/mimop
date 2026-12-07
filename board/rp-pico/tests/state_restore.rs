use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::debug::DebugTarget;
use essiun_core::state::{SaveState, StateError};
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;
use essiun_xiao_rp2040::XiaoRp2040System;

fn board() -> PicoSystem {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0100;
    board
        .soc_mut()
        .bus
        .sram_mut()
        .load(pc, &[0x02, 0x49, 0x41, 0x20, 0x08, 0x60, 0xfc, 0xe7]);
    board
        .soc_mut()
        .bus
        .sram_mut()
        .load(pc + 12, &0x4003_4000u32.to_le_bytes());
    board.soc_mut().core0.cpu.pc = pc;
    board
}

#[test]
fn board_inputs_and_paced_rx_continue_after_restore() {
    let mut original = board();
    original.drive_gpio(2, Some(true)).unwrap();
    original.set_adc_voltage(0, 1.25).unwrap();
    original.set_button("bootsel", true).unwrap();
    original.set_usb_attached(true);
    BoardControl::set_uart_rx_baud_override(&mut original, 0, Some(9600));
    BoardControl::push_uart_rx_paced(&mut original, 0, b'A');
    BoardSystem::run_until(&mut original, Tick(37));
    let bytes = original.save_state().unwrap();
    let mut restored = PicoSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(
        restored.external_gpio_drive(),
        original.external_gpio_drive()
    );
    assert_eq!(restored.host_adc_millivolts(0), Some(1250));
    assert!(restored.bootsel_pressed());
    assert!(restored.usb_attached());
    BoardSystem::run_until(&mut original, Tick(200));
    BoardSystem::run_until(&mut restored, Tick(200));
    assert_eq!(
        BoardSystem::current_tick(&restored),
        BoardSystem::current_tick(&original)
    );
    assert_eq!(
        BoardSystem::gpio_output_state(&restored),
        BoardSystem::gpio_output_state(&original)
    );
    let uart = BoardSystem::drain_uart_tx(&mut restored, 0);
    assert!(!uart.is_empty());
    assert_eq!(uart, BoardSystem::drain_uart_tx(&mut original, 0));
    assert_eq!(
        restored.save_state().unwrap(),
        original.save_state().unwrap()
    );
    assert_eq!(
        restored.fork().unwrap().save_state().unwrap(),
        restored.save_state().unwrap()
    );
}

#[test]
fn board_identity_and_failure_are_atomic() {
    let mut pico = board();
    pico.set_bootsel(true);
    let bytes = pico.save_state().unwrap();
    let mut xiao = XiaoRp2040System::new();
    assert!(matches!(
        xiao.restore_state(&bytes),
        Err(StateError::IdMismatch { .. })
    ));
    let xiao_bytes = xiao.save_state().unwrap();
    assert!(matches!(
        pico.restore_state(&xiao_bytes),
        Err(StateError::IdMismatch { .. })
    ));
    let before = pico.save_state().unwrap();
    let mut corrupt = before.clone();
    corrupt[20] ^= 1;
    assert!(pico.restore_state(&corrupt).is_err());
    assert_eq!(pico.save_state().unwrap(), before);
}

#[test]
fn attached_circuit_is_rejected() {
    let mut pico = board();
    pico.load_circuit(&essiun_rp_pico::circuit::graph::CircuitGraph {
        devices: vec![],
        connections: vec![],
    })
    .unwrap();
    assert!(matches!(pico.save_state(), Err(StateError::Unsupported(_))));
}

#[test]
fn board_fork_retains_software_breakpoints() {
    let mut source = board();
    source.soc_mut().set_breakpoint(0x2000_0100).unwrap();
    let fork = source.fork().unwrap();
    assert!(fork.soc().has_breakpoint_at(0x2000_0100));
    let mut restored = PicoSystem::new();
    restored
        .restore_state(&source.save_state().unwrap())
        .unwrap();
    assert!(!restored.soc().has_breakpoint_at(0x2000_0100));
}
