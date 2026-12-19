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
use essiun_stm32h743::system::Stm32h743System;

pub fn program(words: &[u16]) -> Stm32h743System {
    program_on(Stm32h743System::new(None), words)
}

pub fn program_on(mut s: Stm32h743System, words: &[u16]) -> Stm32h743System {
    let bus = s.bus_mut();
    bus.load_flash(0, &0x2000_5000u32.to_le_bytes());
    bus.load_flash(4, &0x0800_0101u32.to_le_bytes());
    for n in 2..59 {
        bus.load_flash(4 * n, &0x0800_0201u32.to_le_bytes());
    }
    for (i, w) in words.iter().enumerate() {
        bus.load_flash(0x100 + i * 2, &w.to_le_bytes());
    }
    bus.load_flash(0x200, &[0x00, 0xbf, 0x70, 0x47]); // nop; bx lr
    s.reset().unwrap();
    s
}

pub fn serial(s: &mut Stm32h743System, cr1: u32) {
    s.cpu_write32(R + 0xe8, 1 << 18).unwrap();
    s.cpu_write32(U + 12, 100).unwrap();
    s.cpu_write32(U, cr1).unwrap();
}
/// Operating-condition violations are reported apart from unsupported halts.
pub fn op_limit(b: &mut Bus, s: &str) {
    let kinds: Vec<String> = b.take_op_limits().into_iter().map(|(k, _)| k).collect();
    assert!(kinds.iter().any(|k| k.contains(s)), "{kinds:?} missing {s}")
}
