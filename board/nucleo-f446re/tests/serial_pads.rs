use mimop::{board_io::BoardSignals, bus::BusAccessor, time::Tick};
use mimop_nucleo_f446re::NucleoF446re;

// RM0390 table 148. PA2 and PA4 carry USART2 TX and CK.
#[test]
fn synchronous_outputs() {
    const U: u32 = 0x40004400;
    let mut board = NucleoF446re::new();
    for (a, v) in [
        (0x40023830, 1),
        (0x40023840, 1 << 17),
        (0x40020000, 0x220),
        (0x40020020, 0x70700),
        (U + 8, 32),
        (U + 16, 0x900),
        (U + 12, 0x2008),
        (U + 4, 0xa5),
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

// RM0390 §25, table 148 and DS10693 table 10. PC10/11 select
// USART3 or UART4 by AF, while UART5 RX is on PD2.
#[test]
fn additional_apb1_ports() {
    use mimop_stm32f4::gpio::PortId;
    for (index, tx, rx, af) in [
        (3, 26, 37, 7),
        (3, 42, 43, 7),
        (4, 0, 1, 8),
        (4, 42, 43, 8),
        (5, 44, 50, 8),
    ] {
        let mut board = NucleoF446re::new();
        let b = board.soc_mut().bus_mut();
        let base = 0x40003c00 + index * 1024;
        b.write32(&(), 0x40023830, 15).unwrap();
        b.write32(&(), 0x40023840, 1 << (15 + index)).unwrap();
        for pad in [tx, rx] {
            let g = 0x40020000 + (pad / 16) * 1024;
            let mode = b.read32(&(), g).unwrap();
            b.write32(
                &(),
                g,
                mode & !(3 << (2 * (pad % 16))) | 2 << (2 * (pad % 16)),
            )
            .unwrap();
            let reg = g + 32 + 4 * ((pad % 16) / 8);
            let old = b.read32(&(), reg).unwrap();
            b.write32(&(), reg, old | af << (4 * (pad % 8))).unwrap();
        }
        for (off, v) in [(8, 32), (20, 192), (12, 0x202c), (4, 0x5a)] {
            b.write32(&(), base + off, v).unwrap();
        }
        b.set_now(Tick(321));
        assert_eq!(board.gpio_output_state().output_enable & (1 << tx), 1 << tx);
        assert_eq!(board.gpio_pad_levels().unwrap() & (1 << tx), 0);
        let b = board.soc_mut().bus_mut();
        for bit in 0..10 {
            b.set_now(Tick(330 + 32 * bit));
            b.gpio_mut(PortId::ALL[(rx / 16) as usize])
                .set_external((rx % 16) as usize, Some((0x34a >> bit) & 1 != 0));
        }
        b.set_now(Tick(660));
        assert_eq!(b.read32(&(), base).unwrap() & 0x2f, 32);
        assert_eq!(b.read32(&(), base + 4).unwrap(), 0xa5);
        assert_eq!(
            b.take_tx_on_pin(PortId::ALL[(tx / 16) as usize], (tx % 16) as usize)[0].data,
            0x5a
        );
    }
}
