mod common;
use common::*;

#[test]
fn exact_normal_results() {
    let Some(mut b) = boot("fp64_loop") else {
        return;
    };
    // At tick 2,000,000 D5 holds the addend. The next VFMA restores the result.
    run(&mut b, 2_000_001);
    let cpu = b.snapshot().cpu;
    assert_eq!(cpu.fpscr & 0x9f, 0);
    for (i, value) in [2., 4., 8., 4., 2., 12., 12.].into_iter().enumerate() {
        let bits = u64::from(cpu.s[2 * i]) | (u64::from(cpu.s[2 * i + 1]) << 32);
        assert_eq!(f64::from_bits(bits), value);
    }
    assert_eq!(cpu.s[30], 12);
}
