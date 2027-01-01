use mimop::{
    board::Board as BoardTrait,
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use mimop_nucleo_l476rg::NucleoL476rg as Board;
use mimop_stm32l476::spi::{SpiComponent, SpiId::Spi1};
use mimop_stm32l476::{gpio::PortId, memory_map::*};
use mimop_testkit::firmware::{L476HalElfs, build_l476_hal};
use std::sync::OnceLock;

fn boot(select: impl FnOnce(&L476HalElfs) -> &[u8]) -> Option<Board> {
    static FW: OnceLock<Option<L476HalElfs>> = OnceLock::new();
    let fw = FW
        .get_or_init(|| build_l476_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()?;
    let mut b = Board::new();
    b.load_elf(select(fw)).unwrap();
    Some(b)
}
fn run(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}
fn breakpoint(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(
        b.halt_reason()
            .is_some_and(|s| s.contains("Breakpoint { imm8: 0 }")),
        "{}",
        b.debug_summary()
    );
}

#[test]
fn irq_button_services_each_falling_edge() {
    let Some(mut b) = boot(|f| &f.irq_button) else {
        return;
    };
    run(&mut b, 20_000);
    assert_eq!(b.sys_clk_hz(), 80_000_000);
    for _ in 0..2 {
        b.set_button("B1", true).unwrap();
        let mut entered = false;
        for _ in 0..300 {
            assert!(b.step_one(), "{}", b.debug_summary());
            entered |= b.soc().cpu().xpsr() & 511 == 16 + 40;
        }
        assert!(entered);
        assert_eq!(
            b.soc_mut().cpu_read32(EXTI_BASE + 20).unwrap() & (1 << 13),
            0
        );
        b.set_button("B1", false).unwrap();
        for _ in 0..100 {
            assert!(b.step_one());
            assert_eq!(b.soc().cpu().xpsr() & 511, 0);
        }
    }
}

#[test]
fn serial_and_pll_config_loopback() {
    for tx in [2, 9] {
        let Some(mut b) = boot(|f| if tx == 2 { &f.serial } else { &f.pll_config }) else {
            return;
        };
        run(&mut b, 180_000);
        assert_eq!(b.sys_clk_hz(), 80_000_000);
        let frames = b.take_tx_on_pin(PortId::A, tx);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].data, u16::from(b'X'));
        // TE emits an idle frame before X. BRR truncates 80 MHz / 9600.
        let frame = 83_330;
        assert!((2 * frame..2 * frame + 10_000).contains(&frames[0].end.0));
        assert!(b.push_rx_on_pin(PortId::A, tx + 1, frames[0].data));
        run(&mut b, 180_000 + frame - 1);
        breakpoint(&mut b, 180_000 + frame + 100);
    }
}

#[test]
fn circular_dma_receives_before_nonblocking_read() {
    let Some(mut b) = boot(|f| &f.serial_dma_us2) else {
        return;
    };
    const CH6: u32 = DMA1_BASE + 8 + 5 * 20;
    while b.soc_mut().cpu_read32(CH6).unwrap() & 1 == 0 {
        assert!(
            b.current_tick().0 < 20_000 && b.step_one(),
            "{}",
            b.debug_summary()
        );
    }
    assert_ne!(b.soc_mut().cpu_read32(CH6).unwrap() & 32, 0);
    let buf = b.soc_mut().cpu_read32(CH6 + 12).unwrap();
    // The single nonblocking read reaches BKPT before one wire frame can finish.
    b.push_uart_rx(0, b'X');
    breakpoint(&mut b, 21_000);
    assert_eq!(b.soc_mut().cpu_read32(CH6 + 4), Ok(7));
    assert_eq!(b.soc().peek(buf, 1), Some(u32::from(b'X')));
}

