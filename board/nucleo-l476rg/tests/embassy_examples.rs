use mimop_core::{
    board::Board as BoardTrait,
    board_io::BoardInput,
    defmt_bridge::DefmtDecoder,
    rtt_poller::{RttPoller, RttPollerConfig},
    time::Tick,
};
use mimop_nucleo_l476rg::NucleoL476rg as Board;
use mimop_stm32l476::gpio::PortId;
use mimop_testkit::firmware::{L476EmbassyElfs, build_l476_embassy};
use std::sync::OnceLock;

fn firmware() -> Option<&'static L476EmbassyElfs> {
    static FW: OnceLock<Option<L476EmbassyElfs>> = OnceLock::new();
    FW.get_or_init(|| build_l476_embassy(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn boot(elf: &[u8]) -> Board {
    let mut b = Board::new();
    b.load_elf(elf).unwrap();
    run(&mut b, 30_000);
    b
}
fn run(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}
fn logs(b: &mut Board, elf: &[u8]) -> String {
    let range = b.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let (bytes, defmt) = poller
        .poll(b.rtt_capability().unwrap().memory)
        .expect("RTT output");
    assert!(defmt);
    DefmtDecoder::from_elf(elf)
        .unwrap()
        .decode(&bytes)
        .join("\n")
}
#[test]
fn blinky_msi_and_pll() {
    let Some(f) = firmware() else { return };
    for (elf, hz) in [(&f.blinky, 4_000_000), (&f.blinky_pll, 80_000_000)] {
        let mut b = boot(elf);
        assert_eq!(b.sys_clk_hz(), hz);
        assert!(logs(&mut b, elf).contains("Hello World!"));
        assert!(b.led_on());
        // TIM2 divides HCLK by an integer for the 32768 Hz time driver.
        let timer_hz = 32_768_u64;
        let period = hz / timer_hz * (300 * timer_hz).div_ceil(1000);
        for n in 1..=3 {
            run(&mut b, period * n - 2000);
            assert_eq!(b.led_on(), n % 2 == 1, "{} {:?}", hz, b.current_tick());
            run(&mut b, period * n + 20_000);
            assert_eq!(b.led_on(), n % 2 == 0, "{} {:?}", hz, b.current_tick());
        }
    }
}
#[test]
fn exti_press_and_release() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.button_exti);
    b.set_button("B1", true).unwrap();
    run(&mut b, 60_000);
    b.set_button("B1", false).unwrap();
    run(&mut b, 90_000);
    let log = logs(&mut b, &f.button_exti);
    assert_eq!(log.matches("Pressed!").count(), 1, "{log}");
    assert_eq!(log.matches("Released!").count(), 1, "{log}");
    assert!(log.find("Pressed!") < log.find("Released!"));
}
#[test]
fn blocking_vcp_echo() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.usart);
    let frames = b.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"Hello Embassy World!\r\n"
    );
    for pair in frames.windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, 350);
    }
    assert!(b.push_rx_on_pin(PortId::A, 3, u16::from(b'A')));
    run(&mut b, 30_699);
    assert!(b.drain_uart_tx(0).is_empty());
    run(&mut b, 31_000);
    assert_eq!(b.drain_uart_tx(0), b"A");
    assert!(logs(&mut b, &f.usart).contains("starting echo"));
}
#[test]
fn dma_writes_resume_after_completion() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.usart_dma);
    run(&mut b, 45_000);
    let tx = b.drain_uart_tx(0);
    assert!(
        tx.starts_with(b"Hello DMA World 0!\r\nHello DMA World 1!\r\nHello DMA World 2!\r\n"),
        "{tx:?}"
    );
    let log = logs(&mut b, &f.usart_dma);
    assert!(log.matches("wrote DMA").count() >= 3, "{log}");
}

#[test]
fn adc_blocking_reads_pc0_at_eight_bits() {
    let Some(fw) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&fw.adc).unwrap();
    b.set_adc_voltage(1, 1.65).unwrap();
    run(&mut b, 30_000);
    let log = logs(&mut b, &fw.adc);
    // RM0351 ADC_CFGR.RES = 0b10 drops four low bits from the midscale code (2048 >> 4).
    let readings = log.matches("--> ").count();
    assert!(readings >= 2, "{log}");
    assert_eq!(log.matches("--> 128 ").count(), readings, "{log}");
}

#[test]
fn adc_dma_interleaves_pa0_and_pa1_across_ring_wrap() {
    let Some(fw) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&fw.adc_dma).unwrap();
    b.set_adc_voltage(5, 1.1).unwrap();
    b.set_adc_voltage(6, 2.2).unwrap();
    // Three half-buffer reads exercise both halves and the return to the first.
    run(&mut b, 600_000);
    let log = logs(&mut b, &fw.adc_dma);
    assert!(!log.contains("Error"), "{log}");
    let expected =
        "adc1 first 10 samples: [1365, 2730, 1365, 2730, 1365, 2730, 1365, 2730, 1365, 2730]";
    let batches = log.matches("adc1 first 10 samples:").count();
    assert!(batches >= 3, "{log}");
    assert_eq!(log.matches(expected).count(), batches, "{log}");
}

use mimop_core::board::BoardSignals as _;
