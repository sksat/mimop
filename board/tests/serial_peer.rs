// RM0008 §27, RM0383 §19, RM0390 USART, RM0444 §33, RM0351 §40 and
// RM0433 §48. The peer drives only transitions. Bit times are 64 HCLK cycles.
#[test]
fn pad_peer_modes() {
    for mode in [
        "async",
        "lin",
        "ir",
        "low-power",
        "shared",
        "card",
        "auto",
        "de",
    ] {
        if !V2 && matches!(mode, "auto" | "de") {
            continue;
        }
        let mut board = Dut::new();
        let bus = board.soc_mut().bus_mut();
        let (cr1, cr2, cr3, brr, gt, sr, dr) = if V2 {
            (0, 4, 8, 12, 16, 28, 36)
        } else {
            (12, 16, 20, 8, 24, 0, 4)
        };
        let a = if V2 { 1 } else { 8192 };
        let (b, c) = match mode {
            "lin" => (0x4040, 0),
            "ir" => (0, 2),
            "low-power" => (0, 6),
            "shared" => (0, 8),
            "card" => (0x3000, 0x30 | if V2 { 1 << 17 } else { 0 }),
            "auto" => (7 << 20, 0),
            "de" => (0, 1 << 14),
            _ => (0, 0),
        };
        for &(addr, value) in SETUP {
            bus.write32(&(), addr, value).unwrap();
        }
        for (r, v) in [
            (brr, 64),
            (gt, 2),
            (cr2, b),
            (cr3, c),
            (
                cr1,
                a | if mode == "card" {
                    0x1404
                } else if mode == "de" {
                    8
                } else {
                    4
                },
            ),
        ] {
            bus.write32(&(), U + r, v).unwrap();
        }
        if mode == "de" {
            bus.write32(&(), U + 40, 0x55).unwrap();
            for (t, active) in [(639, false), (640, true), (1280, false)] {
                advance(&mut board, t);
                assert_eq!(board.gpio_pad_levels().unwrap() & (1 << DE) != 0, active);
            }
            continue;
        }
        let pin = TX + usize::from(!matches!(mode, "shared" | "card"));
        let mut edge = |t, high| {
            advance(&mut board, t);
            board
                .soc_mut()
                .bus_mut()
                .gpio_mut(PORT)
                .set_external(pin, Some(high));
        };
        edge(0, true);
        if mode == "lin" {
            edge(64, false);
            edge(64 * 14, true);
        } else if mode == "card" {
            edge(64, false);
            edge(640, true);
            advance(&mut board, 768);
            let out = board.gpio_output_state();
            assert_ne!(out.output_enable & TX_MASK, 0);
            assert_eq!(out.output & TX_MASK, 0);
            advance(&mut board, 832);
            assert_eq!(board.gpio_output_state().output_enable & TX_MASK, 0);
            continue;
        } else {
            for i in (1..=9).step_by(2) {
                edge(i * 64, false);
                edge(
                    i * 64
                        + match mode {
                            "ir" => 12,
                            "low-power" => 6,
                            _ => 64,
                        },
                    true,
                );
            }
        }
        advance(&mut board, 1024);
        let bus = board.soc_mut().bus_mut();
        let flags = bus.read32(&(), U + sr).unwrap();
        if mode == "lin" {
            assert_ne!(flags & 256, 0);
        } else {
            assert_eq!(flags & 0x2f, 32, "{mode} {flags:x}");
            assert_eq!(bus.read32(&(), U + dr).unwrap(), 0x55, "{mode}");
        }
    }
}

// RM0008 §27, RM0383 §19, RM0390 USART, RM0444 §33, RM0351 §40 and
// RM0433 §48 single-wire mode. Resume during local TX and the RX votes.
#[test]
fn shared_wire_replay() {
    use mimop::{board::Board as _, state::SaveState};
    let mut a = Dut::new();
    let mut b = Dut::new();
    let image = [0, 0x40, 0, 0x20, 9, 0, 0, 8, 0, 0xbf, 0xfe, 0xe7];
    a.soc_mut().bus_mut().load_flash(0, &image);
    a.soc_mut().reset().unwrap();
    let bus = a.soc_mut().bus_mut();
    for &(addr, value) in SETUP {
        bus.write32(&(), addr, value).unwrap();
    }
    let regs = if V2 {
        [(12, 64), (8, 8), (0, 13), (40, 0x5a)]
    } else {
        [(8, 64), (20, 8), (12, 0x200c), (4, 0x5a)]
    };
    for (off, v) in regs {
        bus.write32(&(), U + off, v).unwrap();
    }
    a.run_until(Tick(881));
    b.restore_state(&a.save_state().unwrap()).unwrap();
    let mut seed = 0xa56du32;
    while a.current_tick().0 < 1400 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 47 {
            assert!(a.step_one());
        }
        b.run_until(a.current_tick());
        assert_eq!(a.current_tick(), b.current_tick());
        assert_eq!(a.gpio_output_state(), b.gpio_output_state());
    }
    assert!(a.save_state().unwrap() == b.save_state().unwrap());
    let bus = a.soc_mut().bus_mut();
    assert_eq!(
        bus.read32(&(), U + if V2 { 28 } else { 0 }).unwrap() & 0x2f,
        32
    );
    assert_eq!(bus.read32(&(), U + if V2 { 36 } else { 4 }).unwrap(), 0x5a);
}

// RM0008 §27, RM0383 §19, RM0390 USART, RM0444 §33, RM0351 §40 and
// RM0433 §48. A peer may release while the local open-drain TX is low.
// Only the peer's second pulse should change the received byte.
#[test]
fn dominant_peer_on_shared_tx() {
    let mut board = Dut::new();
    let bus = board.soc_mut().bus_mut();
    for &(addr, value) in SETUP {
        bus.write32(&(), addr, value).unwrap();
    }
    let port = SETUP[2].0 & !0x3ff;
    if port == 0x40010800 {
        bus.write32(&(), port, 0x44444f44).unwrap();
    } else {
        bus.write32(&(), port + 4, 1 << TX).unwrap();
    }
    bus.gpio_mut(PORT).set_external(TX, Some(true));
    let regs = if V2 {
        [(12, 64), (8, 8), (0, 13), (40, 0xfe)]
    } else {
        [(8, 64), (20, 8), (12, 0x200c), (4, 0xfe)]
    };
    for (off, v) in regs {
        bus.write32(&(), U + off, v).unwrap();
    }
    for (at, high) in [(710, false), (736, true), (836, false), (884, true)] {
        advance(&mut board, at);
        board
            .soc_mut()
            .bus_mut()
            .gpio_mut(PORT)
            .set_external(TX, Some(high));
        assert_eq!(board.gpio_pad_levels().unwrap() & TX_MASK != 0, at == 884);
    }
    advance(&mut board, 1300);
    let bus = board.soc_mut().bus_mut();
    assert_eq!(
        bus.read32(&(), U + if V2 { 28 } else { 0 }).unwrap() & 0x2f,
        32
    );
    assert_eq!(bus.read32(&(), U + if V2 { 36 } else { 4 }).unwrap(), 0xfa);
}
