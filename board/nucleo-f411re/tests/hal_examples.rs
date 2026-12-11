use std::sync::OnceLock;
use std::time::Instant;

use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::gpio::PortId;
use essiun_testkit::firmware::{F411HalElfs, build_f411_hal};
use essiun_testkit::firmware_pins::{KnownBuild, check as check_pin};

const PIN_HAL_BLINKY: &[KnownBuild<'_>] = &[KnownBuild {
    fingerprint: "d7963b7f97ac2dc5",
    toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), any CARGO_HOME (no registry paths loaded)",
    values: &[
        ("edge_0", 125),
        ("edge_1", 100126),
        ("edge_2", 190128),
        ("edge_3", 290129),
        ("edge_4", 380131),
        ("edge_5", 480132),
        ("edge_6", 570134),
        ("edge_7", 670135),
        ("edge_8", 760137),
        ("edge_9", 860138),
        ("edge_10", 950140),
    ],
}];
const PIN_HAL_BLINKY_TIMER_IRQ: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "fc7d59bbb2df1575",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("edge_0", 435),
            ("edge_1", 16000587),
            ("edge_2", 32000547),
            ("edge_3", 48000547),
        ],
    },
    KnownBuild {
        fingerprint: "f76fb7ab4cd4ab97",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("edge_0", 435),
            ("edge_1", 16000587),
            ("edge_2", 32000547),
            ("edge_3", 48000547),
        ],
    },
];
const PIN_HAL_DELAY_SYST_BLINKY: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "5d00ba49d171b6f0",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[("edge_0", 696), ("edge_1", 48000756)],
    },
    KnownBuild {
        fingerprint: "5b8c49f035ab2476",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[("edge_0", 696), ("edge_1", 48000756)],
    },
];
const PIN_HAL_SERIAL: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "600bb04ad826f254",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("frame_0", 33842),
            ("frame_1", 50512),
            ("frame_2", 67182),
            ("frame_3", 83852),
            ("frame_4", 100522),
            ("frame_5", 117192),
            ("frame_6", 133862),
            ("frame_7", 150532),
            ("frame_8", 167202),
            ("frame_9", 183872),
            ("frame_10", 200542),
            ("frame_11", 32183976),
            ("frame_12", 32200646),
            ("frame_13", 32217316),
            ("frame_14", 32233986),
            ("frame_15", 32250656),
            ("frame_16", 32267326),
            ("frame_17", 32283996),
            ("frame_18", 32300666),
            ("frame_19", 32317336),
            ("frame_20", 32334006),
            ("frame_21", 32350676),
        ],
    },
    KnownBuild {
        fingerprint: "c0d7e756f2341303",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("frame_0", 33842),
            ("frame_1", 50512),
            ("frame_2", 67182),
            ("frame_3", 83852),
            ("frame_4", 100522),
            ("frame_5", 117192),
            ("frame_6", 133862),
            ("frame_7", 150532),
            ("frame_8", 167202),
            ("frame_9", 183872),
            ("frame_10", 200542),
            ("frame_11", 32183976),
            ("frame_12", 32200646),
            ("frame_13", 32217316),
            ("frame_14", 32233986),
            ("frame_15", 32250656),
            ("frame_16", 32267326),
            ("frame_17", 32283996),
            ("frame_18", 32300666),
            ("frame_19", 32317336),
            ("frame_20", 32334006),
            ("frame_21", 32350676),
        ],
    },
];
const PIN_HAL_DELAY_TIMER_BLINKY: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "37d35b9e668ce8bd",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[("edge_0", 731), ("edge_1", 48000751)],
    },
    KnownBuild {
        fingerprint: "7bbf99cd1c7b4819",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[("edge_0", 731), ("edge_1", 48000751)],
    },
];
const PIN_HAL_DELAY_TIMER_FULL_LOW_PHASE: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "37d35b9e668ce8bd",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[("edge_0", 731), ("edge_1", 48000751), ("edge_2", 192000772)],
    },
    KnownBuild {
        fingerprint: "7bbf99cd1c7b4819",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[("edge_0", 731), ("edge_1", 48000751), ("edge_2", 192000772)],
    },
];

static FIRMWARE: OnceLock<Option<F411HalElfs>> = OnceLock::new();

fn firmware() -> Option<&'static F411HalElfs> {
    FIRMWARE
        .get_or_init(|| build_f411_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

#[test]
fn hal_pwm_example_drives_pa8_at_100_us_half_duty() {
    let Some(fw) = firmware() else { return };
    let run_pwm = |step: bool| {
        let mut board = NucleoF411reSystem::new();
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
    assert!(matches!(fast.3, essiun_stm32f411::gpio::PinDrive::Undriven));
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
    pin("hal_blinky", &fw.blinky, &trace, PIN_HAL_BLINKY);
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
    pin(
        "hal_delay_syst_blinky",
        &fw.delay_syst_blinky,
        &trace,
        PIN_HAL_DELAY_SYST_BLINKY,
    );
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
    // Check the programmed duration of the next delay while the debug run is bounded.
    assert_eq!(trace.snapshot.rcc.pclk1_hz, 48_000_000);
    assert!(trace.snapshot.flash_acr & 0xf >= 1);
    assert_eq!(trace.snapshot.pwr.read(0, true) >> 14 & 3, 2);
    assert_eq!(
        trace.snapshot.tim[4].peek(essiun_stm32f411::tim::reg::PSC),
        47
    );
    assert_eq!(
        trace.snapshot.tim[4].peek(essiun_stm32f411::tim::reg::ARR),
        2_999_999
    );
    pin(
        "hal_delay_timer_blinky",
        &fw.delay_timer_blinky,
        &trace,
        PIN_HAL_DELAY_TIMER_BLINKY,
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
    pin(
        "hal_blinky_timer_irq",
        &fw.blinky_timer_irq,
        &trace,
        PIN_HAL_BLINKY_TIMER_IRQ,
    );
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
    pin("hal_serial", &fw.serial, &trace, PIN_HAL_SERIAL);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release-only: full step_one run")]
fn hal_full_step_one_equivalence() {
    let Some(fw) = firmware() else { return };
    for (name, elf, end) in [
        (
            "blinky-timer-irq",
            fw.blinky_timer_irq.as_slice(),
            33_000_000,
        ),
        (
            "delay-timer-blinky",
            fw.delay_timer_blinky.as_slice(),
            49_000_000,
        ),
        ("serial", fw.serial.as_slice(), 33_000_000),
    ] {
        let start = Instant::now();
        assert_eq!(run(elf, end, Some(0)), run(elf, end, None), "{name}");
        eprintln!(
            "{name} full step_one: {:.2}s",
            start.elapsed().as_secs_f64()
        );
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release-only: full step_one run")]
fn hal_delay_timer_full_low_phase() {
    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let trace = run(&fw.delay_timer_blinky, 192_100_000, None);
    assert!(trace.edges.len() >= 3);
    assert!((144_000_000..=144_000_064).contains(&(trace.edges[2].tick.0 - trace.edges[1].tick.0)));
    pin(
        "hal_delay_timer_full_low_phase",
        &fw.delay_timer_blinky,
        &trace,
        PIN_HAL_DELAY_TIMER_FULL_LOW_PHASE,
    );
    eprintln!(
        "delay-timer-blinky full low phase: {:.2}s",
        start.elapsed().as_secs_f64()
    );
}
