use essiun_blue_pill::BluePillSystem;
use essiun_core::{
    board::{BoardSystem, LedStates},
    board_io::{BoardInput, BoardSignals},
    time::Tick,
};
use essiun_stm32f103::{gpio::PortId, usart::UsartId};
use essiun_testkit::{
    firmware::build_m3_asm,
    firmware_pins::{KnownBuild, check},
};

#[test]
fn package_and_led() {
    let mut b = BluePillSystem::new();
    assert!(!b.led_on());
    assert!(b.input_capabilities().buttons.is_empty());
    assert!(b.set_button("user", true).is_err());
    assert_eq!(b.pin_by_name("TX"), Some(9));
    assert_eq!(b.pin_by_name("RX"), Some(10));
    assert_eq!(b.pin_by_name("LED"), Some(45));
    for pin in 0..64 {
        let bonded = matches!(pin, 0..=31 | 45..=49);
        assert_eq!(b.drive_gpio(pin, None).is_ok(), bonded);
        assert_eq!(b.pin_by_name(&format!("gpio{pin}")), bonded.then_some(pin));
        assert_eq!(
            b.pin_by_name(&format!("P{}{}", (b'A' + pin / 16) as char, pin % 16)),
            bonded.then_some(pin)
        );
    }
}

fn blink(name: &str, line: &[u8], hz: u64, end: u64, known: &[KnownBuild<'_>]) {
    let Some(elf) = build_m3_asm(env!("CARGO_MANIFEST_DIR"), name) else {
        return;
    };
    let irq = name == "clock72";
    let mut te = None;
    let mut enable = None;
    let mut run = |chunk: u64| {
        let mut b = BluePillSystem::new();
        b.load_elf(&elf).unwrap();
        assert_eq!(b.soc().scs().read(0xe000_ed14).unwrap(), 0);
        b.soc_mut().bus_mut().set_pad_edge_recording(true);
        while b.current_tick().0 < end {
            if chunk == 0 {
                assert!(b.step_one(), "{:?}", b.halt_reason());
                if enable.is_none() {
                    let now = b.current_tick().0 - 1;
                    if te.is_none() && b.soc().bus().usart(UsartId::One).tx_enabled() {
                        te = Some(now);
                    }
                    if b.soc().scs().read(0xe000_e010).unwrap() & 1 != 0 {
                        enable = Some(now);
                    }
                }
            } else {
                b.run_until(Tick((b.current_tick().0 + chunk).min(end)));
                assert!(!b.is_halted(), "{:?}", b.halt_reason());
            }
        }
        assert_eq!(b.sys_clk_hz(), hz);
        let snapshot = b.snapshot();
        let frames = b.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 9);
        let edges = b.soc_mut().bus_mut().take_pad_edges();
        (snapshot, frames, edges)
    };
    let reference = run(0);
    for chunk in [1, 7, 139, 4096, end] {
        assert_eq!(run(chunk), reference, "chunk {chunk}");
    }
    let (s, frames, edges) = reference;
    assert_eq!(s.tick, Tick(end));
    assert_eq!(s.rcc.pclk2_hz as u64, hz);
    assert_eq!(s.rcc.pclk1_hz as u64, if irq { hz / 2 } else { hz });
    assert_eq!(s.flash_acr & 0x17, if irq { 0x12 } else { 0x10 });
    assert_eq!(s.scs.ccr & 512, if irq { 512 } else { 0 });
    assert_eq!(s.scs.systick_csr & 7, if irq { 3 } else { 5 });
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        line
    );
    let brr = u64::from(s.usart[0].brr);
    assert_eq!(brr, (hz + 57600) / 115200);
    let frame_ticks = 10 * brr * hz / u64::from(s.rcc.pclk2_hz);
    for (i, f) in frames.iter().enumerate() {
        // TE sends an idle frame before the first data byte.
        assert_eq!(f.end.0, te.unwrap() + (i as u64 + 2) * frame_ticks);
    }
    let period = (u64::from(s.scs.systick_rvr) + 1) * if irq { 8 } else { 1 };
    let led: Vec<_> = edges
        .iter()
        .filter(|e| e.port == PortId::C && e.pin == 13)
        .collect();
    let enable = enable.unwrap();
    assert_eq!(led.len() as u64, (end - enable) / period);
    for pair in led.windows(2) {
        // COUNTFLAG polling samples every three ticks. WFI wakes on the wrap itself.
        let elapsed = pair[1].tick.0 - pair[0].tick.0;
        assert!(elapsed.abs_diff(period) <= if irq { 0 } else { 2 });
    }
    let mut b = BluePillSystem::new();
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(enable + 1));
    assert!(b.led_on());
    for (i, e) in led.iter().enumerate() {
        assert_eq!(e.level, i % 2 == 0);
        let wrap = enable + (i as u64 + 1) * period;
        assert!(e.tick.0.abs_diff(wrap) <= 8, "{e:?} wrap {wrap}");
        b.run_until(Tick(e.tick.0 + 1));
        assert_eq!(b.gpio_pad_levels().unwrap() & (1 << 45) != 0, e.level);
        assert!(matches!(b.led_states(), LedStates::Single { on } if on != e.level));
    }
    check(
        name,
        &elf,
        known,
        &[
            ("tx_first", frames[0].end.0),
            ("tx_last", frames.last().unwrap().end.0),
            ("edge_0", led[0].tick.0),
            ("edge_1", led[1].tick.0),
            ("edge_2", led[2].tick.0),
        ],
    );
}

