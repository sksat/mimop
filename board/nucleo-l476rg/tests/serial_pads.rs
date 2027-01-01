use mimop::{board_io::BoardSignals, bus::BusAccessor, time::Tick};
use mimop_nucleo_l476rg::NucleoL476rg;

// RM0351 §40, DS10198. PA2 and PA4 carry USART2 TX and CK.
#[test]
fn synchronous_outputs() {
    const U: u32 = 0x40004400;
    let mut board = NucleoL476rg::new();
    for (a, v) in [
        (0x4002104c, 1),
        (0x40021058, 1 << 17),
        (0x48000000, 0x220),
        (0x48000020, 0x70700),
        (U + 12, 32),
        (U + 4, 0x900),
        (U, 9),
        (U + 40, 0xa5),
    ] {
        board.soc_mut().bus_mut().write32(&(), a, v).unwrap();
    }
    for (tick, levels) in [(320, 0), (352, 4), (368, 20), (384, 0), (640, 4)] {
        board.soc_mut().bus_mut().set_now(Tick(tick));
        let out = board.gpio_output_state();
        assert_eq!(out.output_enable & 20, 20);
        assert_eq!(out.output & 20, levels, "tick {tick}");
        assert_eq!(board.gpio_pad_levels().unwrap() & 20, levels);
    }
}

// RM0351 §11 DMA2 CSELR, §40 table 251, DS10198 alternate functions.
// UART5 spans PC12 and PD2 on the LQFP64 package.
#[test]
fn apb1_uart_pins_and_requests() {
    use mimop_stm32l476::{
        dma_map::{Request, request},
        gpio::PortId,
        nvic::irq,
        usart::UsartId,
    };
    for (i, tx, rx, tx_ch, rx_ch) in [(4, 0, 1, 3, 5), (4, 42, 43, 3, 5), (5, 44, 50, 1, 2)] {
        let mut board = NucleoL476rg::new();
        let b = board.soc_mut().bus_mut();
        let base = 0x40003c00 + i * 1024;
        b.write32(&(), 0x4002104c, 13).unwrap();
        b.write32(&(), 0x40021058, 1 << (15 + i)).unwrap();
        for pad in [tx, rx] {
            let g = 0x48000000 + (pad / 16) * 1024;
            let mode = b.read32(&(), g).unwrap();
            b.write32(
                &(),
                g,
                mode & !(3 << (2 * (pad % 16))) | 2 << (2 * (pad % 16)),
            )
            .unwrap();
            let af = g + 32 + 4 * ((pad % 16) / 8);
            let old = b.read32(&(), af).unwrap();
            b.write32(&(), af, old | 8 << (4 * (pad % 8))).unwrap();
        }
        for (off, v) in [(12, 32), (8, 192), (0, 45), (40, 0x5a)] {
            b.write32(&(), base + off, v).unwrap();
        }
        let id = UsartId::ALL[i as usize];
        assert_eq!(irq::USART[id.index()], i as usize + 48);
        assert_eq!(request(1, tx_ch - 1, 2), Some(Request::Tx(id)));
        assert_eq!(request(1, rx_ch - 1, 2), Some(Request::Rx(id)));
        b.set_now(Tick(321));
        assert!(b.usart(id).tx_dma_request());
        assert_eq!(board.gpio_output_state().output_enable & (1 << tx), 1 << tx);
        assert_eq!(board.gpio_pad_levels().unwrap() & (1 << tx), 0);
        let b = board.soc_mut().bus_mut();
        for bit in 0..10 {
            b.set_now(Tick(330 + 32 * bit));
            b.set_external(
                PortId::ALL[(rx / 16) as usize],
                (rx % 16) as usize,
                Some((0x34a >> bit) & 1 != 0),
            );
        }
        b.set_now(Tick(660));
        assert!(b.usart(id).irq_line() && b.usart(id).rx_dma_request());
        assert_eq!(b.read32(&(), base + 36).unwrap(), 0xa5);
        assert_eq!(
            b.take_tx_on_pin(PortId::ALL[(tx / 16) as usize], (tx % 16) as usize)[0].data,
            0x5a
        );
    }
}
