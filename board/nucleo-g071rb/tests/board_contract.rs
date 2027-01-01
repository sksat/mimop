use mimop::board::Board;
use mimop::board_io::{BoardInput, BoardSignals};
use mimop::bus::BusAccessor;
use mimop::state::{SaveState, StateError};
use mimop_nucleo_g071rb::NucleoG071rb;

#[test]
fn observed_step_matches_plain_step_and_reports_retirement() {
    use mimop::exec_observe::{ExecEvent, RecordingObserver};
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    let mut plain = NucleoG071rb::new();
    let mut observed = NucleoG071rb::new();
    for board in [&mut plain, &mut observed] {
        board.soc_mut().bus_mut().load_flash(0, &image);
        board.soc_mut().reset().unwrap();
    }
    let mut obs = RecordingObserver::default();
    for _ in 0..3 {
        assert_eq!(
            plain.step_one(),
            observed.step_one_observed(&mut obs).unwrap()
        );
    }
    assert_eq!(plain.snapshot(), observed.snapshot());
    assert!(obs.events.iter().any(|event| matches!(
        event,
        ExecEvent::Retired {
            pc: 0x0800_0040,
            ..
        }
    )));
}

#[test]
fn pin_names_follow_bonded_pads() {
    let mut b = NucleoG071rb::new();
    for pin in ["PD7", "PD10", "PD15", "gpio55", "gpio63", "PF3"] {
        assert_eq!(b.pin_by_name(pin), None, "{pin}");
    }
    for (pin, index) in [("PD0", 48), ("PD6", 54), ("PD8", 56), ("PD9", 57)] {
        assert_eq!(b.pin_by_name(pin), Some(index), "{pin}");
    }
    // DS12232, Pinouts and pin description, LQFP64 column.
    for index in 80..83 {
        let name = format!("PF{}", index - 80);
        assert_eq!(b.pin_by_name(&name), Some(index));
        assert_eq!(b.pin_label(index), name);
        b.drive_gpio(index, Some(true)).unwrap();
        assert_ne!(b.external_gpio_upper().level & (1 << (index - 64)), 0);
    }
}

#[test]
fn um2324_fixed_wires_and_state_round_trip() {
    let mut board = NucleoG071rb::new();
    assert_eq!(board.board_name(), "nucleo-g071rb");
    assert_eq!(board.sys_clk_hz(), 16_000_000);
    assert_eq!(board.pin_by_name("LD4"), Some(5));
    assert_eq!(board.pin_by_name("B1"), Some(45));
    assert_eq!(board.pin_by_name("VCP_TX"), Some(2));
    assert_eq!(board.pin_by_name("VCP_RX"), Some(3));
    board
        .soc_mut()
        .bus_mut()
        .write32(&(), 0x4002_1034, 1 << 2)
        .unwrap();
    let moder = board.soc().bus().gpio[2].config(0);
    board
        .soc_mut()
        .bus_mut()
        .write32(&(), 0x5000_0800, moder & !(3 << 26))
        .unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 45), 0);
    assert_ne!(
        board.soc().bus().peek(0x5000_0810, 4).unwrap() & (1 << 13),
        0
    );
    board.set_button("B1", true).unwrap();
    assert_eq!(board.gpio_pad_levels().unwrap() & (1 << 45), 0);
    assert_eq!(
        board.soc().bus().peek(0x5000_0810, 4).unwrap() & (1 << 13),
        0
    );
    let saved = board.save_state().unwrap();
    let mut restored = NucleoG071rb::new();
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.snapshot(), board.snapshot());
    assert!(matches!(
        restored.restore_state(&[]),
        Err(StateError::Truncated) | Err(StateError::BadMagic)
    ));
    assert!(matches!(
        board.push_uart_rx_paced(1, b'x'),
        mimop::board::UartRxAccept::UnknownPort
    ));
}

#[test]
fn usart2_rx_is_routed_from_pa3_af1() {
    let mut board = NucleoG071rb::new();
    let bus = board.soc_mut().bus_mut();
    bus.write32(&(), 0x4002_1034, 1).unwrap();
    bus.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    let moder = bus.gpio[0].config(0);
    bus.write32(&(), 0x5000_0000, (moder & !(3 << 6)) | (2 << 6))
        .unwrap();
    bus.write32(&(), 0x5000_0020, 1 << 12).unwrap();
    bus.write32(&(), 0x4000_440c, 139).unwrap();
    bus.write32(&(), 0x4000_4400, 5).unwrap();
    assert!(matches!(
        board.push_uart_rx_paced(0, b'X'),
        mimop::board::UartRxAccept::Accepted {
            due_tick: Some(1390)
        }
    ));
    board.soc_mut().bus_mut().set_tick(mimop::time::Tick(1390));
    assert_ne!(
        board.soc().bus().peek(0x4000_441c, 4).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        board.soc().bus().peek(0x4000_4424, 4).unwrap() & 255,
        u32::from(b'X')
    );
}

