mod common;
use mimop_core::time::Tick;
#[test]
fn vrinta_vseleq_vmaxnm() {
    let mut s = common::program(&[
        0xee00, 0x0a10, 0xee00, 0x1a90, 0xfeb8, 0x1a40, 0x4280, 0xfe41, 0x1a20, 0xfe81, 0x2aa0,
        0xee11, 0x2a10, 0xee11, 0x3a90, 0xee12, 0x4a10,
    ]);
    s.cpu_write32(0xe000ed88, 0xf00000).unwrap();
    s.cpu_mut().r[..2].copy_from_slice(&[(-2.5f32).to_bits(), 1.25f32.to_bits()]);
    s.run_until(Tick(9));
    assert_eq!(&s.cpu().r[2..5], &[-3f32, -3., 1.25].map(f32::to_bits));
}
#[test]
fn d_register_load_push_pop_store_then_vadd_f64() {
    let mut s = common::program(&[
        0xed90, 0x0b00, 0xed2d, 0x0b02, 0xecbd, 0x1b02, 0xed80, 0x1b02, 0xee30, 0x2b01,
    ]);
    s.cpu_write32(0xe000ed88, 0xf00000).unwrap();
    s.cpu_mut().r[0] = 0x24000000;
    s.cpu_write32(0x24000000, 123).unwrap();
    s.cpu_write32(0x24000004, 456).unwrap();
    s.run_until(Tick(5));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    assert_eq!(s.peek(0x24000008, 4), Some(123));
    assert_eq!(s.peek(0x2400000c, 4), Some(456));
    assert_eq!(s.cpu().sp_main(), 0x20005000);
    let input = f64::from_bits((456 << 32) | 123);
    assert_eq!(d_bits(&s.cpu().s, 2), (input + input).to_bits());
}

fn d_bits(s: &[u32; 32], n: usize) -> u64 {
    (u64::from(s[2 * n + 1]) << 32) | u64::from(s[2 * n])
}

#[test]
fn vdiv_vsqrt_f64_then_vcvt_f32_f64() {
    let mut s = common::program(&[0xee80, 0x2b01, 0xeeb1, 0x3bc2, 0xeeb7, 0x4bc3]);
    s.cpu_write32(0xe000ed88, 0xf00000).unwrap();
    let (a, b) = (10.0_f64, 3.0_f64);
    for (pair, value) in s.cpu_mut().s.as_chunks_mut::<2>().0.iter_mut().zip([a, b]) {
        pair[0] = value.to_bits() as u32;
        pair[1] = (value.to_bits() >> 32) as u32;
    }
    s.run_until(Tick(3));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    let quotient = a / b;
    let root = quotient.sqrt();
    assert_eq!(d_bits(&s.cpu().s, 2), quotient.to_bits());
    assert_eq!(d_bits(&s.cpu().s, 3), root.to_bits());
    assert_eq!(s.cpu().s[8], (root as f32).to_bits());
}
