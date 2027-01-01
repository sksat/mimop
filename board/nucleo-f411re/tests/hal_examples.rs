use soc::{
    i2c::{I2cComponent, I2cId},
    spi::{SpiComponent, SpiId},
};
use std::sync::OnceLock;
use std::time::Instant;

use mimop::board::Board as BoardTrait;
use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_nucleo_f411re::NucleoF411re as Board;
use mimop_stm32f4 as soc;
use mimop_stm32f4::gpio::PortId;
use mimop_testkit::firmware::{F411HalElfs, build_f411_hal};
use mimop_testkit::firmware_pins::{KnownBuild, check as check_pin};
use soc::snapshot::Stm32f411Snapshot as Snapshot;

const SYST_OVERHEAD: u64 = 64;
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

include!("common/hal.rs");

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
    assert_eq!(trace.snapshot.tim[4].peek(mimop_stm32f4::tim::reg::PSC), 47);
    assert_eq!(
        trace.snapshot.tim[4].peek(mimop_stm32f4::tim::reg::ARR),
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
    for line in trace.frames.as_chunks::<11>().0 {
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

#[test]
fn bus_spi_dma() {
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&f.spi_dma).unwrap();
    b.attach_spi_component(SpiId::Two, SpiComponent::register_file(), None);
    const DMA1_STREAM4: u32 = 16 + 15;
    let mut irq = None;
    while b.current_tick().0 < 200_000 {
        assert!(b.step_one(), "{:?}", b.halt_reason());
        if b.soc().cpu().xpsr() & 0x1ff == DMA1_STREAM4 && irq.is_none() {
            irq = Some((b.current_tick().0, b.save_state().unwrap()));
        }
        let SpiComponent::RegisterFile { command, regs } =
            &b.spi_port(SpiId::Two).components()[0].model
        else {
            panic!()
        };
        if *command == Some((199, false)) {
            // The first buffer's zero is the register-file write command.
            let data = regs.as_flattened();
            assert!(data[..99].iter().copied().eq(1..=99));
            assert!(data[99..199].iter().copied().eq(1..=100));
            let (tick, saved) = irq.expect("DMA1_STREAM4 entry");
            check_pin(
                "spi-dma",
                &f.spi_dma,
                &[KnownBuild {
                    fingerprint: "faf18d608418c7a1",
                    toolchain: "rustc 1.90.0, local CARGO_HOME",
                    values: &[("irq", 4219)],
                }],
                &[("irq", tick)],
            );
            let mut restored = Board::new();
            restored.restore_state(&saved).unwrap();
            restored.run_until(b.current_tick());
            assert!(b.save_state().unwrap() == restored.save_state().unwrap());
            return;
        }
    }
    panic!("SPI2 did not finish the second DMA buffer")
}

#[test]
fn bus_i2c_scanner() {
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&f.i2c_scanner).unwrap();
    b.attach_i2c_component(I2cId::One, I2cComponent::eeprom24(0x50, 256, 8, 1));
    b.attach_i2c_component(I2cId::One, I2cComponent::register_file(0x3c));
    let text = mimop_testkit::firmware::replay_rtt_text(&mut b, 500_000);
    check_pin(
        "scanner",
        &f.i2c_scanner,
        &[KnownBuild {
            fingerprint: "6d784cd1af3a1479",
            toolchain: "rustc 1.90.0, local CARGO_HOME",
            values: &[("length", 414)],
        }],
        &[("length", text.len() as u64)],
    );
    mimop_testkit::firmware::assert_i2c_scan(&text, &[0x3c, 0x50]);
}

// RM0383 §20. Each frame shifts the previously loaded byte.
#[test]
fn hal_spi_slave_echo() {
    use mimop::board_io::BoardInput;
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&f.spi_slave).unwrap();
    b.run_until(Tick(100_000));
    b.spi_transfer(mimop::board_io::SpiTransfer {
        bus: 1,
        hz: 10000,
        words: vec![0x58, 0],
    })
    .unwrap();
    b.run_until(Tick(300_000));
    assert_eq!(b.take_spi_result().unwrap().words, [Some(0x35), Some(0x58)]);
}

// RM0008 §26.3.3 and RM0383 §18.3.3. Only the EV9 retry reaches I2C2.
#[test]
fn hal_ten_bit_write_header() {
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&f.i2c_ten).unwrap();
    b.soc_mut()
        .bus_mut()
        .wire_i2c((1, [22, 23]), (2, [26, 25]))
        .unwrap();
    b.run_until(Tick(100_000));
    assert!(!b.is_halted());
    assert_eq!(b.soc_mut().cpu_read32(0x4000_5810).unwrap(), 0x35);
}

// RM0383 §19.3.3. Add PA3 RX to the HAL example's transmit-only USART2.
#[test]
fn hal_uart_pad() {
    use mimop::board_io::BoardInput;
    let Some(fw) = firmware() else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&fw.serial).unwrap();
    b.run_until(Tick(250_000));
    let s = b.soc_mut();
    for (address, mask, value) in [
        (0x4002_0000, 3 << 6, 2 << 6),
        (0x4002_0020, 15 << 12, 7 << 12),
        (0x4000_440c, 0, 4),
    ] {
        let old = s.cpu_read32(address).unwrap();
        s.cpu_write32(address, old & !mask | value).unwrap();
    }
    assert_eq!(s.cpu_read32(0x4000_4408).unwrap(), 1667);
    b.drive_gpio(3, Some(true)).unwrap();
    for slot in 0..10 {
        b.run_until(Tick(250_000 + (slot + 1) * 1660));
        b.drive_gpio(3, Some((0x34a >> slot) & 1 != 0)).unwrap();
    }
    b.run_until(Tick(270_000));
    assert_eq!(b.soc_mut().cpu_read32(0x4000_4400).unwrap() & 0x2f, 32);
    assert_eq!(b.soc_mut().cpu_read32(0x4000_4404).unwrap(), 0xa5);
}
