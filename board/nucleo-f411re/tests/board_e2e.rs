use essiun_core::board::{BoardSystem, FaultPolicy};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::time::Tick;
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::gpio::PortId;
use proptest::prelude::*;

#[test]
fn tim2_capture_interrupt_prints_exact_edge_intervals() {
    let Some(elf) = firmware("capture_demo") else {
        return;
    };
    let run = |step: bool| {
        let mut board = NucleoF411reSystem::new();
        board.load_elf(&elf).unwrap();
        for (tick, high) in [(5_000, true), (20_000, false), (40_000, true)] {
            while board.current_tick().0 < tick {
                if step {
                    assert!(board.step_one(), "{:?}", board.halt_reason());
                } else {
                    board.run_until(Tick(tick));
                }
            }
            board.drive_gpio(0, Some(high)).unwrap();
        }
        while board.current_tick().0 < 58_000 {
            if step {
                assert!(board.step_one(), "{:?}", board.halt_reason());
            } else {
                board.run_until(Tick(58_000));
            }
        }
        let snapshot = board.snapshot();
        let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
        (snapshot, frames)
    };
    let fast = run(false);
    assert_eq!(fast, run(true));
    let output: Vec<u8> = fast.1.iter().map(|f| f.data as u8).collect();
    assert_eq!(output, b"3A98\n4E20\n");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn capture_firmware_matches_random_host_edges_and_run_splits(
        gaps in proptest::collection::vec(12_000u16..20_000, 2..5),
        chunk in 3_000u64..8_000,
    ) {
        let Some(elf) = firmware("capture_demo") else { return Ok(()); };
        let replay = |step: bool| {
            let mut board = NucleoF411reSystem::new();
            board.load_elf(&elf).unwrap();
            let mut tick = 5_000u64;
            for (index, gap) in std::iter::once(0).chain(gaps.iter().copied()).enumerate() {
                tick += u64::from(gap);
                while board.current_tick().0 < tick {
                    if step { assert!(board.step_one(), "{:?}", board.halt_reason()); }
                    else { board.run_until(Tick((board.current_tick().0 + chunk).min(tick))); }
                }
                board.drive_gpio(0, Some(index % 2 == 0)).unwrap();
            }
            let end = tick + 9_000;
            while board.current_tick().0 < end {
                if step { assert!(board.step_one(), "{:?}", board.halt_reason()); }
                else { board.run_until(Tick((board.current_tick().0 + chunk).min(end))); }
            }
            let snapshot = board.snapshot();
            let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
            (snapshot, frames)
        };
        let batched = replay(false);
        let stepped = replay(true);
        prop_assert_eq!(&batched, &stepped);
        let printed: Vec<u8> = batched.1.iter().map(|frame| frame.data as u8).collect();
        let expected = gaps.iter().map(|gap| format!("{gap:04X}\n")).collect::<String>();
        prop_assert_eq!(printed, expected.into_bytes());
    }
}

const HELLO: &[u8] = b"Hello, Nucleo!\r\n";

#[test]
fn tim2_pwm_led_irq_ramps_duty_with_identical_execution_modes() {
    let Some(elf) = firmware("pwm_led") else {
        return;
    };
    let run = |step: bool| {
        let mut board = NucleoF411reSystem::new();
        board.load_elf(&elf).unwrap();
        board.soc_mut().bus_mut().set_pad_edge_recording(true);
        while board.current_tick().0 < 2_000 {
            if step {
                assert!(board.step_one(), "{:?}", board.halt_reason());
            } else {
                board.run_until(Tick(2_000));
            }
            assert!(!board.is_halted(), "{:?}", board.halt_reason());
        }
        let snapshot = board.snapshot();
        let edges: Vec<_> = board
            .soc_mut()
            .bus_mut()
            .take_pad_edges()
            .into_iter()
            .filter(|e| e.port == PortId::A && e.pin == 5)
            .collect();
        (snapshot, edges)
    };
    let fast = run(false);
    assert_eq!(fast, run(true));
    let high_widths: Vec<_> = fast
        .1
        .windows(2)
        .filter(|w| w[0].level && !w[1].level)
        .map(|w| w[1].tick.0 - w[0].tick.0)
        .collect();
    assert_eq!(high_widths[0], 10);
    for (index, &width) in high_widths.iter().enumerate().skip(1) {
        assert_eq!(width, 8 * ((index - 1) % 6 + 1) as u64, "pulse {index}");
    }
    let rising: Vec<_> = fast
        .1
        .iter()
        .filter(|edge| edge.level)
        .map(|edge| edge.tick.0)
        .collect();
    assert!(
        rising
            .windows(2)
            .skip(1)
            .all(|pair| pair[1] - pair[0] == (15 + 1) * (3 + 1))
    );
}

