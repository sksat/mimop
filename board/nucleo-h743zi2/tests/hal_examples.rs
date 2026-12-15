use essiun_core::{board::BoardSystem, time::Tick};
use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;
use essiun_stm32h743::{
    gpio::{PortId, reg},
    usart::UsartId,
};
use essiun_testkit::firmware::{H743HalElfs, build_h743_hal};
use essiun_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

fn firmware() -> Option<&'static H743HalElfs> {
    static ELFS: OnceLock<Option<H743HalElfs>> = OnceLock::new();
    ELFS.get_or_init(|| build_h743_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn boot(elf: &[u8]) -> Board {
    let mut b = Board::new();
    b.load_elf(elf).unwrap();
    b
}
fn run(b: &mut Board, t: u64) {
    b.run_until(Tick(t));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}

fn edges(elf: &[u8], period: u64, with_input: bool) {
    let mut b = boot(elf);
    let mut seen_input = false;
    let mut last = 0;
    for on in [true, false, true, false, true] {
        if last != 0 {
            run(&mut b, last + period - 1);
            assert_ne!(b.leds()[1], on);
        }
        for _ in 0..10_000 {
            assert!(b.step_one(), "{}", b.debug_summary());
            seen_input |= b.soc().bus().gpio(PortId::E).config(reg::MODER) & 12 == 0;
            if b.leds()[1] == on {
                break;
            }
        }
        assert_eq!(b.leds()[1], on, "{}", b.debug_summary());
        assert_eq!(b.sys_clk_hz(), 100_000_000);
        let now = b.soc().current_tick().0;
        if last != 0 {
            assert!(
                (period..period + 500).contains(&(now - last)),
                "{}",
                now - last
            );
        }
        last = now;
    }
    assert_eq!(seen_input, with_input);
}

#[test]
fn blinky() {
    let Some(f) = firmware() else { return };
    // HAL 0.16 delay_us truncates 100 MHz / 8 MHz to 12 before
    // multiplying by 500000. The nominal 1 Hz waveform has 480 ms half-cycles.
    edges(&f.blinky, 48_000_000, false);
}

#[test]
fn gpio_with_input() {
    let Some(f) = firmware() else { return };
    edges(&f.gpio_with_input, 9_600_000, true);
}

#[test]
fn rcc() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.rcc);
    run(&mut b, 20_000);
    let c = b.soc().bus().rcc().clocks();
    assert_eq!((c.sys_hz, c.hclk_hz), (100_000_000, 50_000_000));
}

#[test]
fn reset_reason() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.reset_reason);
    run(&mut b, 20_000);
    assert_eq!(b.leds(), [false, false, true]);
    assert_eq!(b.soc().bus().rcc().read(0xd0), Some(0));
    run(&mut b, 960_050_000);
    assert_eq!(b.leds(), [true, false, false]);
}

#[test]
fn serial() {
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    // PC10/11 AF7 bypass the ST-LINK VCP on PD8/9. Loading directly
    // keeps the SoC frame queue instead of installing the PD8 drain.
    b.soc_mut().load_elf(&f.serial).unwrap();
    run(&mut b, 1_400_000);
    assert_eq!(b.sys_clk_hz(), 160_000_000);
    let c = b.soc().bus().gpio(PortId::C);
    assert_eq!(c.config(reg::AFRH) & 0xff00, 0x7700);
    assert_eq!(c.config(reg::MODER) >> 20 & 15, 10);
    let id = UsartId::Usart3;
    let frames = b.soc_mut().take_tx(id);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"Hello, world!\n"
    );
    let kernel = b.soc().bus().rcc().usart_hz(id).unwrap();
    let brr = b.snapshot().usart[id as usize].brr;
    assert!(brr.abs_diff(kernel / 19_200) <= 1);
    let frame_ticks = 10 * u64::from(brr) * b.sys_clk_hz() / u64::from(kernel);
    for pair in frames.windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, frame_ticks);
    }
    for byte in [0x41, 0xa5] {
        assert!(b.soc_mut().inject_rx(id, byte));
        let end = b.soc().current_tick().0 + 100_000;
        run(&mut b, end);
        assert_eq!(
            b.soc_mut()
                .take_tx(id)
                .iter()
                .map(|f| f.data)
                .collect::<Vec<_>>(),
            [byte]
        );
    }
}

#[test]
fn vos0() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.vos0);
    run(&mut b, 20000);
    let bus = b.soc().bus();
    assert_eq!(bus.pwr().vos(), 0);
    assert_eq!(bus.rcc().clocks().sys_hz, 480_000_000);
    assert_eq!(bus.rcc().clocks().hclk_hz, 240_000_000);
    assert_ne!(bus.rcc().read(0).unwrap() & (1 << 25), 0);
}

#[test]
fn tick_timer() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.tick_timer);
    run(&mut b, 20000);
    let a = b.soc_mut().cpu_read32(0x40000024).unwrap();
    run(&mut b, 120000);
    assert_eq!(b.soc_mut().cpu_read32(0x40000024).unwrap() - a, 1000);
    assert_ne!(b.snapshot().scs.nvic_enabled[0] & (1 << 28), 0);
}

#[test]
fn blinky_timer() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.blinky_timer);
    run(&mut b, 20000);
    assert!(b.leds()[1]);
    let hz = b.sys_clk_hz();
    run(&mut b, hz / 50);
    assert!(b.leds()[1]);
    run(&mut b, hz / 50 + 20000);
    assert!(!b.leds()[1]);
    run(&mut b, hz * 52 / 100 + 40000);
    assert!(b.leds()[1]);
}

