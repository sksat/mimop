use mimop_core::{
    board::{BoardControl, BoardSystem, UartRxAccept},
    board_io::BoardInput,
    fault::{Fault, UartLineError},
    state::SaveState,
    time::Tick,
};
use mimop_nucleo_l476rg::NucleoL476rgSystem;

#[test]
fn capability_ranges_and_unsupported_faults() {
    let mut board = NucleoL476rgSystem::new();
    let caps = board.fault_capabilities();
    assert_eq!(caps.registers.len(), 1);
    assert!(caps.registers[0].1.contains(&"xpsr".to_owned()));
    assert_eq!(
        (caps.flash[0].base, caps.flash[0].len),
        (0x0800_0000, 1024 * 1024)
    );
    assert_eq!(
        (caps.sram[0].base, caps.sram[0].len),
        (0x2000_0000, 96 * 1024)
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
    assert!(caps.watchdog_reset);
    board
        .inject_fault(&Fault::RegXor {
            core: 0,
            reg: "r0".into(),
            xor: 1,
        })
        .unwrap();
    assert_eq!(board.soc().cpu().r[0], 1);
    board
        .soc_mut()
        .bus_mut()
        .load_flash(0, &[0, 0x10, 0, 0x20, 9, 0, 0, 8]);
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    assert_eq!(board.soc().last_watchdog_reset(), Some(("IWDG", Tick(0))));
    assert_eq!(
        (caps.sram[1].base, caps.sram[1].len),
        (0x10000000, 32 * 1024)
    );
    board
        .inject_fault(&Fault::FlashXor {
            addr: 0x080fffff,
            xor: 1,
        })
        .unwrap();
    assert_eq!(board.soc().peek(0x080fffff, 1), Some(254));
    for addr in [0x20017fff, 0x10000000, 0x2001ffff] {
        board
            .inject_fault(&Fault::SramXor { addr, xor: 42 })
            .unwrap();
        assert_eq!(board.soc().peek(addr as u32, 1), Some(42));
    }
    assert_eq!(board.soc().peek(0x20018000, 1), Some(42));
    assert_eq!(board.soc().peek(0x10007fff, 1), Some(42));
    assert!(
        board
            .inject_fault(&Fault::SramXor {
                addr: 0x20020000,
                xor: 1
            })
            .is_err()
    );
}

#[test]
fn pending_vcp_line_error_survives_restore() {
    let Some(elf) = mimop_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "dma")
    else {
        return;
    };
    let mut reference = NucleoL476rgSystem::new();
    reference.load_elf(&elf).unwrap();
    reference.run_until(Tick(1000));
    let due = match reference.push_uart_rx_paced_error(0, b'X', UartLineError::Framing) {
        UartRxAccept::Accepted {
            due_tick: Some(tick),
        } => tick,
        other => panic!("{other:?}"),
    };
    let state = reference.save_state().unwrap();
    let mut restored = NucleoL476rgSystem::new();
    restored.restore_state(&state).unwrap();
    reference.run_until(Tick(due + 1));
    restored.run_until(Tick(due + 1));
    assert!(reference.snapshot() == restored.snapshot());
    assert_ne!(
        reference
            .soc()
            .bus()
            .usart(mimop_stm32l476::usart::UsartId::Usart2)
            .peek(0x1c)
            .unwrap()
            & (1 << 1),
        0
    );
}

#[test]
fn flash_fault_invalidates_cached_instruction() {
    let mut b = NucleoL476rgSystem::new();
    // MOVS r0, #1 followed by a branch back to the same instruction.
    b.soc_mut()
        .bus_mut()
        .load_flash(0, &[0, 0x80, 1, 0x20, 9, 0, 0, 8, 1, 0x20, 0xfd, 0xe7]);
    b.reset().unwrap();
    b.run_until(Tick(10));
    assert_eq!(b.soc().cpu().r[0], 1);
    b.inject_fault(&Fault::FlashXor {
        addr: 0x08000008,
        xor: 3,
    })
    .unwrap();
    b.run_until(Tick(12));
    assert_eq!(b.soc().cpu().r[0], 2);
}

#[test]
fn vcp_error_flags_and_break_data() {
    for (error, flag, byte) in [
        (UartLineError::Framing, 2, b'X'),
        (UartLineError::Noise, 4, b'X'),
        (UartLineError::Parity, 1, b'X'),
        (UartLineError::Break, 2, 0),
    ] {
        let Some(elf) =
            mimop_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "hello")
        else {
            return;
        };
        let mut b = NucleoL476rgSystem::new();
        b.load_elf(&elf).unwrap();
        b.run_until(Tick(10_000));
        if error == UartLineError::Parity {
            b.soc_mut().cpu_write32(0x4000_4400, 0).unwrap();
            b.soc_mut().cpu_write32(0x4000_4400, 0x405).unwrap();
        }
        let UartRxAccept::Accepted {
            due_tick: Some(due),
        } = b.push_uart_rx_paced_error(0, b'X', error)
        else {
            panic!("{error:?}")
        };
        b.run_until(Tick(due + 1));
        assert_eq!(
            b.soc_mut().cpu_read32(0x4000_441c).unwrap() & 7,
            flag,
            "{error:?}"
        );
        assert_eq!(
            b.soc_mut().cpu_read32(0x4000_4424).unwrap(),
            u32::from(byte)
        );
    }
}
