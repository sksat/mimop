use essiun_stm32f411::gpio::reg;
use essiun_stm32f411::gpio::{GpioPort, PinDrive, PortId};
#[test]
fn resolution_and_open_drain() {
    let mut g = GpioPort::new(PortId::C);
    g.write(reg::MODER, 1, !0);
    g.write(reg::ODR, 1, !0);
    assert_eq!(g.drive()[0], PinDrive::High);
    g.write(reg::OTYPER, 1, !0);
    assert_eq!(g.drive()[0], PinDrive::Undriven);
    g.set_external(0, Some(true));
    assert_eq!(g.pad_levels() & 1, 1);
    g.set_external(0, Some(false));
    assert_eq!(g.pad_levels() & 1, 0);
    g.write(reg::MODER, 3, !0);
    assert_eq!(g.pad_levels() & 1, 0)
}
#[test]
fn lock_freezes_config_not_output() {
    let mut g = GpioPort::new(PortId::C);
    for v in [0x10001, 1, 0x10001] {
        g.write(reg::LCKR, v, !0)
    }
    assert_ne!(g.read(reg::LCKR) & 0x10000, 0);
    g.write(reg::MODER, 1, !0);
    assert_eq!(g.read(reg::MODER) & 3, 0);
    g.write(reg::BSRR, 1, !0);
    assert_eq!(g.read(reg::ODR) & 1, 1)
}
#[test]
fn interrupted_lock_and_byte_lanes() {
    let mut g = GpioPort::new(PortId::C);
    g.write(reg::LCKR, 0x10001, !0);
    g.write(reg::LCKR, 1, 0xffff);
    g.write(reg::LCKR, 1, !0);
    g.write(reg::LCKR, 0x10001, !0);
    assert_eq!(g.read(reg::LCKR) & 0x10000, 0);
    g.write(reg::BSRR, 1 << 0, 0xff);
    g.write(reg::BSRR, 1 << 16, 0xff);
    assert_eq!(g.read(reg::ODR) & 1, 1)
}

#[test]
fn pad_resolution_covers_modes_pulls_and_af() {
    let mut g = GpioPort::new(PortId::C);
    g.write(
        0,
        (1 << 6) | (1 << 8) | (2 << 10) | (2 << 12) | (3 << 14),
        !0,
    );
    g.write(reg::OTYPER, (1 << 4) | (1 << 6), !0);
    g.write(reg::PUPDR, (1 << 2) | (1 << 4) | (1 << 12), !0);
    g.write(reg::ODR, (1 << 3) | (1 << 4), !0);
    g.set_external(2, Some(false));
    g.set_external(4, Some(true));
    g.set_external(7, Some(true));
    g.set_af_output(5, Some(false));
    assert_eq!(g.pad_levels() & 0xff, 0x5a);
    assert_eq!(g.drive()[3], PinDrive::High);
    assert_eq!(g.drive()[4], PinDrive::Undriven);
    assert_eq!(g.drive()[5], PinDrive::Low);
    assert_eq!(g.drive()[6], PinDrive::PullUp);
    assert_eq!(g.drive()[7], PinDrive::Undriven);
}

#[test]
fn lock_requires_matching_full_width_sequence() {
    for abort in 0..4 {
        let mut g = GpioPort::new(PortId::C);
        g.write(reg::LCKR, 0x10001, !0);
        match abort {
            0 => g.write(reg::LCKR, 2, !0),
            1 => g.write(reg::LCKR, 0x10001, !0),
            2 => {
                g.read(reg::LCKR);
            }
            _ => g.write(reg::LCKR, 1, 0xffff),
        }
        g.write(reg::LCKR, 1, !0);
        g.write(reg::LCKR, 0x10001, !0);
        assert_eq!(g.read(reg::LCKR) & 0x10000, 0, "abort path {abort}");
    }
}

#[test]
fn lock_merges_unlocked_pins_across_config_registers() {
    let mut g = GpioPort::new(PortId::C);
    for v in [0x10001, 1, 0x10001] {
        g.write(reg::LCKR, v, !0);
    }
    g.read(reg::LCKR);
    for (offset, value, locked, unlocked) in [
        (0, 0b0101, 0b11, 0b1100),
        (4, 0b11, 1, 2),
        (8, 0b0101, 0b11, 0b1100),
        (12, 0b0101, 0b11, 0b1100),
        (0x20, 0xff, 0xf, 0xf0),
    ] {
        g.write(offset, value, !0);
        assert_eq!(g.read(offset) & locked, 0);
        assert_eq!(g.read(offset) & unlocked, value & unlocked);
    }
}

#[test]
fn gpioh_only_has_ph0_and_ph1_pads() {
    let mut h = GpioPort::new(PortId::H);
    h.write(reg::MODER, !0, !0);
    assert_eq!(h.read(reg::MODER), !0);
    h.write(reg::MODER, 0x5555_5555, !0);
    h.write(reg::ODR, !0, !0);
    h.set_external(2, Some(true));
    h.set_af_output(3, Some(true));
    assert_eq!(h.read(reg::IDR), 3);
    assert_eq!(h.pad_levels(), 3);
    assert!(h.drive()[2..].iter().all(|d| *d == PinDrive::Undriven));
}
