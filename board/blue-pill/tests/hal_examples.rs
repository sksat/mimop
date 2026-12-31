mod common;

use mimop::{board::Board, board_io::BoardInput, state::SaveState, time::Tick};
use mimop_blue_pill::BluePill;
use mimop_stm32f103::gpio::PortId;
use mimop_stm32f103::{
    i2c::{I2cComponent, I2cId},
    spi::{SpiComponent, SpiId},
};
use mimop_testkit::firmware::{F103HalElfs, build_f103_hal};
use mimop_testkit::firmware_pins::{KnownBuild, check as check_pin};
use std::sync::OnceLock;

fn firmware() -> Option<&'static F103HalElfs> {
    static ELFS: OnceLock<Option<F103HalElfs>> = OnceLock::new();
    ELFS.get_or_init(|| build_f103_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

fn load(elf: &[u8]) -> BluePill {
    let mut b = BluePill::new();
    b.load_elf(elf).unwrap();
    b.soc_mut().bus_mut().set_pad_edge_recording(true);
    b
}

fn run(b: &mut BluePill, end: u64) {
    b.run_until(Tick(end));
    assert!(
        !b.is_halted(),
        "{} {:?}",
        b.current_tick().0,
        b.halt_reason()
    );
}

#[test]
fn blinky() {
    let Some(f) = firmware() else { return };
    let elf = &f.blinky;
    let mut b = load(elf);
    run(&mut b, 16_010_000);
    let led = common::led_edges(&mut b);
    assert_eq!(led.len(), 2);
    assert_eq!(b.snapshot().scs.systick_rvr, 7_999_999);
    assert!(led[0].0.abs_diff(8_000_000) < 1000);
    assert!(led[0].1 && !led[1].1);
    assert!((led[1].0 - led[0].0).abs_diff(8_000_000) < 10);
    common::check_rust(
        "blinky",
        elf,
        "d86a7f5532972fe0",
        "08fd0412addaa122",
        &[("high", 8000179), ("low", 16000183)],
        &[("high", led[0].0), ("low", led[1].0)],
    );
}

#[test]
fn blinky_timer_irq() {
    let Some(f) = firmware() else { return };
    let elf = &f.blinky_timer_irq;
    let mut b = load(elf);
    run(&mut b, 24_010_000);
    let led = common::led_edges(&mut b);
    assert_eq!(b.snapshot().tim[1][3] & 1, 1);
    assert_ne!(b.snapshot().scs.nvic_enabled[0] & (1 << 28), 0);
    assert_eq!(led.len(), 4);
    let tim2 = b.snapshot().tim[1];
    assert_eq!((tim2[10] + 1) * (tim2[11] + 1), 8_000_000);
    assert!(
        led.iter()
            .enumerate()
            .all(|(i, &(t, high))| high == (i % 2 == 0) && t.abs_diff(i as u64 * 8_000_000) < 1000)
    );
    assert_eq!(led[3].0 - led[2].0, 8_000_000);
    common::check_rust(
        "blinky_timer_irq",
        elf,
        "753434e720bddac8",
        "548ad94b17d22edd",
        &[("first_irq", 8000512), ("second_irq", 16000472)],
        &[("first_irq", led[1].0), ("second_irq", led[2].0)],
    );
}

#[test]
fn pwm() {
    let Some(f) = firmware() else { return };
    let elf = &f.pwm;
    let mut b = load(elf);
    run(&mut b, 100_000);
    let trace = b.soc_mut().bus_mut().take_pad_edges();
    for pin in 0..3 {
        let e: Vec<_> = trace
            .iter()
            .filter(|e| e.port == PortId::A && e.pin == pin)
            .collect();
        assert!(e.len() >= 5);
        for e in e.windows(3).step_by(2) {
            assert!(e[0].level && !e[1].level && e[2].level);
            assert_eq!(e[1].tick.0 - e[0].tick.0, 2000 * (pin as u64 + 1));
            assert_eq!(e[2].tick.0 - e[0].tick.0, 8000);
        }
    }
    common::check_rust(
        "pwm",
        elf,
        "f76b0a80b2ad1abb",
        "41edc04f3f255ea7",
        &[("rise", 8255)],
        &[("rise", trace[0].tick.0)],
    );
}

#[test]
fn serial() {
    let Some(f) = firmware() else { return };
    let elf = &f.serial;
    let mut b = load(elf);
    run(&mut b, 10_000);
    let tx = b.soc_mut().bus_mut().take_tx_on_pin(PortId::B, 10);
    assert_eq!(tx.len(), 1);
    assert_eq!(tx[0].data as u8, b'X');
    assert!(b.push_uart_rx_paced(2, tx[0].data as u8).is_accepted());
    run(&mut b, 15_000);
    assert!(b.push_uart_rx_paced(2, b'!').is_accepted());
    run(&mut b, 20_000);
    let echo = b.soc_mut().bus_mut().take_tx_on_pin(PortId::B, 10);
    assert_eq!(echo.len(), 1);
    assert_eq!(echo[0].data as u8, b'!');
    common::check_rust(
        "serial",
        elf,
        "3faaf53a3db1f5e2",
        "3f9dc5a9bfd414f6",
        &[("tx", 1562), ("echo", 16417)],
        &[("tx", tx[0].end.0), ("echo", echo[0].end.0)],
    );
}

#[test]
fn serial_dma_tx() {
    let Some(f) = firmware() else { return };
    let elf = &f.serial_dma_tx;
    let mut b = load(elf);
    run(&mut b, 420_000);
    let tx = b.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 9);
    assert_eq!(
        tx.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"The quick brown fox jumps over the lazy dog."
    );
    // RM0008 Table 78: DMA1 channel 4 CPAR must point to USART1_DR.
    assert_eq!(b.snapshot().dma1[19], 0x4001_3804);
    assert!(tx.windows(2).all(|w| w[1].end.0 - w[0].end.0 == 8330));
    common::check_rust(
        "serial_dma_tx",
        elf,
        "21921db03552e00d",
        "2bdff17182482932",
        &[("first", 16865), ("last", 375055)],
        &[("first", tx[0].end.0), ("last", tx.last().unwrap().end.0)],
    );
}