#[test]
fn freertos_style_lazy_fp_pendsv_switches_psp_contexts() {
    let Some(elf) = firmware("fp_context_switch") else {
        return;
    };
    let run = |chunk: Option<u64>| {
        let mut board = NucleoF411reSystem::new();
        board.load_elf(&elf).unwrap();
        let soc = board.soc_mut();
        for (address, value) in [
            (0x2000_1000, 0),
            (0x2000_1018, 0x0800_00c0),
            (0x2000_101c, 0x0100_0000),
            (0x2000_2000, 0x33),
            (0x2000_2040, 0),
            (0x2000_2058, 0x0800_0100),
            (0x2000_205c, 0x0100_0000),
            (0x2000_2060, 0x22),
        ] {
            soc.cpu_write32(address, value).unwrap();
        }
        while !board.is_halted() && board.current_tick().0 < 150 {
            if let Some(size) = chunk {
                board.run_until(Tick((board.current_tick().0 + size).min(150)));
            } else {
                board.step_one();
            }
        }
        assert!(board.is_halted(), "{:?}", board.snapshot());
        assert!(
            board.halt_reason().unwrap().contains("Breakpoint"),
            "{:?}",
            board.halt_reason()
        );
        let words = [
            0x2000_3000,
            0x2000_3004,
            0x2000_3008,
            0x2000_300c,
            0x2000_0fd8,
        ]
        .map(|address| board.soc().peek(address, 4));
        (board.snapshot(), words)
    };
    let reference = run(None);
    assert_eq!(
        reference.1,
        [Some(0x22), Some(0x33), Some(0x11), Some(0x11), Some(0x11)]
    );
    for chunk in [1, 7, 150] {
        assert_eq!(run(Some(chunk)), reference, "chunk={chunk}");
    }
}
fn firmware(name: &str) -> Option<Vec<u8>> {
    essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), name)
}
const SYST_ENABLE: u32 = 1;
const USART_TE: u32 = 1 << 3;
const K_SLOW: u64 = 4;
const K_FAST: u64 = 1;
// CSR polling takes three instructions per attempt; the edge and loop book-keeping
// take fewer than 20 more ticks after the wrap.
const EDGE_TOLERANCE: u64 = 24;
const PRESS: u64 = 60_000;
const RELEASE: u64 = 110_000;
const END: u64 = 180_000;

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    frames: Vec<essiun_stm32f411::usart::TxFrame>,
    edges: Vec<essiun_stm32f411::bus::PadEdge>,
    snapshot: essiun_stm32f411::snapshot::Stm32f411Snapshot,
    te_tick: u64,
    systick_tick: u64,
}

fn run(elf: &[u8], chunk: Option<u64>) -> Trace {
    let mut probe = NucleoF411reSystem::new();
    probe.load_elf(elf).unwrap();
    let mut te_tick = None;
    let mut systick_tick = None;
    // Locate the actual stores without reading side-effectful registers.
    while systick_tick.is_none() {
        assert!(probe.step_one(), "{:?}", probe.halt_reason());
        let state = probe.snapshot();
        if te_tick.is_none() && state.usart[1].cr1 & USART_TE != 0 {
            te_tick = Some(probe.current_tick().0 - 1);
        }
        if state.scs.systick_csr & SYST_ENABLE != 0 {
            systick_tick = Some(probe.current_tick().0 - 1);
        }
    }
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    for (limit, button_after) in [(PRESS, true), (RELEASE, false), (END, false)] {
        while board.current_tick().0 < limit {
            if chunk == Some(0) {
                assert!(board.step_one(), "{:?}", board.halt_reason());
            } else {
                let next = chunk.map_or(limit, |n| (board.current_tick().0 + n).min(limit));
                board.run_until(Tick(next));
            }
        }
        if limit != END {
            board.set_button("B1", button_after).unwrap();
        }
    }
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    let edges = board
        .soc_mut()
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|e| e.port == PortId::A && e.pin == 5)
        .collect();
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    Trace {
        frames,
        edges,
        snapshot: board.snapshot(),
        te_tick: te_tick.unwrap(),
        systick_tick: systick_tick.unwrap(),
    }
}