// RM0444 §§33.5.5–6. Route PA2 to PA3 through the board pin interfaces.
#[test]
fn two_boards_exchange_uart_levels() {
    use mimop::time::Tick;
    let mut sender = NucleoG071rb::new();
    let mut receiver = NucleoG071rb::new();
    for (board, baud, enable) in [(&mut sender, 64, 9), (&mut receiver, 65, 5)] {
        let b = board.soc_mut().bus_mut();
        for (a, v) in [
            (0x4002_1034, 1),
            (0x4002_103c, 1 << 17),
            (0x5000_0000, 0xa0),
            (0x5000_0020, 0x1100),
            (0x4000_440c, baud),
            (0x4000_4400, enable),
        ] {
            b.write32(&(), a, v).unwrap();
        }
    }
    sender
        .soc_mut()
        .bus_mut()
        .write32(&(), 0x4000_4428, 0x69)
        .unwrap();
    let mut previous = None;
    for t in 0..1320 {
        sender.soc_mut().bus_mut().set_tick(Tick(t));
        receiver.soc_mut().bus_mut().set_tick(Tick(t));
        let out = sender.gpio_output_state();
        assert_ne!(out.output_enable & 4, 0);
        let high = out.output & 4 != 0;
        assert_eq!(sender.gpio_pad_levels().unwrap() & 4 != 0, high);
        if previous != Some(high) {
            receiver.drive_gpio(3, Some(high)).unwrap();
            previous = Some(high);
        }
    }
    let b = receiver.soc_mut().bus_mut();
    assert_eq!(b.read32(&(), 0x4000_441c).unwrap() & 0x2f, 32);
    assert_eq!(b.read32(&(), 0x4000_4424).unwrap(), 0x69);
}