#[test]
fn adc_dma_circ() {
    let Some(f) = firmware() else { return };
    let elf = &f.adc_dma_circ;
    let mut b = load(elf);
    b.set_adc_voltage(0, 1.65).unwrap();
    b.run_until(Tick(100_000));
    let dma = b.snapshot().dma1;
    // The upstream terminal BKPT follows both successful half reads and stop().
    assert!(
        b.halt_reason()
            .unwrap_or_default()
            .ends_with("Breakpoint { imm8: 0 }"),
        "{:?}",
        b.halt_reason()
    );
    assert_eq!(dma[2] & 0x21, 0x20);
    assert_eq!(dma[3], 16);
    assert_eq!(dma[4], 0x4001_244c);
    let mut buf = [0; 32];
    assert_eq!(
        b.rtt_capability()
            .unwrap()
            .memory
            .read_memory(dma[5], &mut buf),
        32
    );
    assert!(
        buf.as_chunks()
            .0
            .iter()
            .all(|&v| u16::from_le_bytes(v) == 2048)
    );
    common::check_rust(
        "adc_dma_circ",
        elf,
        "797b75b8d6c80097",
        "17a63a230d48e8d6",
        &[("complete", 3959)],
        &[("complete", b.current_tick().0)],
    );
}

#[test]
fn exti() {
    let Some(f) = firmware() else { return };
    let elf = &f.exti;
    let mut b = load(elf);
    for (tick, level) in [(0, false), (10000, true), (20000, false)] {
        run(&mut b, tick);
        b.drive_gpio(7, Some(level)).unwrap();
    }
    run(&mut b, 30000);
    let led = common::led_edges(&mut b);
    assert_eq!(led.len(), 2);
    assert!(led[0].1 && !led[1].1);
    assert!(led[0].0.abs_diff(10000) < 100 && led[1].0.abs_diff(20000) < 100);
    mimop_testkit::firmware_pins::check(
        "exti",
        elf,
        &[mimop_testkit::firmware_pins::KnownBuild {
            fingerprint: "1b9c916a37900d0e",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), any CARGO_HOME (no registry paths loaded)",
            values: &[("high", 10025), ("low", 20025)],
        }],
        &[("high", led[0].0), ("low", led[1].0)],
    );
}

