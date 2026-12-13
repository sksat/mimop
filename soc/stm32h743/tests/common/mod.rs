#![allow(dead_code)]
pub use essiun_core::bus::BusAccessor;
pub use essiun_stm32h743::bus::Stm32h743Bus as Bus;
pub const R: u32 = 0x58024400;
pub const P: u32 = 0x58024800;
pub const F: u32 = 0x52002000;
pub const U: u32 = 0x40004800;
pub fn bus() -> Bus {
    Bus::new(Some(8_000_000), true)
}
pub fn w(b: &mut Bus, a: u32, v: u32) {
    b.write32(&(), a, v).unwrap()
}
pub fn r(b: &mut Bus, a: u32) -> u32 {
    b.read32(&(), a).unwrap()
}
pub fn halt(b: &mut Bus, s: &str) {
    let msg = b.take_unsupported().unwrap();
    assert!(msg.contains(s), "{msg} missing {s}")
}
pub fn pll(b: &mut Bus) {
    w(b, P + 12, 2);
    w(b, P + 24, 0xc000);
    w(b, R, 0x50001);
    w(b, R + 0x28, 0x42);
    w(b, R + 0x2c, 0x70004);
    w(b, R + 0x30, 399 | (1 << 9) | (3 << 16) | (1 << 24));
    w(b, R + 24, 8);
    w(b, R + 28, 0x440);
}
