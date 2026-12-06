use std::sync::OnceLock;
use std::time::Instant;

use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::gpio::PortId;
use essiun_testkit::firmware::{F411HalElfs, build_f411_hal};

static FIRMWARE: OnceLock<Option<F411HalElfs>> = OnceLock::new();

fn firmware() -> Option<&'static F411HalElfs> {
    FIRMWARE
        .get_or_init(|| build_f411_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    snapshot: essiun_stm32f411::snapshot::Stm32f411Snapshot,
    edges: Vec<essiun_stm32f411::bus::PadEdge>,
    frames: Vec<essiun_stm32f411::usart::TxFrame>,
    hclk: u64,
}

fn run(elf: &[u8], end: u64, stride: Option<u64>) -> Trace {
    let mut board = NucleoF411reSystem::new();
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

#[test]
fn hal_blinky() {
    let Some(fw) = firmware() else { return };
    let trace = check("blinky", &fw.blinky, 1_000_000, 16_000_000);
    assert!(trace.edges.len() >= 10);
    let period = trace.edges[2].tick.0 - trace.edges[0].tick.0;
    assert!(period > 20_000);
    for pair in trace.edges.windows(3) {
        assert_eq!(pair[0].level, pair[2].level);
        assert!(pair[2].tick.0.abs_diff(pair[0].tick.0 + period) <= 2);
    }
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
    // The polling loop observes the SysTick wrap within 64 instruction ticks.
    assert!((48_000_000..=48_000_064).contains(&(trace.edges[1].tick.0 - trace.edges[0].tick.0)));
}

#[test]
fn hal_delay_timer_blinky() {
    let Some(fw) = firmware() else { return };
    let trace = check(
        "delay-timer-blinky",
        &fw.delay_timer_blinky,
        48_001_000,
        48_000_000,
    );
    assert_eq!(trace.edges.len(), 2);
    assert_eq!((trace.edges[0].level, trace.edges[1].level), (true, false));
    // TIM5's update is hardware timed; polling and the following GPIO store cost at most 64 ticks.
    assert!((48_000_000..=48_000_064).contains(&(trace.edges[1].tick.0 - trace.edges[0].tick.0)));
    // The source then requests 3 seconds from TIM5. A full low edge would require
    // another 144 million debug-mode busy-loop ticks; keep the normal suite under a minute.
    assert_eq!(trace.snapshot.rcc.pclk1_hz, 48_000_000);
    assert_eq!(
        trace.snapshot.tim[4].peek(essiun_stm32f411::tim::reg::PSC),
        47
    );
    assert_eq!(
        trace.snapshot.tim[4].peek(essiun_stm32f411::tim::reg::ARR),
        2_999_999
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
    // RM0383 §6.2 doubles TIM2's PCLK1 when APB1 is divided by two.
    // The first ISR also initializes its static LED/TIM handles; steady-state
    // edge spacing equals the hardware update period exactly.
    assert_eq!(trace.edges[3].tick.0 - trace.edges[2].tick.0, 16_000_000);
    assert!((15_999_936..=16_000_064).contains(&(trace.edges[2].tick.0 - trace.edges[1].tick.0)));
}

#[test]
fn hal_serial() {
    let Some(fw) = firmware() else { return };
    let trace = check("serial", &fw.serial, 32_400_000, 16_000_000);
    assert_eq!(trace.snapshot.rcc.pclk1_hz, 16_000_000);
    assert_eq!(trace.snapshot.usart[1].brr, 1667);
    let bytes = trace
        .frames
        .iter()
        .map(|f| f.data as u8)
        .collect::<Vec<_>>();
    assert_eq!(bytes, b"value: 00\r\nvalue: 01\r\n");
    let frame_ticks = 10 * u64::from(trace.snapshot.usart[1].brr);
    for line in trace.frames.chunks_exact(11) {
        for pair in line.windows(2) {
            assert_eq!(pair[1].end.0 - pair[0].end.0, frame_ticks);
        }
    }
    // TIM1 waits two seconds between writes; formatting adds bounded software work.
    assert!(
        (32_000_000..=32_000_000 + 11 * frame_ticks + 256)
            .contains(&(trace.frames[11].end.0 - trace.frames[0].end.0))
    );
}
