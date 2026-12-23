//! FIPS 180-4 and RFC 1321 single-block compression. State words use algorithm-native order.
use core::num::Wrapping as W;
type State = [u32; 8];
pub fn initial(a: u32) -> State {
    match a {
        0 | 1 => [
            0x67452301,
            0xefcdab89,
            0x98badcfe,
            0x10325476,
            if a == 0 { 0xc3d2e1f0 } else { 0 },
            0,
            0,
            0,
        ],
        2 => [
            0xc1059ed8, 0x367cd507, 0x3070dd17, 0xf70e5939, 0xffc00b31, 0x68581511, 0x64f98fa7,
            0xbefa4fa4,
        ],
        _ => [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
            0x5be0cd19,
        ],
    }
}
pub fn compress(algo: u32, s: &mut State, block: &[u8; 64]) {
    let mut w = [W(0u32); 80];
    for (x, b) in w.iter_mut().zip(block.chunks_exact(4)) {
        let bytes = b.try_into().unwrap();
        *x = W(if algo == 1 {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        });
    }
    let mut v = s.map(W);
    match algo {
        0 => sha1(&mut v, &mut w),
        1 => md5(&mut v, &w),
        _ => sha2(&mut v, &mut w),
    }
    for (x, y) in s.iter_mut().zip(v) {
        *x = x.wrapping_add(y.0)
    }
}
type Word = W<u32>;
fn sha1(v: &mut [Word; 8], w: &mut [Word; 80]) {
    let [mut a, mut b, mut c, mut d, mut e, ..] = *v;
    for i in 0..80 {
        if i >= 16 {
            w[i] = W((w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16])
                .0
                .rotate_left(1))
        }
        let (f, k) = match i {
            0..20 => ((b & c) | (!b & d), 0x5a827999),
            20..40 => (b ^ c ^ d, 0x6ed9eba1),
            40..60 => ((b & c) | (c & d) | (b & d), 0x8f1bbcdc),
            _ => (b ^ c ^ d, 0xca62c1d6),
        };
        (a, b, c, d, e) = (
            W(a.0.rotate_left(5)) + f + e + W(k) + w[i],
            a,
            W(b.0.rotate_left(30)),
            c,
            d,
        );
    }
    *v = [a, b, c, d, e, W(0), W(0), W(0)]
}
fn sha2(v: &mut [Word; 8], w: &mut [Word; 80]) {
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *v;
    for i in 0..64 {
        if i >= 16 {
            let x = w[i - 15].0;
            let y = w[i - 2].0;
            w[i] = w[i - 16]
                + W(x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3))
                + w[i - 7]
                + W(y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10));
        }
        let sigma = |x: u32, p, q, r| W(x.rotate_right(p) ^ x.rotate_right(q) ^ x.rotate_right(r));
        let t = h + sigma(e.0, 6, 11, 25) + ((e & f) ^ (!e & g)) + W(SHA_K[i]) + w[i];
        let u = sigma(a.0, 2, 13, 22) + ((a & b) ^ (a & c) ^ (b & c));
        (a, b, c, d, e, f, g, h) = (t + u, a, b, c, d + t, e, f, g)
    }
    *v = [a, b, c, d, e, f, g, h];
}
fn md5(v: &mut [Word; 8], w: &[Word; 80]) {
    let [mut a, mut b, mut c, mut d, ..] = *v;
    for i in 0..64 {
        let (f, j, r) = match i {
            0..16 => ((b & c) | (!b & d), i, [7, 12, 17, 22]),
            16..32 => ((d & b) | (!d & c), 5 * i + 1, [5, 9, 14, 20]),
            32..48 => (b ^ c ^ d, 3 * i + 5, [4, 11, 16, 23]),
            _ => (c ^ (b | !d), 7 * i, [6, 10, 15, 21]),
        };
        let t = a + f + w[j % 16] + W(MD5_K[i]);
        (a, b, c, d) = (d, b + W(t.0.rotate_left(r[i % 4])), b, c)
    }
    *v = [a, b, c, d, W(0), W(0), W(0), W(0)]
}
const SHA_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0xfc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x6ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];
const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x2441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x4881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use sha2::Digest;

    proptest! {
        #[test]
        fn compression_chain(blocks in prop::collection::vec(any::<[u8;64]>(),0..10)) {
            let bytes=blocks.as_flattened();
            let n=bytes.len() as u64 * 8;
            for (algo,expected) in [
                (0,sha1::Sha1::digest(bytes).to_vec()),
                (1,md5::Md5::digest(bytes).to_vec()),
                (2,sha2::Sha224::digest(bytes).to_vec()),
                (3,sha2::Sha256::digest(bytes).to_vec()),
            ] {
                let mut state=initial(algo);
                for b in &blocks { compress(algo,&mut state,b); }
                let mut pad=[0;64];
                pad[0]=128;
                pad[56..].copy_from_slice(&if algo==1 {n.to_le_bytes()} else {n.to_be_bytes()});
                compress(algo,&mut state,&pad);
                for (word,chunk) in state.into_iter().zip(expected.chunks_exact(4)) {
                    let actual=if algo==1 {word.to_le_bytes()} else {word.to_be_bytes()};
                    prop_assert_eq!(actual.as_slice(),chunk);
                }
            }
        }
    }
}

pub(crate) mod aes;
pub(crate) mod des;
pub(crate) mod ghash;
// All HCLK prescalers divide 512. Fractional cycles survive clock changes and Stop.
pub(crate) const UNIT: u64 = 512;
pub(crate) fn swap(dt: u32, v: u32) -> u32 {
    match dt & 3 {
        0 => v,
        1 => v.rotate_left(16),
        2 => v.swap_bytes(),
        _ => v.reverse_bits(),
    }
}

pub(crate) fn remaining(work: u64, start: u64, now: u64, div: u64) -> u64 {
    work.saturating_sub(
        now.saturating_sub(start)
            .saturating_mul(UNIT.checked_div(div).unwrap_or(0)),
    )
}
pub(crate) fn deadline(work: u64, start: u64, div: u64) -> Option<u64> {
    (work != 0 && div != 0).then(|| start.saturating_add(work.saturating_mul(div).div_ceil(UNIT)))
}
