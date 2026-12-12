use essiun_core::{
    board::{BoardControl, BoardSystem, UartRxAccept},
    board_io::BoardInput,
    fault::{Fault, UartLineError},
    state::SaveState,
    time::Tick,
};
use essiun_nucleo_g071rb::NucleoG071rbSystem;

#[test]
fn capability_ranges_and_unsupported_faults() {
    let mut board = NucleoG071rbSystem::new();
    let caps = board.fault_capabilities();
    assert_eq!(caps.registers.len(), 1);
    assert!(caps.registers[0].1.contains(&"xpsr".to_owned()));
    assert_eq!(
        (caps.flash[0].base, caps.flash[0].len),
        (0x0800_0000, 128 * 1024)
    );
    assert_eq!(
        (caps.sram[0].base, caps.sram[0].len),
        (0x2000_0000, 36 * 1024)
    );
    assert_eq!(
        caps.uart_rx_errors[0].1,
        vec![
            UartLineError::Framing,
            UartLineError::Parity,
            UartLineError::Noise,
            UartLineError::Break
        ]
    );
    assert_eq!(caps.dma_channels, 0);
    assert!(!caps.watchdog_reset);
    board
        .inject_fault(&Fault::RegXor {
            core: 0,
            reg: "r0".into(),
            xor: 1,
        })
        .unwrap();
    assert_eq!(board.soc().cpu().r[0], 1);
}

#[test]
fn pending_vcp_line_error_survives_restore() {
    let Some(elf) = essiun_testkit::firmware::build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "dma")
    else {
        return;
    };
    let mut reference = NucleoG071rbSystem::new();
    reference.load_elf(&elf).unwrap();
    reference.run_until(Tick(1000));
    let due = match reference.push_uart_rx_paced_error(0, b'X', UartLineError::Framing) {
        UartRxAccept::Accepted {
            due_tick: Some(tick),
        } => tick,
        other => panic!("{other:?}"),
    };
    let state = reference.save_state().unwrap();
    let mut restored = NucleoG071rbSystem::new();
    restored.restore_state(&state).unwrap();
    reference.run_until(Tick(due + 1));
    restored.run_until(Tick(due + 1));
    assert!(reference.snapshot() == restored.snapshot());
    assert_ne!(
        reference.soc().bus().usart[1].config(0x1c).unwrap() & (1 << 1),
        0
    );
}
