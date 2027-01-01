// RM0390 §§27.3.2, 27.3.4, 27.3.7–8 and 27.5, RM0433 §§52.3 and 52.5.
// Feed each biphase half-bit at its recovered boundary, eight kernel clocks apart.
use mimop_stm32_common::ip::spdifrx::Receiver;
fn frame(r: &mut Receiver, pre: u8, data: u32) {
    let mut level = false;
    for i in (0..8).rev() {
        level = pre & (1 << i) != 0;
        r.symbol(0, level, 8);
    }
    for i in 0..28 {
        level = !level;
        r.symbol(0, level, 8);
        level ^= data & (1 << i) != 0;
        r.symbol(0, level, 8);
    }
}
fn locked(cfg: u32) -> Receiver {
    let mut r = Receiver::default();
    r.write(0, 7 | cfg, !0).unwrap();
    r.write(4, 32, !0).unwrap();
    frame(&mut r, 0xe2, 0);
    assert!(r.irq());
    r.write(12, 32, !0).unwrap();
    assert!(!r.irq());
    frame(&mut r, 0xe4, 0);
    r
}
#[test]
fn data_and_control() {
    let mut r = locked(1 << 10);
    for i in 0..8 {
        frame(&mut r, if i == 0 { 0xe8 } else { 0xe2 }, 0x6001234);
        assert!(r.data_dma());
        assert_eq!(r.read(16), if i == 0 { 0x1d001234 } else { 0x2d001234 });
        assert!(!r.data_dma());
        frame(&mut r, 0xe4, 0);
        assert_eq!(r.read(16), 0x30000000);
    }
    assert!(r.control_dma());
    assert_eq!(r.read(20), 0x1ff5555);
    assert!(!r.control_dma());
    assert_ne!(r.read(8) & 4, 0);
    r.write(12, 4, !0).unwrap();
    assert_eq!(r.read(8) & 4, 0);
}
#[test]
fn stereo_overrun_drops_a_pair() {
    let mut r = locked(8 | 16);
    frame(&mut r, 0xe8, 3);
    frame(&mut r, 0xe4, 5);
    frame(&mut r, 0xe2, 6);
    assert_ne!(r.read(8) & 8, 0);
    assert_eq!(r.read(16), 0x310);
    frame(&mut r, 0xe4, 9);
    assert_eq!(r.read(16), 0x530);
    assert!(!r.data_dma());
}

#[test]
fn restore_in_payload_and_timeout() {
    let mut r = locked(32);
    for i in (0..8).rev() {
        r.symbol(0, 0xe8 & (1 << i) != 0, 8);
    }
    for _ in 0..8 {
        r.symbol(0, true, 8);
        r.symbol(0, false, 8);
    }
    let mut r: Receiver = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
    assert!(r.valid());
    for _ in 0..20 {
        r.symbol(0, true, 8);
        r.symbol(0, false, 8);
    }
    frame(&mut r, 0xe4, 0);
    assert_eq!(r.read(16), 65535);
    r.idle(8192);
    assert_ne!(r.read(8) & 256, 0);
    r.write(0, 0, !0).unwrap();
    assert_eq!(r.read(8) & 256, 0);
}