#[test]
fn hello_uart_systick_button_and_full_run_equivalence() {
    use essiun_testkit::firmware_pins::{KnownBuild, check};
    let Some(elf) = firmware("hello") else { return };
    let reference = run(&elf, Some(0));
    for chunk in [1, 7, 139, 1_000, 4_096] {
        assert_eq!(run(&elf, Some(chunk)), reference, "chunk={chunk}");
    }
    assert_eq!(run(&elf, None), reference);
    assert_eq!(reference.snapshot.tick, Tick(END));
    assert!(reference.snapshot.cpu.r[8] >= 10);
    assert_eq!(
        reference
            .frames
            .iter()
            .map(|f| f.data as u8)
            .collect::<Vec<_>>(),
        HELLO
    );
    let brr = u64::from(reference.snapshot.usart[1].brr);
    let apb1_div = u64::from(reference.snapshot.rcc.hclk_hz / reference.snapshot.rcc.pclk1_hz);
    let bit_ticks = brr * apb1_div;
    let frame_ticks = 10 * bit_ticks;
    // CR1.UE|TE starts one idle frame before the first queued byte.
    let first_start = reference.te_tick + frame_ticks;
    for (i, frame) in reference.frames.iter().enumerate() {
        assert_eq!(frame.end.0, first_start + (i as u64 + 1) * frame_ticks);
    }
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(END));
    let config = board.uart_tx_line_config(0).unwrap();
    assert_eq!(config.bit_ticks_num / config.bit_ticks_den, bit_ticks);
    assert_eq!(config.data_bits, 8);
    // RM0383 §19.6.4: M-selected word length includes parity.
    for (m, data_bits) in [(0, 7), (1 << 12, 8)] {
        board
            .soc_mut()
            .cpu_write32(0x4000_440c, 0x200c | (1 << 10) | m)
            .unwrap();
        let config = board.uart_tx_line_config(0).unwrap();
        assert_eq!(config.data_bits, data_bits);
        assert_eq!(config.parity, essiun_core::board_io::UartParity::Even);
    }
    let period = u64::from(reference.snapshot.scs.systick_rvr) + 1;
    assert!(reference.edges.len() >= 10);
    assert!(reference.edges[0].tick.0 > reference.systick_tick);
    let mut slow_before = 0;
    let mut fast = 0;
    let mut slow_after = 0;
    for pair in reference.edges.windows(2) {
        let prior = pair[0].tick.0;
        let expected = if prior < PRESS {
            K_SLOW
        } else if prior < RELEASE {
            K_FAST
        } else {
            K_SLOW
        } * period;
        // A button change inside a half-period takes effect at its next start.
        if (prior..pair[1].tick.0).contains(&PRESS) || (prior..pair[1].tick.0).contains(&RELEASE) {
            continue;
        }
        if prior < PRESS {
            slow_before += 1;
        } else if prior < RELEASE {
            fast += 1;
        } else {
            slow_after += 1;
        }
        assert!(
            pair[1].tick.0.abs_diff(prior + expected) <= EDGE_TOLERANCE,
            "edge delta {} after {prior}, expected {expected}",
            pair[1].tick.0 - prior
        );
    }
    assert!(slow_before > 0 && fast > 0 && slow_after > 0);
    let mut observed = Vec::new();
    for (i, edge) in reference.edges.iter().take(20).enumerate() {
        observed.push((format!("edge_{i}"), edge.tick.0));
    }
    for (i, frame) in reference.frames.iter().enumerate() {
        observed.push((format!("tx_{i}"), frame.end.0));
    }
    let values: Vec<_> = observed
        .iter()
        .map(|(name, tick)| (name.as_str(), *tick))
        .collect();
    const KNOWN: &[KnownBuild<'_>] = &[KnownBuild {
        fingerprint: "763be064fa8895e1",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("edge_0", 40051),
            ("edge_1", 56433),
            ("edge_2", 72818),
            ("edge_3", 76915),
            ("edge_4", 81009),
            ("edge_5", 85106),
            ("edge_6", 89203),
            ("edge_7", 93297),
            ("edge_8", 97394),
            ("edge_9", 101491),
            ("edge_10", 105585),
            ("edge_11", 109682),
            ("edge_12", 113779),
            ("edge_13", 130161),
            ("edge_14", 146546),
            ("edge_15", 162931),
            ("edge_16", 179313),
            ("tx_0", 2802),
            ("tx_1", 4192),
            ("tx_2", 5582),
            ("tx_3", 6972),
            ("tx_4", 8362),
            ("tx_5", 9752),
            ("tx_6", 11142),
            ("tx_7", 12532),
            ("tx_8", 13922),
            ("tx_9", 15312),
            ("tx_10", 16702),
            ("tx_11", 18092),
            ("tx_12", 19482),
            ("tx_13", 20872),
            ("tx_14", 22262),
            ("tx_15", 23652),
        ],
    }];
    check("nucleo hello", &elf, KNOWN, &values);
}
#[test]
fn wrong_af_suppresses_vcp_bytes() {
    let Some(elf) = firmware("wrong_af") else {
        return;
    };
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(60_000));
    assert_eq!(board.drain_uart_tx(0), b"");
    assert!(!board.is_halted());
}
#[test]
fn board_pins_button_and_fault_policy() {
    let mut board = NucleoF411reSystem::new();
    for (name, pin) in [
        ("PA5", 5),
        ("LD2", 5),
        ("LED", 5),
        ("PB0", 16),
        ("PC13", 45),
        ("B1", 45),
        ("PD15", 63),
        ("TX", 2),
        ("PA3", 3),
    ] {
        assert_eq!(board.pin_by_name(name), Some(pin));
        assert_eq!(board.pin_by_name(&board.pin_label(pin)), Some(pin));
    }
    assert_eq!(board.pin_by_name("PE0"), None);
    assert_eq!(board.gpio_output_state().pin_count, 64);
    assert_ne!(board.gpio_pad_levels().unwrap() & (1u64 << 45), 0);
    board.set_button("user", true).unwrap();
    assert_eq!(board.gpio_pad_levels().unwrap() & (1u64 << 45), 0);
    board.set_button("B1", false).unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & (1u64 << 45), 0);
    board.drive_gpio(0, Some(true)).unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & 1, 0);
    assert_eq!(board.fault_policy(), Some(FaultPolicy::Deliver));
    board
        .set_fault_policy(FaultPolicy::HaltBeforeDelivery)
        .unwrap();
    assert_eq!(board.fault_policy(), Some(FaultPolicy::HaltBeforeDelivery));
}