#[test]
fn exti_interrupt() {
    use essiun_core::board_io::BoardInput;
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.exti_interrupt);
    // A jumper from B1 (PC13) to the example's second input (PC5).
    let press = |board: &mut Board, down| {
        board.set_button("B1", down).unwrap();
        let level = board.soc().bus().gpio(PortId::C).external_inputs()[13];
        board.drive_gpio(32 + 5, level).unwrap();
    };
    press(&mut b, false);
    run(&mut b, 20000);
    assert_eq!(b.soc().gpio_levels(PortId::A) & 2, 0);
    press(&mut b, true);
    assert_ne!(b.snapshot().scs.nvic_pending[0] & (1 << 23), 0);
    run(&mut b, 21000);
    assert_ne!(b.soc().gpio_levels(PortId::A) & 2, 0);
}

#[test]
fn fractional_pll() {
    use essiun_stm32h743::rcc::Output;
    let Some(f) = firmware() else { return };
    // The example programs P and FRACN before rejecting Q and R dividers >128.
    let mut original = boot(&f.fractional_pll);
    run(&mut original, 30000);
    let programmed = original.soc().bus().rcc();
    assert_ne!(programmed.read(0x3c), Some(0));
    assert_eq!(programmed.pll_output(2, Output::P), None);
    let mut b = boot(&f.fractional_p);
    run(&mut b, 30000);
    let r = b.soc().bus().rcc();
    assert_eq!(r.clocks().sys_hz, 100_000_000);
    let (n, d) = r.pll_output(2, Output::P).unwrap();
    assert!((12288000..12288100).contains(&(n / d)), "{n}/{d}");
    assert_eq!(r.read(0x3c), programmed.read(0x3c));
    assert_eq!(
        r.read(0x38).unwrap() & 0xffff,
        programmed.read(0x38).unwrap() & 0xffff
    );
}

#[test]
fn dma() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.dma);
    run(&mut b, 30000);
    assert_ne!(b.soc_mut().cpu_read32(0x40020004).unwrap() & 32, 0);
    let bus = b.soc().bus();
    let src = bus.memory_slice(0x38000000, 80).unwrap();
    assert_ne!(src, [0; 80]);
    assert_eq!(src, bus.memory_slice(0x24000000, 80).unwrap());
    // With logging off, the successful assert_eq! leads to a NOP loop.
    for _ in 0..8 {
        if b.soc().peek(b.snapshot().cpu.pc, 2) == Some(0xbf00) {
            return;
        }
        assert!(b.step_one());
    }
    panic!("DMA did not reach the success loop: {}", b.debug_summary());
}

#[test]
fn cache480() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.cache480);
    let mut last = 0;
    let mut intervals = Vec::new();
    for level in [true, false, true, false] {
        if last != 0 {
            run(&mut b, last + 480_000);
        }
        assert_ne!(b.leds()[0], level);
        for _ in 0..100_000 {
            assert!(b.step_one(), "{}", b.debug_summary());
            if b.leds()[0] == level {
                break;
            }
        }
        assert_eq!(b.leds()[0], level, "{}", b.debug_summary());
        let now = b.soc().current_tick().0;
        if last != 0 {
            assert!((480_000..480_500).contains(&(now - last)));
            intervals.push(now - last);
        }
        last = now;
    }
    check(
        "cache480",
        &f.cache480,
        &[KnownBuild {
            fingerprint: "eb9ee0bad82cf3e6",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
            values: &[("high_1", 480062), ("low", 480056), ("high_2", 480056)],
        }],
        &[
            ("high_1", intervals[0]),
            ("low", intervals[1]),
            ("high_2", intervals[2]),
        ],
    );
    assert_eq!(b.snapshot().scs.ccr & 0x30000, 0x30000);
    assert_eq!(b.soc().bus().pwr().vos(), 0);
    assert_eq!(b.sys_clk_hz(), 480_000_000);
    assert_eq!(b.drain_uart_tx(0), b"480 MHz\r\n");
}

fn mdma_success(name: &str, elf: &[u8], channel: u32, fingerprint: &str, idle: u64) {
    let mut b = boot(elf);
    run(&mut b, 100000);
    assert_eq!(
        b.soc_mut().cpu_read32(0x52000054 + 64 * channel).unwrap() & 0x1ffff,
        0
    );
    for _ in 0..8 {
        let pc = b.snapshot().cpu.pc;
        if b.soc().peek(pc, 2) == Some(0xbf00) {
            check(
                name,
                elf,
                &[KnownBuild {
                    fingerprint,
                    toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14)",
                    values: &[("idle", idle)],
                }],
                &[("idle", pc as u64)],
            );
            return;
        }
        assert!(b.step_one());
    }
    panic!("{name} did not reach success loop {}", b.debug_summary());
}

#[test]
fn mdma() {
    if let Some(f) = firmware() {
        mdma_success("mdma", &f.mdma, 1, "d2468a20f62d66ec", 0x0800_314a)
    }
}

#[test]
fn mdma_bursts() {
    if let Some(f) = firmware() {
        mdma_success(
            "mdma_bursts",
            &f.mdma_bursts,
            2,
            "d39583dc2f4782ab",
            0x0800_35d2,
        )
    }
}
