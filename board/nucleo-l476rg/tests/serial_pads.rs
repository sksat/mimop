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