// RM0444 §§33.5.6, 33.5.9, 33.5.18, 33.5.20. Connect USART2 PA2
// to USART1 PA10. The SIR transceiver inverts the optical link.
#[test]
fn two_controllers_use_observed_pads() {
    use mimop::time::Tick;
    for mode in ["lin", "ir", "low-power", "de", "auto", "inverted"] {
        let mut board = NucleoG071rb::new();
        let ir = matches!(mode, "ir" | "low-power");
        let b = board.soc_mut().bus_mut();
        let (tx, rx) = (0x4000_4400, 0x4001_3800);
        for (a, v) in [
            (0x4002_1034, 1),
            (0x4002_103c, 1 << 17),
            (0x4002_1040, 1 << 14),
            (0x5000_0000, 2 << 20 | 2 << 4 | 2 << 2),
            (0x5000_0020, 0x110),
            (0x5000_0024, 0x100),
            (tx + 12, 64),
            (rx + 12, if mode == "auto" { 128 } else { 64 }),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        for base in [tx, rx] {
            let cr2 = match mode {
                "lin" => 1 << 14 | 1 << 6,
                "auto" if base == rx => 1 << 20 | 3 << 21,
                "inverted" => {
                    if base == rx {
                        1 << 16
                    } else {
                        1 << 17
                    }
                }
                _ => 0,
            };
            let cr3 = match mode {
                "ir" => 2,
                "low-power" => 6,
                "de" if base == tx => 1 << 14,
                _ => 0,
            };
            b.write32(&(), base + 4, cr2).unwrap();
            b.write32(&(), base + 8, cr3).unwrap();
            if ir {
                b.write32(&(), base + 16, 3).unwrap();
            }
        }
        b.write32(&(), rx, 5).unwrap();
        b.write32(
            &(),
            tx,
            if mode == "de" {
                9 | 2 << 21 | 3 << 16
            } else {
                9
            },
        )
        .unwrap();
        if mode == "lin" {
            b.write32(&(), tx + 24, 2).unwrap();
        } else {
            b.write32(&(), tx + 40, 0x55).unwrap();
        }
        let mut prev = None;
        for t in 0..1520 {
            board.soc_mut().bus_mut().set_tick(Tick(t));
            let pads = board.gpio_pad_levels().unwrap();
            if mode == "de" {
                assert_eq!(pads & 2 != 0, (640..1300).contains(&t), "DE at {t}");
            }
            let high = (pads & 4 != 0) ^ ir;
            if prev != Some(high) {
                board.drive_gpio(10, Some(high)).unwrap();
                prev = Some(high);
            }
        }
        let b = board.soc_mut().bus_mut();
        let flags = b.read32(&(), rx + 28).unwrap();
        if mode == "lin" {
            assert_ne!(flags & 256, 0);
        } else {
            assert_eq!(flags & 0x2f, 32, "{mode}");
            assert_eq!(b.read32(&(), rx + 36).unwrap(), 0x55, "{mode}");
        }
    }
}

// RM0444 §33.5.15. Three open-drain transmitters share a pulled-up TX pad.
#[test]
fn half_duplex_resolved_readback() {
    use mimop::time::Tick;
    let mut boards = [
        NucleoG071rb::new(),
        NucleoG071rb::new(),
        NucleoG071rb::new(),
    ];
    for (board, (period, word)) in boards.iter_mut().zip([(64, 0xf7), (65, 0x7e), (63, 0xbf)]) {
        let b = board.soc_mut().bus_mut();
        for (address, value) in [
            (0x4002_1034, 1),
            (0x4002_103c, 1 << 17),
            (0x5000_0000, 2 << 4),
            (0x5000_0004, 4),
            (0x5000_000c, 1 << 4),
            (0x5000_0020, 1 << 8),
            (0x4000_440c, period),
            (0x4000_4408, 8),
            (0x4000_4400, 13),
        ] {
            b.write32(&(), address, value).unwrap();
        }
        b.set_tick(Tick(700));
        b.write32(&(), 0x4000_4428, word).unwrap();
    }
    let mut last = None;
    for t in 700..1400 {
        let mut high = true;
        for b in &mut boards {
            b.soc_mut().bus_mut().set_tick(Tick(t));
            let out = b.gpio_output_state();
            high &= out.output_enable & 4 == 0;
        }
        if last != Some(high) {
            for b in &mut boards {
                b.drive_gpio(2, Some(high)).unwrap();
            }
            last = Some(high);
        }
    }
    for b in &mut boards {
        let bus = b.soc_mut().bus_mut();
        assert_eq!(bus.read32(&(), 0x4000_441c).unwrap() & 0x2f, 32);
        assert_eq!(bus.read32(&(), 0x4000_4424).unwrap(), 0x36);
    }
}

// RM0444 §33.5.14. LBCL only controls the master's last clock.
#[test]
fn slave_tx_pad() {
    use mimop_stm32g071::gpio::PortId;
    const U: u32 = 0x40004400;
    for mode in 0..8 {
        let mut board = NucleoG071rb::new();
        let drive = |b: &mut NucleoG071rb, pin, high| {
            b.soc_mut()
                .bus_mut()
                .set_external(PortId::A, pin, Some(high))
        };
        let idle = mode & 4 != 0;
        for (a, v) in [
            (0x40021034, 1),
            (0x4002103c, 1 << 17),
            (0x50000000, 0xaa),
            (0x50000020, 0x1111),
            (U + 4, 1 | mode << 8),
        ] {
            board.soc_mut().bus_mut().write32(&(), a, v).unwrap();
        }
        drive(&mut board, 0, true);
        drive(&mut board, 1, idle);
        for (a, v) in [(U, 9), (U + 40, 0x65)] {
            board.soc_mut().bus_mut().write32(&(), a, v).unwrap();
        }
        assert_eq!(board.gpio_output_state().output_enable & (1 << 2), 0);
        drive(&mut board, 0, false);
        for bit in 0..8 {
            if mode & 2 != 0 {
                drive(&mut board, 1, !idle);
            }
            let out = board.gpio_output_state();
            assert_ne!(out.output_enable & (1 << 2), 0);
            assert_eq!((out.output >> 2) & 1, (0x65 >> bit) & 1);
            if mode & 2 == 0 {
                drive(&mut board, 1, !idle);
            }
            drive(&mut board, 1, idle);
        }
        drive(&mut board, 0, true);
        assert_eq!(board.gpio_output_state().output_enable & (1 << 2), 0);
    }
}
