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
