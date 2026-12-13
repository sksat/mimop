use essiun_core::{board::BoardSystem, time::Tick};
use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;
use essiun_stm32h743::{
    gpio::{PortId, reg},
    usart::UsartId,
};
use essiun_testkit::firmware::{H743HalElfs, build_h743_hal};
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
