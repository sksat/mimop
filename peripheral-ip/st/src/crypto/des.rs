//! FIPS 46-3. Permutation indices count from one at the most significant bit.
const IP: [u8; 64] = [
    58, 50, 42, 34, 26, 18, 10, 2, 60, 52, 44, 36, 28, 20, 12, 4, 62, 54, 46, 38, 30, 22, 14, 6,
    64, 56, 48, 40, 32, 24, 16, 8, 57, 49, 41, 33, 25, 17, 9, 1, 59, 51, 43, 35, 27, 19, 11, 3, 61,
    53, 45, 37, 29, 21, 13, 5, 63, 55, 47, 39, 31, 23, 15, 7,
];
const PC1: [u8; 56] = [
    57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2, 59, 51, 43, 35, 27, 19, 11, 3, 60,
    52, 44, 36, 63, 55, 47, 39, 31, 23, 15, 7, 62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29,
    21, 13, 5, 28, 20, 12, 4,
];
const PC2: [u8; 48] = [
    14, 17, 11, 24, 1, 5, 3, 28, 15, 6, 21, 10, 23, 19, 12, 4, 26, 8, 16, 7, 27, 20, 13, 2, 41, 52,
    31, 37, 47, 55, 30, 40, 51, 45, 33, 48, 44, 49, 39, 56, 34, 53, 46, 42, 50, 36, 29, 32,
];
const P: [u8; 32] = [
    16, 7, 20, 21, 29, 12, 28, 17, 1, 15, 23, 26, 5, 18, 31, 10, 2, 8, 24, 14, 32, 27, 3, 9, 19,
    13, 30, 6, 22, 11, 4, 25,
];
// Each nibble is one entry, in FIPS row order.
const S: [[u16; 16]; 8] = [
    [
        0xe4d1, 0x2fb8, 0x3a6c, 0x5907, 0x0f74, 0xe2d1, 0xa6cb, 0x9538, 0x41e8, 0xd62b, 0xfc97,
        0x3a50, 0xfc82, 0x4917, 0x5b3e, 0xa06d,
    ],
    [
        0xf18e, 0x6b34, 0x972d, 0xc05a, 0x3d47, 0xf28e, 0xc01a, 0x69b5, 0x0e7b, 0xa4d1, 0x58c6,
        0x932f, 0xd8a1, 0x3f42, 0xb67c, 0x05e9,
    ],
    [
        0xa09e, 0x63f5, 0x1dc7, 0xb428, 0xd709, 0x346a, 0x285e, 0xcbf1, 0xd649, 0x8f30, 0xb12c,
        0x5ae7, 0x1ad0, 0x6987, 0x4fe3, 0xb52c,
    ],
    [
        0x7de3, 0x069a, 0x1285, 0xbc4f, 0xd8b5, 0x6f03, 0x472c, 0x1ae9, 0xa690, 0xcb7d, 0xf13e,
        0x5284, 0x3f06, 0xa1d8, 0x945b, 0xc72e,
    ],
    [
        0x2c41, 0x7ab6, 0x853f, 0xd0e9, 0xeb2c, 0x47d1, 0x50fa, 0x3986, 0x421b, 0xad78, 0xf9c5,
        0x630e, 0xb8c7, 0x1e2d, 0x6f09, 0xa453,
    ],
    [
        0xc1af, 0x9268, 0x0d34, 0xe75b, 0xaf42, 0x7c95, 0x61de, 0x0b38, 0x9ef5, 0x28c3, 0x704a,
        0x1db6, 0x432c, 0x95fa, 0xbe17, 0x608d,
    ],
    [
        0x4b2e, 0xf08d, 0x3c97, 0x5a61, 0xd0b7, 0x491a, 0xe35c, 0x2f86, 0x14bd, 0xc37e, 0xaf68,
        0x0592, 0x6bd8, 0x14a7, 0x950f, 0xe23c,
    ],
    [
        0xd284, 0x6fb1, 0xa93e, 0x50c7, 0x1fd8, 0xa374, 0xc56b, 0x0e92, 0x7b41, 0x9ce2, 0x06ad,
        0xf358, 0x21e7, 0x4a8d, 0xfc90, 0x356b,
    ],
];
fn permute(x: u64, width: u8, table: &[u8]) -> u64 {
    table.iter().fold(0, |v, i| v << 1 | (x >> (width - i) & 1))
}
fn feistel(r: u32, k: u64) -> u32 {
    let mut v = 0;
    for (i, s) in S.iter().enumerate() {
        // Adjacent six-bit windows overlap by two bits at the row boundaries.
        let x = ((r.rotate_left(5 + i as u32 * 4) as usize) ^ ((k >> (42 - 6 * i)) as usize)) & 63;
        let index = (x & 32) | ((x & 1) << 4) | (x >> 1 & 15);
        v = v << 4 | u64::from(s[index / 4] >> (12 - 4 * (index % 4)) & 15);
    }
    permute(v, 32, &P) as u32
}
pub(crate) fn block(key: u64, x: u64, decrypt: bool) -> u64 {
    let k = permute(key, 64, &PC1);
    let mut keys = [0; 16];
    let mask = 0xfffffff;
    let (mut c, mut d) = (k >> 28, k & mask);
    for (i, sub) in keys.iter_mut().enumerate() {
        let shift = if matches!(i, 0 | 1 | 8 | 15) { 1 } else { 2 };
        let rot = |v: u64| ((v << shift) | (v >> (28 - shift))) & mask;
        c = rot(c);
        d = rot(d);
        *sub = permute(c << 28 | d, 56, &PC2);
    }
    if decrypt {
        keys.reverse()
    }
    let ip = permute(x, 64, &IP);
    let (mut l, mut r) = ((ip >> 32) as u32, ip as u32);
    for k in keys {
        (l, r) = (r, l ^ feistel(r, k))
    }
    let y = (r as u64) << 32 | l as u64;
    IP.iter()
        .enumerate()
        .fold(0, |v, (i, j)| v | ((y >> (63 - i) & 1) << (64 - j)))
}
