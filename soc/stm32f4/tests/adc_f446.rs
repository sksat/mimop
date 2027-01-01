//! RM0390 §§13.3.2, 13.13.15 and DS10693 LQFP64 pin definitions.
use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::f446::Stm32f446Bus as Bus;
const A: u32 = 0x40012000;
const R: u32 = 0x40023800;
fn w(b: &mut Bus, a: u32, v: u32) {
    <Bus as BusAccessor<()>>::write32(b, &(), a, v).unwrap();
}
fn r(b: &mut Bus, a: u32) -> u32 {
    <Bus as BusAccessor<()>>::read32(b, &(), a).unwrap()
}
#[test]
fn independent_converters_share_only_bonded_pads_and_reset() {
    let mut b = Bus::new(None);
    b.set_analog_input(0, Some(1650));
    b.set_analog_input(4, Some(3300));
    w(&mut b, R + 0x44, 7 << 8);
    for i in 1..=2 {
        let base = A + 256 * i;
        w(&mut b, base + 0x34, 4);
        w(&mut b, base + 8, 1);
        w(&mut b, base + 8, 1 | 1 << 30);
    }
    b.set_now(Tick(29));
    assert_eq!(r(&mut b, A + 0x300) & 0x20200, 0);
    b.set_now(Tick(30));
    assert_eq!(r(&mut b, A + 0x300) & 0x20200, 0x20200);
    assert_eq!(r(&mut b, A + 0x14c), 4095);
    assert_eq!(r(&mut b, A + 0x24c), 0);
    w(&mut b, A + 0x234, 0);
    w(&mut b, A + 0x208, 1 | 1 << 30);
    b.set_now(Tick(60));
    assert_eq!(r(&mut b, A + 0x24c), 2048);
    w(&mut b, R + 0x24, 1 << 8);
    w(&mut b, R + 0x24, 0);
    assert_eq!(r(&mut b, A + 0x208), 0);
}

// RM0390 §§13.9, 13.13.17. DELAY=0 is five ADCCLK periods.
#[test]
fn multimode_rank_order_and_interleaving() {
    for mode in [6, 7, 22, 23] {
        let mut b = Bus::new(None);
        w(&mut b, R + 0x44, 7 << 8);
        for i in 0..3 {
            b.set_analog_input(i, Some(660 * (u32::from(i) + 1)));
            w(&mut b, A + 256 * u32::from(i) + 52, u32::from(i));
            w(&mut b, A + 256 * u32::from(i) + 8, 1);
        }
        w(&mut b, A + 0x304, mode);
        w(&mut b, A + 8, 1 | 1 << 30);
        b.set_now(Tick(30));
        assert_eq!(r(&mut b, A + 76), 819);
        if mode & 15 == 7 {
            assert_eq!(r(&mut b, A + 0x14c), 0);
            b.set_now(Tick(40));
            assert_eq!(r(&mut b, A + 0x24c), 0);
        }
        assert_eq!(r(&mut b, A + 0x308), 819 | (1638 << 16));
        b.set_now(Tick(50));
        assert_eq!(r(&mut b, A + 0x24c), if mode > 16 { 2457 } else { 0 });
    }
}

// RM0390 §13.9: after an overrun the requests stop, and the data that waited stay valid.
#[test]
fn common_dma_overrun_keeps_valid_data() {
    let mut b = Bus::new(None);
    w(&mut b, R + 0x44, 3 << 8);
    for i in 0..2 {
        b.set_analog_input(i, Some(660 * (u32::from(i) + 1)));
        w(&mut b, A + 256 * u32::from(i) + 52, u32::from(i));
        w(&mut b, A + 256 * u32::from(i) + 8, 3);
    }
    w(&mut b, A + 0x304, 6 | 2 << 14 | 1 << 13);
    w(&mut b, A + 8, 3 | 1 << 30);
    for end in 1..=4 {
        assert_eq!(r(&mut b, A + 0x300) & 0x2020, 0);
        b.set_now(Tick(30 * end));
    }
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(r(&mut b, A + 0x300) & 0x2020, 0x2000);
    b.set_now(Tick(300));
    for _ in 0..3 {
        assert_eq!(r(&mut b, A + 0x308), 819 | (1638 << 16));
    }
    // The lost result of ADC2 also locks the trigger of ADC1, here TIM2 TRGO.
    w(&mut b, R + 0x40, 1);
    w(&mut b, A + 8, 1 | 1 << 28 | 6 << 24);
    b.set_now(Tick(310));
    for cleared in [false, true] {
        if cleared {
            w(&mut b, A + 0x100, 0);
        }
        w(&mut b, A, 0);
        w(&mut b, 0x4000_0014, 1);
        assert_eq!(r(&mut b, A) & 16 != 0, cleared);
    }
    b.set_now(Tick(340));
    assert_eq!(r(&mut b, A + 0x308), 819 | (1638 << 16));
    b.set_analog_input(0, Some(3300));
    w(&mut b, A + 8, 1 | 1 << 30);
    b.set_now(Tick(370));
    assert_eq!(r(&mut b, A + 0x308), 4095 | (1638 << 16));
}

// RM0390 §14. Dual holding registers share storage. SWTRIG transfers in one PCLK.
#[test]
fn dual_dac_software_and_direct_timing() {
    let mut b = Bus::new(None);
    const D: u32 = 0x40007400;
    w(&mut b, R + 0x40, 1 << 29);
    w(&mut b, D, 61 | 1 << 16);
    w(&mut b, D + 32, 0x4560123);
    assert_eq!(r(&mut b, D + 8), 0x123);
    assert_eq!(r(&mut b, D + 48), 0);
    b.set_now(Tick(1));
    assert_eq!(r(&mut b, D + 48), 0x456);
    w(&mut b, D + 4, 1);
    assert_eq!(r(&mut b, D + 44), 0);
    b.set_now(Tick(2));
    assert_eq!(r(&mut b, D + 44), 0x123);
}
