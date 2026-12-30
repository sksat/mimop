//! SP 800-38D Algorithm 1. The most significant bit represents x^0.
pub(crate) fn multiply(x: u128, mut h: u128) -> u128 {
    let mut z = 0;
    for i in (0..128).rev() {
        if x >> i & 1 != 0 {
            z ^= h
        }
        h = h >> 1 ^ if h & 1 == 0 { 0 } else { 0xe1 << 120 };
    }
    z
}
