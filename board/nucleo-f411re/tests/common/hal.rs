#[test]
fn hal_pwm_example_drives_pa8_at_100_us_half_duty() {
    let Some(fw) = firmware() else { return };
    let run_pwm = |step: bool| {
        let mut board = Board::new();
        board.load_elf(&fw.pwm).unwrap();
        board.soc_mut().bus_mut().set_pad_edge_recording(true);
        let end = 40_000;
        while board.current_tick().0 < end {
            if step {
                assert!(board.step_one(), "{:?}", board.halt_reason());
            } else {
                board.run_until(Tick(end));
            }
            assert!(!board.is_halted(), "{:?}", board.halt_reason());
        }
        let hclk = board.sys_clk_hz();
        let snap = board.snapshot();
        let edges = board.soc_mut().bus_mut().take_pad_edges();
        let pa9 = board.soc().bus().gpio(PortId::A).drive()[9];
        (hclk, snap, edges, pa9)
    };
    let fast = run_pwm(false);
    let slow = run_pwm(true);
    assert_eq!(fast, slow);
    let period = fast.0 / 10_000;
    let pa8: Vec<_> = fast
        .2
        .iter()
        .filter(|e| e.port == PortId::A && e.pin == 8)
        .collect();
    assert!(
        pa8.len() >= 20,
        "edges={:?} tim={:?} gpio={:?}",
        pa8,
        fast.1.tim[0],
        fast.1.gpio[0]
    );
    for pair in pa8.windows(2).skip(2) {
        assert_eq!(pair[1].tick.0 - pair[0].tick.0, period / 2);
    }
    assert!(matches!(fast.3, soc::gpio::PinDrive::Undriven));
}

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    snapshot: Snapshot,
    edges: Vec<soc::bus::PadEdge>,
    frames: Vec<soc::usart::TxFrame>,
    hclk: u64,
}

fn run(elf: &[u8], end: u64, stride: Option<u64>) -> Trace {
    let mut board = Board::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    while board.current_tick().0 < end {
        match stride {
            Some(0) => assert!(board.step_one(), "{:?}", board.halt_reason()),
            Some(n) => board.run_until(Tick((board.current_tick().0 + n).min(end))),
            None => board.run_until(Tick(end)),
        }
        assert!(
            !board.is_halted(),
            "at {}: {:?}",
            board.current_tick().0,
            board.halt_reason()
        );
    }
    let hclk = board.sys_clk_hz();
    let snapshot = board.snapshot();
    let edges = board
        .soc_mut()
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|e| e.port == PortId::A && e.pin == 5)
        .collect();
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    Trace {
        snapshot,
        edges,
        frames,
        hclk,
    }
}

fn check(name: &str, elf: &[u8], end: u64, hclk: u64) -> Trace {
    let start = Instant::now();
    let trace = run(elf, end, None);
    eprintln!(
        "{name}: {end} ticks in {:.2}s",
        start.elapsed().as_secs_f64()
    );
    assert_eq!(trace.hclk, hclk);
    assert_eq!(
        run(elf, end, Some(end / 3)),
        trace,
        "{name} full partitions"
    );
    for stride in [Some(0), Some(7), Some(1009), Some(65536)] {
        let prefix = match name {
            "blinky" => 400_000,
            "serial" => 250_000,
            _ => 30_000,
        };
        assert_eq!(
            run(elf, prefix, stride),
            run(elf, prefix, None),
            "{name} stride={stride:?}"
        );
    }
    trace
}

fn pin(name: &str, elf: &[u8], trace: &Trace, known: &[KnownBuild<'_>]) {
    let mut values = Vec::new();
    for (i, edge) in trace.edges.iter().enumerate() {
        values.push((format!("edge_{i}"), edge.tick.0));
    }
    for (i, frame) in trace.frames.iter().enumerate() {
        values.push((format!("frame_{i}"), frame.end.0));
    }
    let observed = values
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect::<Vec<_>>();
    check_pin(name, elf, known, &observed);
}

#[test]
fn hal_delay_syst_blinky() {
    let Some(fw) = firmware() else { return };
    let trace = check(
        "delay-syst-blinky",
        &fw.delay_syst_blinky,
        48_001_000,
        48_000_000,
    );
    assert_eq!(trace.edges.len(), 2);
    assert_eq!((trace.edges[0].level, trace.edges[1].level), (true, false));
    let elapsed = trace.edges[1].tick.0 - trace.edges[0].tick.0;
    assert!(
        (48_000_000..=48_000_000 + SYST_OVERHEAD).contains(&elapsed),
        "{elapsed}"
    );
    pin(
        "hal_delay_syst_blinky",
        &fw.delay_syst_blinky,
        &trace,
        PIN_HAL_DELAY_SYST_BLINKY,
    );
}

#[test]
fn hal_blinky_timer_irq() {
    let Some(fw) = firmware() else { return };
    let trace = check(
        "blinky-timer-irq",
        &fw.blinky_timer_irq,
        48_001_000,
        16_000_000,
    );
    assert_eq!(trace.snapshot.rcc.pclk1_hz, 8_000_000);
    assert_eq!(trace.edges.len(), 4);
    assert_eq!(
        trace.edges.iter().map(|e| e.level).collect::<Vec<_>>(),
        [true, false, true, false]
    );
    assert!((16_000_000..=16_000_256).contains(&(trace.edges[1].tick.0 - trace.edges[0].tick.0)));
    // With TIMPRE reset and APB1 divided by two, TIM2 runs at 2 × PCLK1
    // (RM0383 §6.2 and RM0390 §6.2).
    // The first ISR also initializes its static LED/TIM handles; steady-state
    // edge spacing equals the hardware update period exactly.
    assert_eq!(trace.edges[3].tick.0 - trace.edges[2].tick.0, 16_000_000);
    assert!((15_999_936..=16_000_064).contains(&(trace.edges[2].tick.0 - trace.edges[1].tick.0)));
    pin(
        "hal_blinky_timer_irq",
        &fw.blinky_timer_irq,
        &trace,
        PIN_HAL_BLINKY_TIMER_IRQ,
    );
}
