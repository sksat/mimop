mod common;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32f103::gpio::PortId;

const R: u32 = 0x40021000;
const T: u32 = 0x40002800;
const B: u32 = 0x40006c00;
const E: u32 = 0x40010400;

#[test]
fn split_counter_wrap_and_alarm_replay() {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (R + 28, 3 << 27),
        (0x40007000, 256),
        (R + 36, 1),
        (R + 32, 0x8200),
        (E, 1 << 17),
        (E + 12, 1 << 17),
        (T + 4, 16),
        (T, 7),
        (T + 12, 3),
        (T + 24, 65535),
        (T + 28, 65534),
        (T + 4, 0),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert_eq!(s.cpu_read32(T + 4).unwrap() & 32, 0);
    s.run_until(Tick(601));
    assert_eq!(s.cpu_read32(T + 4).unwrap() & 40, 40);
    let mut b = common::program(&[0xe7fe]);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(2201));
    for _ in 601..2201 {
        assert!(b.step_one());
    }
    for m in [&mut s, &mut b] {
        assert_eq!(m.cpu_read32(T + 24), Ok(0));
        assert_eq!(m.cpu_read32(T + 28), Ok(0));
        assert_eq!(m.cpu_read32(T + 4).unwrap() & 7, 7);
        assert_eq!(m.cpu_read32(E + 20), Ok(1 << 17));
        assert_eq!(m.cpu_read32(0xe000e200).unwrap() & 8, 8);
    }
}
#[test]
fn backup_protection_tamper_and_reset() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(R + 28, 3 << 27).unwrap();
    s.cpu_write32(B + 4, 1).unwrap();
    assert_eq!(s.cpu_read32(B + 4), Ok(0));
    s.bus_mut()
        .gpio_mut(PortId::C)
        .set_external(13, Some(false));
    for (a, v) in [
        (0x40007000, 256),
        (B + 40, 0x12345678),
        (B + 52, 4),
        (B + 48, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert_eq!(s.cpu_read32(B + 40), Ok(0x5678));
    s.bus_mut().gpio_mut(PortId::C).set_external(13, Some(true));
    assert_eq!(s.cpu_read32(B + 40), Ok(0));
    assert_eq!(s.cpu_read32(B + 52), Ok(0x304));
    s.cpu_write32(B + 52, 7).unwrap();
    assert_eq!(s.cpu_read32(B + 52), Ok(4));
    s.cpu_write32(B + 48, 0).unwrap();
    s.cpu_write32(B + 4, 42).unwrap();
    s.cpu_write32(R + 32, 65536).unwrap();
    assert_eq!(s.cpu_read32(B + 4), Ok(0));
}

#[test]
fn standby_alarm_needs_no_nvic() {
    let mut s = common::program(&[0xbf30, 0xe7fe]);
    for (a, v) in [
        (0xe000ed10, 4),
        (R + 28, 3 << 27),
        (0x40007000, 258),
        (R + 36, 1),
        (R + 32, 0x8200),
        (B + 4, 42),
        (T + 4, 16),
        (T, 2),
        (T + 12, 3),
        (T + 32, 0),
        (T + 36, 2),
        (T + 4, 0),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(601));
    assert!(s.is_sleeping());
    let mut replay = s.fork().unwrap();
    s.run_until(Tick(2201));
    for _ in 601..2201 {
        assert!(replay.step_one());
    }
    for m in [&mut s, &mut replay] {
        m.cpu_write32(R + 28, 3 << 27).unwrap();
        assert_eq!(m.cpu_read32(B + 4), Ok(42));
        assert_eq!(m.cpu_read32(0x40007004), Ok(3));
    }
}