#[test]
fn hello() {
    blink(
        "hello",
        b"hello, blue pill\r\n",
        8_000_000,
        40_000,
        &[KnownBuild {
            fingerprint: "6457f223943588f2",
            toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
            values: &[
                ("tx_first", 1393),
                ("tx_last", 13123),
                ("edge_0", 17232),
                ("edge_1", 21327),
                ("edge_2", 25425),
            ],
        }],
    );
}
#[test]
fn clock72() {
    blink(
        "clock72",
        b"72 MHz\r\n",
        72_000_000,
        82_000,
        &[KnownBuild {
            fingerprint: "a5e6da75759761a3",
            toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
            values: &[
                ("tx_first", 12540),
                ("tx_last", 56290),
                ("edge_0", 60395),
                ("edge_1", 64491),
                ("edge_2", 68587),
            ],
        }],
    );
}

#[test]
fn qadd_raises_undefined_instruction_usage_fault() {
    let Some(elf) = build_m3_asm(env!("CARGO_MANIFEST_DIR"), "dsp") else {
        return;
    };
    let mut b = BluePillSystem::new();
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(50));
    assert_eq!(b.soc().peek(0x20000000, 4), Some(1 << 16));
    assert_eq!(b.snapshot().cpu.xpsr & 511, 6);
}

#[test]
fn adc_monitor_tracks_pa0() {
    let Some(elf) = build_m3_asm(env!("CARGO_MANIFEST_DIR"), "adc_monitor") else {
        return;
    };
    let mut b = BluePillSystem::new();
    b.load_elf(&elf).unwrap();
    for (start, voltage, line, lit) in [
        (0, 3.0, b"A0=0xe8b\r\n", true),
        (2_000_000, 0.5, b"A0=0x26c\r\n", false),
        (4_000_000, 1.65, b"A0=0x800\r\n", true),
    ] {
        b.set_adc_voltage(0, voltage).unwrap();
        b.run_until(Tick(start + 20_000));
        assert!(!b.is_halted(), "{:?}", b.halt_reason());
        assert_eq!(b.drain_uart_tx(0), line);
        assert!(matches!(b.led_states(), LedStates::Single { on } if on == lit));
        b.run_until(Tick(start + 1_990_000));
        assert!(b.drain_uart_tx(0).is_empty());
    }
}