#[test]
fn bus_spi_setup() {
    use mimop::bus::BusAccessor;
    use mimop_stm32f103::{memory_map::GPIOA_BASE, spi::bit::*};
    let Some(f) = firmware() else { return };
    let mut b = load(&f.spi);
    run(&mut b, 5000);
    let mut reference = load(&f.spi);
    while reference.current_tick() < b.current_tick() {
        assert!(reference.step_one());
    }
    assert!(reference.save_state().unwrap() == b.save_state().unwrap());
    let cr = b
        .soc_mut()
        .bus_mut()
        .read32(&(), SpiId::One.base())
        .unwrap();
    let pa4 = b.soc_mut().bus_mut().read32(&(), GPIOA_BASE).unwrap() >> 16 & 15;

    check_pin(
        "spi",
        &f.spi,
        &[KnownBuild {
            fingerprint: "4cd8e34fece1ba4a",
            toolchain: "rustc 1.90.0, local CARGO_HOME",
            values: &[("cr1", 855)],
        }],
        &[("cr1", cr.into())],
    );
    let div8 = 2 << CR1_BR_SHIFT;
    assert_eq!(
        cr,
        CR1_SSM | CR1_SSI | CR1_SPE | div8 | CR1_MSTR | CR1_CPOL | CR1_CPHA
    );
    assert!((1..=3).contains(&pa4));
}

#[test]
fn bus_spi_dma() {
    let Some(f) = firmware() else { return };
    let mut b = load(&f.spi_dma);
    b.attach_spi_component(SpiId::Two, SpiComponent::register_file(), None);
    let mut ticks = Vec::new();
    let mut last = None;
    let message = b"hello, world";
    while b.current_tick().0 < 20_000 {
        assert!(b.step_one(), "{:?}", b.halt_reason());
        let SpiComponent::RegisterFile { command, regs } =
            &b.spi_port(SpiId::Two).components()[0].model
        else {
            panic!()
        };
        if *command != last {
            last = *command;
            ticks.push(b.current_tick().0);
            assert!(ticks.len() <= message.len());
            assert_eq!(last, Some((message[0] + ticks.len() as u8 - 1, false)));
            let payload = &message[1..ticks.len()];
            let start = usize::from(message[0]);
            assert_eq!(&regs.as_flattened()[start..start + payload.len()], payload);
        }
    }
    // The HAL rounds the requested 100 kHz to BR=5 (8 MHz / 64).
    assert_eq!(ticks.len(), message.len());
    assert!(ticks.windows(2).all(|pair| pair[1] - pair[0] == 8 * 64));
    check_pin(
        "spi-dma",
        &f.spi_dma,
        &[KnownBuild {
            fingerprint: "98f35f06fccb0c2b",
            toolchain: "rustc 1.90.0, local CARGO_HOME",
            values: &[("first", 792)],
        }],
        &[("first", ticks[0])],
    );
    let mut fast = load(&f.spi_dma);
    fast.attach_spi_component(SpiId::Two, SpiComponent::register_file(), None);
    run(&mut fast, 20_000);
    assert!(fast.save_state().unwrap() == b.save_state().unwrap());
}

#[test]
fn bus_i2c_scanner() {
    let Some(f) = firmware() else { return };
    let mut b = load(&f.i2c_scanner);
    b.attach_i2c_component(I2cId::One, I2cComponent::eeprom24(0x50, 256, 8, 1));
    b.attach_i2c_component(I2cId::One, I2cComponent::register_file(0x3c));
    let text = mimop_testkit::firmware::replay_rtt_text(&mut b, 500_000);
    check_pin(
        "scanner",
        &f.i2c_scanner,
        &[KnownBuild {
            fingerprint: "ad242425c144ac99",
            toolchain: "rustc 1.90.0, local CARGO_HOME",
            values: &[("length", 414)],
        }],
        &[("length", text.len() as u64)],
    );
    mimop_testkit::firmware::assert_i2c_scan(&text, &[0x3c, 0x50]);
}

// RM0008 §25. Each frame shifts the previously loaded byte.
#[test]
fn hal_spi_slave_echo() {
    let Some(f) = firmware() else { return };
    let mut b = load(&f.spi_slave);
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
    let mut b = load(&f.i2c_ten);
    b.soc_mut()
        .bus_mut()
        .wire_i2c((1, [22, 23]), (2, [26, 27]))
        .unwrap();
    b.run_until(Tick(100_000));
    assert!(!b.is_halted());
    assert_eq!(b.soc_mut().cpu_read32(0x4000_5810).unwrap(), 0x35);
}