#[test]
fn tim2_only_channel_four_is_enabled() {
    let Some(mut b) = boot(|f| &f.pwm) else {
        return;
    };
    run(&mut b, 425_000);
    assert_eq!(b.sys_clk_hz(), 4_000_000);
    assert_eq!(b.soc_mut().cpu_read32(TIM2_BASE + 0x20), Ok(1 << 12));
    let mut edges = vec![];
    let mut prev = b.gpio_pad_levels().unwrap() & 8;
    for t in 425_001..440_000 {
        run(&mut b, t);
        let pins = b.gpio_pad_levels().unwrap() & 15;
        assert_eq!(pins & 7, 0);
        if pins != prev {
            edges.push((t, pins));
            prev = pins;
        }
    }
    // ARR is inclusive. The second duty is ARR / 11 * 10.
    assert!(edges.len() >= 6, "{edges:?}");
    for pair in edges.windows(2) {
        assert_eq!(
            pair[1].0 - pair[0].0,
            if pair[0].1 == 8 { 3630 } else { 371 }
        );
    }
}

#[test]
fn pwm_step_prefix_matches_batch() {
    let Some(mut stepped) = boot(|f| &f.pwm) else {
        return;
    };
    let Some(mut batch) = boot(|f| &f.pwm) else {
        return;
    };
    // The prefix ends inside the first SysTick delay, after a skipped CSR poll.
    for _ in 0..558 {
        assert!(stepped.step_one(), "{}", stepped.debug_summary());
    }
    batch.run_until(stepped.current_tick());
    assert!(batch.soc().poll_ff_ticks() > 0);
    assert!(
        stepped.save_state().unwrap() == batch.save_state().unwrap(),
        "tick {:?}",
        stepped.current_tick()
    );
}

#[test]
fn adc_pc0_reports_host_voltage() {
    use mimop::rtt_poller::{RttPoller, RttPollerConfig};
    let Some(mut b) = boot(|f| &f.adc) else {
        return;
    };
    b.set_adc_voltage(1, 1.65).unwrap();
    run(&mut b, 100_000);
    let range = b.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let (bytes, _) = poller.poll(b.rtt_capability().unwrap().memory).unwrap();
    let log = String::from_utf8(bytes).unwrap();
    assert!(log.contains("Value: 2048"), "{log}");
}

#[test]
fn bus_spi_write() {
    let Some(mut b) = boot(|f| &f.spi_write) else {
        return;
    };
    b.attach_spi_component(Spi1, SpiComponent::register_file(), None);
    let saved = b.save_state().unwrap();
    breakpoint(&mut b, 50_000);
    let mut reference = Board::new();
    reference.restore_state(&saved).unwrap();
    while reference.current_tick() < b.current_tick() && !reference.is_halted() {
        reference.step_one();
    }
    assert_eq!(reference.snapshot(), b.snapshot());
    let SpiComponent::RegisterFile { command, regs } = &b.spi_port(Spi1).components()[0].model
    else {
        panic!()
    };
    assert_eq!(*command, Some((0x3e, false)));
    assert_eq!(&regs.as_flattened()[60..62], &[60, 60]);
}

#[test]
fn bus_spi_dma_rxtx() {
    let Some(mut b) = boot(|f| &f.spi_dma_rxtx) else {
        return;
    };
    b.attach_spi_component(Spi1, SpiComponent::Loopback, None);
    let text = mimop_testkit::firmware::replay_rtt_text(&mut b, 100_000);
    assert!(
        text.contains("buf pre: 0x[f0, aa, 0, ff, f]\nbuf post: 0x[f0, aa, 0, ff, f]"),
        "{text}"
    );
}

// RM0351 SPI functional description. Each frame shifts the previously loaded byte.
#[test]
fn hal_spi_slave_echo() {
    let Some(mut b) = boot(|f| &f.spi_slave) else {
        return;
    };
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

// RM0351 §40 and DS10198 AF8. UART4 uses PA0, independently of the VCP.
#[test]
fn hal_uart4_tx() {
    let Some(mut b) = boot(|fw| &fw.uart4) else {
        return;
    };
    run(&mut b, 100_000);
    let frames = b.take_tx_on_pin(PortId::A, 0);
    assert_eq!(frames.iter().map(|f| f.data).collect::<Vec<_>>(), [0x55]);
}