#[test]
fn firmware_sysresetreq_keeps_external_button_and_host_pin_levels() {
    let mut board = NucleoF411reSystem::new();
    board.drive_gpio(0, Some(true)).unwrap();
    let mut image = [0xff; 10];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0x6008u16.to_le_bytes());
    board.soc_mut().bus_mut().load_flash(0, &image);
    board.soc_mut().reset().unwrap();
    board.soc_mut().cpu_mut().r[1] = 0xe000_ed0c;
    board.soc_mut().cpu_mut().r[0] = 0x05fa_0004;
    assert!(board.step_one());
    assert_eq!(board.current_tick(), Tick(1));
    let levels = board.gpio_pad_levels().unwrap();
    assert_ne!(levels & (1u64 << 45), 0);
    assert_ne!(levels & 1, 0);
}

#[test]
fn routed_rx_immediate_and_paced_and_host_drive_survives_load() {
    use essiun_core::board::{BoardControl, UartRxAccept};
    let Some(elf) = firmware("hello") else {
        return;
    };
    let mut board = NucleoF411reSystem::new();
    board.drive_gpio(0, Some(true)).unwrap();
    board.load_elf(&elf).unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & 1, 0);
    board.run_until(Tick(1000));
    board.push_uart_rx(0, b'A');
    assert_ne!(
        board.soc_mut().cpu_read32(0x4000_4400).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        board.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'A')
    );
    let due = match board.push_uart_rx_paced(0, b'B') {
        UartRxAccept::Accepted {
            due_tick: Some(due),
        } => due,
        other => panic!("paced RX rejected: {other:?}"),
    };
    assert_eq!(due - board.current_tick().0, 1390);
    board.run_until(Tick(due));
    assert_ne!(
        board.soc_mut().cpu_read32(0x4000_4400).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        board.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'B')
    );
}

#[test]
fn paced_host_rx_between_run_chunks_matches_step_one() {
    use essiun_core::board::{BoardControl, UartRxAccept};
    let Some(elf) = firmware("hello") else {
        return;
    };
    let mut stepped = NucleoF411reSystem::new();
    let mut batched = NucleoF411reSystem::new();
    stepped.load_elf(&elf).unwrap();
    batched.load_elf(&elf).unwrap();
    for &limit in &[1000, 2390, 2400, 3800] {
        if limit == 2390 {
            for board in [&mut stepped, &mut batched] {
                assert_eq!(
                    board.push_uart_rx_paced(0, b'R'),
                    UartRxAccept::Accepted {
                        due_tick: Some(2390)
                    }
                );
            }
        }
        while stepped.current_tick().0 < limit {
            assert!(stepped.step_one());
        }
        batched.run_until(Tick(limit));
        assert_eq!(batched.current_tick(), stepped.current_tick());
        assert_eq!(batched.soc().cpu(), stepped.soc().cpu());
        assert_eq!(
            batched.soc().bus().next_event(),
            stepped.soc().bus().next_event()
        );
        assert_eq!(
            batched.soc_mut().cpu_read32(0x4000_4400),
            stepped.soc_mut().cpu_read32(0x4000_4400)
        );
        assert_eq!(
            batched.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2),
            stepped.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2)
        );
    }
    assert_ne!(
        batched.soc_mut().cpu_read32(0x4000_4400).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        batched.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'R')
    );
    assert_eq!(
        stepped.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'R')
    );
}

