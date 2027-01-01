use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f103::{
    bus::Stm32f103Bus,
    gpio::{PinDrive::*, PortId::*},
    memory_map::*,
};
fn bus() -> Stm32f103Bus {
    let mut b = Stm32f103Bus::new(None);
    b.write32(&(), RCC_BASE + 24, 0x407d).unwrap();
    b
}

#[test]
fn apb_edges_and_bonding() {
    let mut b = bus();
    b.set_pad_edge_recording(true);
    b.write8(&(), GPIOA_BASE + 1, 0x11).unwrap();
    b.write16(&(), GPIOA_BASE + 16, 4).unwrap();
    assert_eq!(b.read16(&(), GPIOA_BASE).unwrap(), 0x1111);
    assert_eq!(b.read8(&(), GPIOA_BASE + 8).unwrap(), 4);
    assert_eq!(b.take_pad_edges()[0].pin, 2);
    for (p, mask) in [(C, 0xe000), (D, 3), (E, 0)] {
        for pin in 0..16 {
            b.gpio_mut(p).set_external(pin, Some(true));
        }
        assert_eq!(b.gpio(p).pad_levels(), mask);
    }
    b.write8(&(), GPIOA_BASE, 12).unwrap();
    assert!(b.take_unsupported().unwrap().contains("GPIO"));
}

#[test]
fn swj_ownership_and_write_only_rmw() {
    let mut b = bus();
    b.write32(&(), GPIOA_BASE + 4, 0x11111111).unwrap();
    b.write32(&(), GPIOB_BASE, 0x11111111).unwrap();
    for (mode, expected) in [
        (0, [PullUp, PullDown, PullUp, Undriven, PullUp]),
        (1, [PullUp, PullDown, PullUp, Undriven, Low]),
        (2, [PullUp, PullDown, Low, Low, Low]),
        (4, [Low; 5]),
    ] {
        b.write32(&(), AFIO_BASE + 4, mode << 24 | 4).unwrap();
        let a = b.gpio(A).drive();
        let d = b.gpio(B).drive();
        assert_eq!([a[13], a[14], a[15], d[3], d[4]], expected);
    }
    let value = b.read32(&(), AFIO_BASE + 4).unwrap();
    assert_eq!(value, 4);
    b.write32(&(), AFIO_BASE + 4, value | 8).unwrap();
    assert_eq!(b.gpio(A).drive()[13], PullUp);
}

#[test]
fn remap_moves_both_signals() {
    let mut b = bus();
    for (addr, v) in [
        (GPIOA_BASE + 4, 0x44444494),
        (GPIOB_BASE, 0x49444444),
        (USART1_BASE + 8, 16),
        (USART1_BASE + 12, 0x200c),
    ] {
        b.write32(&(), addr, v).unwrap();
    }
    for (i, p, tx, other, rx) in [(0, A, 9, B, 7), (1, B, 6, A, 10)] {
        b.write32(&(), AFIO_BASE + 4, i * 4).unwrap();
        assert_eq!(b.gpio(p).drive()[tx], High);
        assert_eq!(b.gpio(other).drive()[rx - 1], Undriven);
        assert!(!b.inject_rx_on_pin(other, rx, 1, Tick(320 * i as u64)));
        assert!(b.inject_rx_on_pin(p, tx + 1, 23, Tick(320 * i as u64)));
        assert_eq!(b.read32(&(), USART1_BASE + 4).unwrap(), 23);
        b.write32(&(), USART1_BASE + 4, 42).unwrap();
        b.set_now(Tick(320 * (i as u64 + 1)));
        assert_eq!(b.take_tx_on_pin(p, tx)[0].data, 42);
    }
}

#[test]
fn illegal_muxes_and_pa8_clock_contention() {
    let mut b = bus();
    for v in [3 << 24, 5 << 24, 6 << 24, 2 << 4] {
        b.write32(&(), AFIO_BASE + 4, v).unwrap();
        assert!(b.take_unsupported().unwrap().contains("AFIO"));
    }
    b.write32(&(), AFIO_BASE + 4, 0).unwrap();
    for (addr, v) in [
        (GPIOA_BASE + 4, 9),
        (USART1_BASE + 12, 0x2008),
        (USART1_BASE + 16, 1 << 11),
        (RCC_BASE + 4, 4 << 24),
    ] {
        b.write32(&(), addr, v).unwrap();
    }
    let reason = b.take_unsupported().unwrap();
    assert!(reason.contains("MCO") && reason.contains("USART1"));
}

#[test]
fn eventout_conflict_follows_remap() {
    let mut b = bus();
    b.write32(&(), GPIOB_BASE, 0x49444444).unwrap();
    b.write32(&(), USART1_BASE + 12, 0x2008).unwrap();
    b.write32(&(), AFIO_BASE, 0x96).unwrap();
    assert!(b.take_unsupported().is_none());
    b.write32(&(), AFIO_BASE + 4, 4).unwrap();
    let reason = b.take_unsupported().unwrap();
    assert!(reason.contains("EVENTOUT") && reason.contains("USART1"));
}

#[test]
fn partial_swj_write_preserves_other_effective_bits() {
    use mimop_stm32f103::afio::{Afio, reg::MAPR};
    let mut afio = Afio::new();
    afio.write(MAPR, 2 << 24, !0);
    assert!(afio.write(MAPR, 1 << 24, 1 << 24).is_some());
    assert_eq!(afio.swj_cfg(), 2);
    assert_eq!(afio.read(MAPR), 0);
}

#[test]
fn medium_density_mapr2_is_raz_wi() {
    let mut b = bus();
    b.write32(&(), AFIO_BASE + 0x1c, !0).unwrap();
    assert_eq!(b.read32(&(), AFIO_BASE + 0x1c), Ok(0));
}

#[test]
fn partial_access_aborts_gpio_lock() {
    let mut b = bus();
    let lock = GPIOA_BASE + 0x18;
    b.write32(&(), lock, 0x10001).unwrap();
    b.write16(&(), lock, 1).unwrap();
    b.write32(&(), lock, 0x10001).unwrap();
    assert_eq!(b.read8(&(), lock), Ok(0));
    assert_eq!(b.read32(&(), lock), Ok(0));
}

#[test]
fn swj_no_op_preserves_debug_pads_while_remapping_tim2() {
    let mut b = bus();
    let mapr = AFIO_BASE + 4;
    for mode in [0, 1, 2, 4] {
        b.write32(&(), mapr, mode << 24).unwrap();
        let before = b.gpio(A).drive()[13..].to_vec();
        b.write32(&(), mapr, 7 << 24 | 3 << 8).unwrap();
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(b.afio().swj_cfg(), mode as u8);
        assert_eq!(b.read32(&(), mapr), Ok(3 << 8));
        assert_eq!(b.gpio(A).drive()[13..], before);
    }
}

// RM0008 §3.1: the APB bridge turns a byte read into a word read, so it
// completes the lock sequence of §9.2.7.
#[test]
fn byte_read_completes_the_lock_sequence() {
    let mut b = bus();
    for value in [0x1_0001, 1, 0x1_0001] {
        b.write32(&(), GPIOA_BASE + 0x18, value).unwrap();
    }
    assert_eq!(b.read8(&(), GPIOA_BASE + 0x18).unwrap(), 1);
    assert_eq!(b.read32(&(), GPIOA_BASE + 0x18).unwrap(), 0x1_0001);
}
