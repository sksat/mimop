use super::*;

// PS §6.6, nrf52840.svd CC_MISC.HASH_CLK, CC_CTL.CRYPTO_CTL,
// CC_HASH.HASH_CONTROL, HASH_PAD_AUTO, HASH_H, HASH_CUR_LEN_0 and CC_DIN.SRC_MEM_SIZE.
// FIPS 180-4, "abc", read the digest least-significant word first.
#[test]
fn hash_dma() {
    use crate::contracts::{CC, cc_engine};
    use mimop::bus::BusAccessor;
    for (mode, digest) in [
        (1, "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (
            2,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
    ] {
        let mut b = cc_engine(7, 0x818);
        b.ram[..3].copy_from_slice(b"abc");
        for (o, v) in [(0x7c0, mode), (0x684, 1), (0xc2c, 3)] {
            b.write32(&(), CC + o, v).unwrap();
        }
        assert_eq!(b.read32(&(), CC + 0x7cc).unwrap(), 3);
        for i in 0..digest.len() / 8 {
            let j = digest.len() - 8 * (i + 1);
            assert_eq!(
                b.read32(&(), CC + 0x640 + 4 * i as u32).unwrap(),
                u32::from_str_radix(&digest[j..j + 8], 16).unwrap()
            );
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Hash {
    pub clock: u32,
    mode: u32,
    pad: u32,
    auto: u32,
    initial: u32,
    len: [u32; 2],
    state: [u32; 8],
    endian: u32,
}
impl Hash {
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        if self.clock == 0 {
            return None;
        }
        match o {
            0x640..=0x65c => register(&mut self.state[((o - 0x640) / 4) as usize], w, !0),
            0x684 => register(&mut self.auto, w, 1),
            0x694 => register(&mut self.initial, w, 1),
            0x7c0 if w.is_none_or(|v| matches!(v, 1 | 2 | 10)) => {
                if let Some(mode) = w {
                    self.mode = mode;
                    if self.initial == 0 && self.len == [0; 2] {
                        self.state = match mode {
                            1 => [
                                0xc3d2e1f0, 0x10325476, 0x98badcfe, 0xefcdab89, 0x67452301, 0, 0, 0,
                            ],
                            2 => [
                                0x5be0cd19, 0x1f83d9ab, 0x9b05688c, 0x510e527f, 0xa54ff53a,
                                0x3c6ef372, 0xbb67ae85, 0x6a09e667,
                            ],
                            _ => [
                                0xbefa4fa4, 0x64f98fa7, 0x68581511, 0xffc00b31, 0xf70e5939,
                                0x3070dd17, 0x367cd507, 0xc1059ed8,
                            ],
                        };
                    }
                }
                Some(self.mode)
            }
            0x7c4 => register(&mut self.pad, w, 1),
            0x7c8 if w == Some(4) => {
                self.update(&[], true)?;
                Some(0)
            }
            0x7cc | 0x7d0 => register(&mut self.len[usize::from(o == 0x7d0)], w, !0),
            0x7e4 if w.is_some() => {
                *self = Self {
                    clock: 1,
                    ..Default::default()
                };
                Some(0)
            }
            0x7e8 => register(&mut self.endian, w, 1),
            _ => None,
        }
    }
    pub(super) fn digest(&self) -> Vec<u8> {
        let n = if self.mode == 1 { 5 } else { 8 };
        self.state[..n]
            .iter()
            .rev()
            .take(if self.mode == 10 { 7 } else { n })
            .flat_map(|v| v.to_be_bytes())
            .collect()
    }
    pub fn update(&mut self, bytes: &[u8], force: bool) -> Option<()> {
        let pad = force || self.auto | self.pad != 0;
        if self.clock == 0 || self.mode == 0 || (!pad && !bytes.len().is_multiple_of(64)) {
            return None;
        }
        let len = (u64::from(self.len[1]) << 32 | u64::from(self.len[0]))
            .checked_add(bytes.len() as u64)?;
        self.len = [len as u32, (len >> 32) as u32];
        let mut data = bytes.to_vec();
        if self.endian == 1 {
            for word in data.chunks_mut(4) {
                word.reverse();
            }
        }
        if pad {
            data.push(128);
            data.resize((data.len() + 8).next_multiple_of(64) - 8, 0);
            data.extend(len.wrapping_mul(8).to_be_bytes());
        }
        let n = if self.mode == 1 { 5 } else { 8 };
        self.state[..n].reverse();
        for block in data.as_chunks::<64>().0 {
            let mut w = [0u32; 80];
            for (v, b) in w.iter_mut().zip(block.as_chunks::<4>().0) {
                *v = u32::from_be_bytes(*b);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
            if self.mode == 1 {
                for i in 0..80 {
                    if i >= 16 {
                        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
                    }
                    let (k, v) = match i {
                        0..20 => (0x5a827999, (b & c) | (!b & d)),
                        20..40 => (0x6ed9eba1, b ^ c ^ d),
                        40..60 => (0x8f1bbcdc, (b & c) | (b & d) | (c & d)),
                        _ => (0xca62c1d6, b ^ c ^ d),
                    };
                    let sum = a
                        .rotate_left(5)
                        .wrapping_add(v)
                        .wrapping_add(e)
                        .wrapping_add(k)
                        .wrapping_add(w[i]);
                    (a, b, c, d, e) = (sum, a, b.rotate_left(30), c, d);
                }
            } else {
                for i in 0..64 {
                    if i >= 16 {
                        let x = w[i - 15];
                        let y = w[i - 2];
                        w[i] = w[i - 16]
                            .wrapping_add(x.rotate_right(7) ^ x.rotate_right(18) ^ x >> 3)
                            .wrapping_add(w[i - 7])
                            .wrapping_add(y.rotate_right(17) ^ y.rotate_right(19) ^ y >> 10);
                    }
                    let t = h
                        .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                        .wrapping_add((e & f) ^ (!e & g))
                        .wrapping_add(K[i])
                        .wrapping_add(w[i]);
                    let u = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                        .wrapping_add((a & b) ^ (b & c) ^ (a & c));
                    (a, b, c, d, e, f, g, h) =
                        (t.wrapping_add(u), a, b, c, d.wrapping_add(t), e, f, g);
                }
            }
            for (x, v) in self.state[..n].iter_mut().zip([a, b, c, d, e, f, g, h]) {
                *x = x.wrapping_add(v);
            }
        }
        self.state[..n].reverse();
        Some(())
    }
}
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0xfc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x6ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];