#[test]
fn paced_rx_keeps_wire_order_across_board_reset() {
    use essiun_core::board::{BoardControl, UartRxAccept};
    let Some(elf) = firmware("hello") else {
        return;
    };
    let due = |accept| match accept {
        UartRxAccept::Accepted {
            due_tick: Some(due),
        } => due,
        other => panic!("paced RX rejected: {other:?}"),
    };
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(1000));
    let first = due(board.push_uart_rx_paced(0, b'A'));
    let second = due(board.push_uart_rx_paced(0, b'B'));
    BoardInput::reset(&mut board).unwrap();
    let now = board.current_tick().0;
    board.run_until(Tick(now + 100));
    // The wire still carries the queued bytes, so a new byte follows them.
    let third = due(board.push_uart_rx_paced(0, b'C'));
    assert!(first < second && second < third, "{first} {second} {third}");
}

#[test]
fn adc_host_input_and_aliases_survive_warm_reset() {
    let mut board = NucleoF411reSystem::new();
    assert_eq!(board.input_capabilities().adc_channels, 0xffff);
    assert_eq!(
        ["A0", "A1", "A2", "A3", "A4", "A5"].map(|s| board.pin_by_name(s)),
        [Some(0), Some(1), Some(4), Some(16), Some(33), Some(32)]
    );
    board.set_adc_voltage(0, 1.65).unwrap();
    assert_eq!(board.host_adc_millivolts(0), Some(1650));
    assert!(board.set_adc_voltage(16, 1.0).is_err());
    board.set_adc_voltage(1, -1.0).unwrap();
    board.set_adc_voltage(2, 4.0).unwrap();
    assert_eq!(board.host_adc_millivolts(1), Some(0));
    assert_eq!(board.host_adc_millivolts(2), Some(3300));
    board.reset().unwrap();
    assert_eq!(board.host_adc_millivolts(0), Some(1650));
    assert_eq!(board.soc().bus().adc().host_millivolts(0), Some(1650));
}

#[test]
fn st_link_mco_drives_hse() {
    const CR: u32 = 0x4002_3800;
    const CFGR: u32 = CR + 8;
    for bypass in [0, 1 << 18] {
        let mut board = NucleoF411reSystem::new();
        let soc = board.soc_mut();
        let cr = soc.cpu_read32(CR).unwrap();
        soc.cpu_write32(CR, cr | bypass | (1 << 16)).unwrap();
        assert_ne!(soc.cpu_read32(CR).unwrap() & (1 << 17), 0);
        soc.cpu_write32(CFGR, 1).unwrap();
        assert_eq!(soc.cpu_read32(CFGR).unwrap() >> 2 & 3, 1);
        assert_eq!(board.sys_clk_hz(), 8_000_000);
    }
}

#[test]
fn mpu_loop() {
    use essiun_core::state::SaveState;
    use essiun_nucleo_f411re::NucleoF411reSystem as Board;
    let Some(elf) = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "mpu_loop")
    else {
        return;
    };
    let mut batch = Board::new();
    let mut stepped = Board::new();
    batch.load_elf(&elf).unwrap();
    stepped.load_elf(&elf).unwrap();
    batch.run_until(Tick(2000));
    for _ in 0..2000 {
        assert!(stepped.step_one());
        assert_eq!(stepped.soc().cpu().exception_number, 0);
    }
    assert_eq!(batch.current_tick(), Tick(2000));
    assert!(batch.save_state().unwrap() == stepped.save_state().unwrap());
    assert_eq!(batch.soc_mut().cpu_read32(0xe000_ed94), Ok(5));
    assert_eq!(batch.soc_mut().cpu_read32(0xe000_ed28), Ok(0));
    assert_ne!(batch.soc_mut().cpu_read32(0x2000_0000).unwrap(), 0);
}