#[test]
fn pwm_and_dma_replay() {
    use essiun_core::state::SaveState;
    for name in ["tim_pwm", "dma_uart", "adc_demo"] {
        let Some(elf) = build_m3_asm(env!("CARGO_MANIFEST_DIR"), name) else {
            return;
        };
        let run = |chunk: u64, restore: bool| {
            let mut b = BluePillSystem::new();
            if name == "adc_demo" {
                assert_eq!(b.input_capabilities().adc_channels, 0x3ff);
                b.set_adc_voltage(0, 1.65).unwrap();
                b.set_adc_voltage(1, 2.2).unwrap();
                assert!(b.set_adc_voltage(10, 0.0).is_err());
            }
            b.load_elf(&elf).unwrap();
            b.soc_mut().bus_mut().set_pad_edge_recording(true);
            let mut edges = Vec::new();
            for end in [377, 1100].into_iter().filter(|&t| restore || t == 1100) {
                while b.current_tick().0 < end {
                    if chunk == 0 {
                        assert!(b.step_one(), "{:?}", b.halt_reason());
                    } else {
                        b.run_until(Tick(end.min(b.current_tick().0 + chunk)));
                        assert!(!b.is_halted(), "{:?}", b.halt_reason());
                    }
                }
                edges.extend(b.soc_mut().bus_mut().take_pad_edges());
                if restore && end == 377 {
                    let bytes = b.save_state().unwrap();
                    let deadline = b.soc().bus().next_event();
                    b = BluePillSystem::new();
                    b.restore_state(&bytes).unwrap();
                    assert_eq!(b.soc().bus().next_event(), deadline);
                    assert_eq!(b.save_state().unwrap(), bytes);
                    b.soc_mut().bus_mut().set_pad_edge_recording(true);
                }
            }
            if name == "adc_demo" {
                assert_eq!(b.soc().peek(0x20000000, 4), Some(0x0aaa0800));
            }
            (
                b.snapshot(),
                edges,
                b.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 9),
            )
        };
        let reference = run(0, false);
        assert_eq!(run(0, true), reference);
        for chunk in [1, 7, 131, 1100] {
            assert_eq!(run(chunk, false), reference);
            assert_eq!(run(chunk, true), reference);
        }
        let (_, edges, frames) = reference;
        let ticks = |port, pin| {
            edges
                .iter()
                .filter(|e| e.port == port && e.pin == pin)
                .map(|e| e.tick.0)
                .collect::<Vec<_>>()
        };
        let led = ticks(PortId::C, 13);
        if name == "adc_demo" {
            assert_eq!(led.len(), 1);
            check(
                name,
                &elf,
                &[KnownBuild {
                    fingerprint: "65621e686095ebea",
                    toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
                    values: &[("led", 440)],
                }],
                &[("led", led[0])],
            );
        } else if name == "tim_pwm" {
            let a = ticks(PortId::A, 0);
            let b = ticks(PortId::A, 1);
            assert_eq!(led.len(), 10);
            assert_eq!((a.len(), b.len()), (22, 21));
            for pin in [0, 1] {
                for (i, edge) in edges
                    .iter()
                    .filter(|e| e.port == PortId::A && e.pin == pin)
                    .enumerate()
                {
                    assert_eq!(edge.level, i % 2 == 0);
                }
            }
            for i in 0..10 {
                assert_eq!(a[2 * i + 1], a[1] + 100 * i as u64);
                assert_eq!(b[2 * i + 1], a[2 * i + 1] + 50);
                assert_eq!(a[2 * i + 2], a[2 * i + 1] + 75);
                assert_eq!(b[2 * i + 2], a[2 * i + 2]);
                assert_eq!(led[i], led[0] + 100 * i as u64);
            }
            check(
                name,
                &elf,
                &[KnownBuild {
                    fingerprint: "fbe8794265db8bb5",
                    toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
                    values: &[("pa0", 62), ("pa1", 112), ("wrap", 137), ("led", 143)],
                }],
                &[
                    ("pa0", a[1]),
                    ("pa1", b[1]),
                    ("wrap", a[2]),
                    ("led", led[0]),
                ],
            );
        } else {
            assert_eq!(
                frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
                b"DMA!\n"
            );
            assert_eq!(led.len(), 1);
            for pair in frames.windows(2) {
                assert_eq!(pair[1].end.0 - pair[0].end.0, 160);
            }
            check(
                name,
                &elf,
                &[KnownBuild {
                    fingerprint: "32e59f2d37e138be",
                    toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
                    values: &[("first", 333), ("last", 973), ("led", 659)],
                }],
                &[
                    ("first", frames[0].end.0),
                    ("last", frames[4].end.0),
                    ("led", led[0]),
                ],
            );
        }
    }
}
