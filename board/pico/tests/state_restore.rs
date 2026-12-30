use mimop_core::board::{BoardSystem, UartRxAccept};
use mimop_core::board_io::{BoardInput, BoardSignals};
use mimop_core::debug::DebugTarget;
use mimop_core::fault::Fault;
use mimop_core::state::{SaveState, StateError};
use mimop_core::time::Tick;
use mimop_pico::PicoSystem;
use mimop_xiao_rp2040::XiaoRp2040System;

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
fn uart_error_pending_wire_restores_and_step_matches_batch() {
    use mimop_core::fault::UartLineError;
    let mut stepped = PicoSystem::new();
    stepped
        .soc_mut()
        .bus
        .sram_mut()
        .load(0x2000_0100, &[0xfe, 0xe7]);
    stepped.soc_mut().core0.cpu.pc = 0x2000_0100;
    stepped.soc_mut().periph.uart0.write(0x030, 0x301);
    stepped
        .soc_mut()
        .periph
        .uart0
        .set_rx_baud_override(Some(115_200));
    let UartRxAccept::Accepted {
        due_tick: Some(due),
    } = stepped.push_uart_rx_paced_error(0, b'F', UartLineError::Framing)
    else {
        panic!()
    };
    let bytes = stepped.save_state().unwrap();
    let mut batch = PicoSystem::new();
    batch.restore_state(&bytes).unwrap();
    while stepped.current_tick().0 <= due {
        assert!(BoardSystem::step_one(&mut stepped));
    }
    batch.run_until(stepped.current_tick());
    assert_eq!(stepped.save_state().unwrap(), batch.save_state().unwrap());
    assert_eq!(
        stepped.soc_mut().periph.uart0.read_dr(),
        u32::from(b'F') | (1 << 8)
    );
    assert_eq!(
        batch.soc_mut().periph.uart0.read_dr(),
        u32::from(b'F') | (1 << 8)
    );
}

#[test]
fn injected_sram_instruction_is_seen_by_step_and_batch_after_restore() {
    let mut step = PicoSystem::new();
    let pc = 0x2000_0100;
    step.soc_mut()
        .bus
        .sram_mut()
        .load(pc, &[0x01, 0x20, 0xfd, 0xe7]);
    step.soc_mut().core0.cpu.pc = pc;
    assert!(BoardSystem::step_one(&mut step));
    assert!(BoardSystem::step_one(&mut step));
    assert_eq!(step.soc().core0.cpu.r[0], 1);
    step.inject_fault(&Fault::SramXor {
        addr: u64::from(pc),
        xor: 2,
    })
    .unwrap();
    let bytes = step.save_state().unwrap();
    let mut batch = PicoSystem::new();
    batch.restore_state(&bytes).unwrap();
    for _ in 0..4 {
        assert!(BoardSystem::step_one(&mut step));
    }
    batch.run_until(step.current_tick());
    assert_eq!(step.soc().core0.cpu.r[0], 3);
    assert_eq!(step.save_state().unwrap(), batch.save_state().unwrap());
}

#[test]
fn injected_data_is_seen_by_next_load() {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0100;
    board
        .soc_mut()
        .bus
        .sram_mut()
        .load(pc, &[0x08, 0x68, 0xfd, 0xe7]);
    board.soc_mut().core0.cpu.pc = pc;
    board.soc_mut().core0.cpu.r[1] = 0x2000_0200;
    assert!(BoardSystem::step_one(&mut board));
    assert!(BoardSystem::step_one(&mut board));
    board
        .inject_fault(&Fault::SramXor {
            addr: 0x2000_0200,
            xor: 0x45,
        })
        .unwrap();
    assert!(BoardSystem::step_one(&mut board));
    assert_eq!(board.soc().core0.cpu.r[0], 0x45);
}

#[test]
fn pico_variant_and_override_continue_after_restore() {
    use mimop_rp_common::errata::{Package, Rp2040Stepping, Stepping};
    use mimop_rp2040::bus::WriteKind;
    use mimop_rp2040::errata::{ChipVariant, ErrataConfig, Override, RP2040_E1};
    let variant = ChipVariant::new(Stepping::Rp2040(Rp2040Stepping::B0), Package::Qfn56).unwrap();
    let mut original = PicoSystem::with_errata(
        ErrataConfig::new(variant).with_override("RP2040-E1", Override::ForceOff),
    )
    .unwrap();
    let mut default = PicoSystem::new();
    // Keep each board’s main core in SRAM while the watchdog counts down.
    for board in [&mut original, &mut default] {
        let pc = 0x2000_0100;
        board.soc_mut().bus.sram_mut().load(pc, &[0xfe, 0xe7]);
        board.soc_mut().core0.cpu.pc = pc;
    }
    original.run_until(Tick(200));
    let bytes = original.save_state().unwrap();
    let mut restored = PicoSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.soc().variant(), variant);
    assert!(!restored.soc().errata().has(RP2040_E1));
    assert_eq!(restored.save_state().unwrap(), bytes);
    for board in [&mut original, &mut restored, &mut default] {
        let now = board.soc().current_tick.0;
        board
            .soc_mut()
            .periph
            .watchdog
            .write(4, 100, WriteKind::Normal, now);
        board
            .soc_mut()
            .periph
            .watchdog
            .write(0, 1 << 30, WriteKind::Normal, now);
        let staged = board.save_state().unwrap();
        board.restore_state(&staged).unwrap();
        board.run_until(Tick(now + 1_000));
    }
    let remaining = |board: &PicoSystem| {
        board
            .soc()
            .periph
            .watchdog
            .read(0, board.soc().current_tick.0)
            & 0x00ff_ffff
    };
    assert_eq!(remaining(&original), remaining(&restored));
    assert_ne!(remaining(&original), remaining(&default));
    assert_eq!(
        original.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}

#[test]
fn board_inputs_and_paced_rx_continue_after_restore() {
    let mut original = board();
    original.drive_gpio(2, Some(true)).unwrap();
    original.set_adc_voltage(0, 1.25).unwrap();
    original.set_button("bootsel", true).unwrap();
    original.set_usb_attached(true);
    BoardInput::set_uart_rx_baud_override(&mut original, 0, Some(9600));
    BoardInput::push_uart_rx_paced(&mut original, 0, b'A');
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
        mimop_core::board_io::BoardSignals::gpio_output_state(&restored),
        mimop_core::board_io::BoardSignals::gpio_output_state(&original)
    );
    let uart = mimop_core::board_io::BoardSignals::drain_uart_tx(&mut restored, 0);
    assert!(!uart.is_empty());
    assert_eq!(
        uart,
        mimop_core::board_io::BoardSignals::drain_uart_tx(&mut original, 0)
    );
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
    pico.load_components(&mimop_components::gpio::graph::GpioWiring {
        components: vec![],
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
