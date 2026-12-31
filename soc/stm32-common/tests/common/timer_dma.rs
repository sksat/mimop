use super::*;
use mimop::{state::SaveState, time::Tick};

const T: u32 = 0x4000_0000;
const CCR: u32 = T + 52;

#[test]
fn update_table_with_sticky_uif() {
    let mut s = setup(false, CCR);
    s.cpu_write32(T + 12, 256).unwrap();
    s.cpu_write32(T, 1).unwrap();
    for (i, value) in [3, 1, 2].into_iter().enumerate() {
        let tick = (i as u64 + 1) * 4;
        s.run_until(Tick(tick - 1));
        assert_eq!(s.cpu_read32(UP + 4), Ok(3 - i as u32));
        s.run_until(Tick(tick));
        assert_eq!(s.cpu_read32(CCR), Ok(value));
        assert_eq!(s.cpu_read32(UP + 4), Ok(2 - i as u32));
    }
    assert_ne!(s.cpu_read32(STATUS).unwrap() & TC, 0);
    assert_ne!(s.cpu_read32(0xe000_e200).unwrap() & (1 << IRQ), 0);
}

#[test]
fn software_update_survives_restore_then_expires() {
    let mut s = setup(false, CCR);
    s.cpu_write32(T + 12, 256).unwrap();
    s.cpu_write32(T + 20, 1).unwrap();
    s.run_until(Tick(2));
    assert_eq!(s.cpu_read32(UP + 4), Ok(2));
    s.cpu_write32(T + 20, 1).unwrap();
    let mut b = System::new(None);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(b.cpu_read32(UP + 4), Ok(2));
    for _ in 2..8 {
        assert!(s.step_one());
    }
    b.run_until(Tick(8));
    assert_eq!(s.cpu_read32(UP + 4), Ok(1));
    assert_eq!(b.cpu_read32(UP + 4), Ok(1));
    assert!(s.save_state().unwrap() == b.save_state().unwrap());
}

#[test]
fn compare_moves_to_update() {
    let mut s = setup(true, CCR);
    s.cpu_write32(CCR, 2).unwrap();
    s.cpu_write32(T + 4, 8).unwrap();
    s.cpu_write32(T + 12, 512).unwrap();
    s.cpu_write32(T, 1).unwrap();
    s.run_until(Tick(3));
    assert_eq!(s.cpu_read32(CC + 4), Ok(3));
    s.run_until(Tick(4));
    assert_eq!(s.cpu_read32(CC + 4), Ok(2));
}

#[test]
fn pa0_edges_capture_counts() {
    let mut s = setup(true, CCR);
    for (a, v) in [
        (T + 44, 99),
        (T + 24, 1),
        (T + 32, 1),
        (T + 12, 512),
        (T, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for tick in [17, 42] {
        s.run_until(Tick(tick));
        s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
        s.run_until(Tick(tick + 1));
        s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(false));
    }
    assert_eq!(s.cpu_read32(MEM), Ok(17));
    assert_eq!(s.cpu_read32(MEM + 4), Ok(42));
}

#[test]
fn burst_writes_three_successive_compare_registers() {
    // RM0383 §§13.4.17–18. DBA counts register slots and DBL encodes length minus one.
    let mut s = setup(false, T + 0x4c);
    s.cpu_write32(T + 0x48, 13 | (2 << 8)).unwrap();
    s.cpu_write32(T + 12, 256).unwrap();
    s.cpu_write32(T + 20, 1).unwrap();
    s.run_until(Tick(4));
    assert_eq!(s.cpu_read32(UP + 4), Ok(0));
    for (i, v) in [3, 1, 2].into_iter().enumerate() {
        assert_eq!(s.cpu_read32(CCR + 4 * i as u32), Ok(v));
    }
}

#[test]
fn output_compare_repeats_before_wrap() {
    let mut s = setup(true, CCR);
    s.cpu_write32(CCR, 2).unwrap();
    s.cpu_write32(T + 12, 1 << 9).unwrap();
    s.cpu_write32(T, 1).unwrap();
    for (i, tick) in [2, 6, 10].into_iter().enumerate() {
        s.run_until(Tick(tick - 1));
        assert_eq!(s.cpu_read32(CC + 4), Ok(3 - i as u32));
        s.run_until(Tick(tick));
        assert_eq!(s.cpu_read32(CC + 4), Ok(2 - i as u32));
        assert_eq!(s.cpu_read32(MEM + 4 * i as u32), Ok(2));
    }
}

#[test]
fn unrouted_update_expires_with_uif_still_set() {
    let mut s = setup(true, CCR);
    s.cpu_write32(T + 12, 256).unwrap();
    s.cpu_write32(T + 20, 1).unwrap();
    s.run_until(Tick(3));
    assert_eq!(s.cpu_read32(CC + 4), Ok(3));
    assert_ne!(s.cpu_read32(T + 16).unwrap() & 1, 0);
    assert_eq!(s.bus().next_event(), None);
}
