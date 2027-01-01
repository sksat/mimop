use super::*;

// PS §6.6. nrf52840.svd CC_MISC.CHACHA_CLK, CC_CHACHA.CHACHA_{CONTROL,KEY,
// IV,BLOCK_CNT_LSB,POLY1305_KEY}, CC_DIN and CC_DOUT memory sizes.
// RFC 8439 §2.6.2, Poly1305 one-time key and block zero.
#[test]
fn chacha_dma() {
    use crate::contracts::{CC, cc_engine};
    use mimop::bus::BusAccessor;
    let mut b = cc_engine(16, 0x858);
    for i in 0..8 {
        b.write32(&(), CC + 0x388 + i * 4, 0x83828180 + i * 0x04040404)
            .unwrap();
    }
    for (o, v) in [
        (0x3a8, 0x03020100),
        (0x3ac, 0x07060504),
        (0x3bc, 0x00000000),
        (0x380, 0x406),
    ] {
        b.write32(&(), CC + o, v).unwrap();
    }
    // RFC 8439 §2.6.2 uses 000000000001020304050607.
    let key = [
        0x8ba0d58a, 0xcc815f90, 0x27405081, 0x7194b24a, 0x37b633a8, 0xa50dfde3, 0xe2b8db08,
        0x46a6d1fd,
    ];
    for (i, v) in key.iter().enumerate() {
        assert_eq!(b.read32(&(), CC + 0x3c4 + 4 * i as u32).unwrap(), *v);
    }
    for (o, v) in [(0x380, 0x402), (0x3b8, 0), (0xd2c, 32), (0xc2c, 32)] {
        b.write32(&(), CC + o, v).unwrap();
    }
    assert_eq!(
        b.ram[256..288],
        key.map(u32::to_le_bytes).as_flattened()[..]
    );
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct ChaCha {
    pub clock: u32,
    control: u32,
    key: [u32; 8],
    iv: [u32; 2],
    count: [u32; 2],
    poly: [u32; 8],
}
impl ChaCha {
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        if self.clock == 0 {
            return None;
        }
        match o {
            0x380 => {
                if let Some(v) = w {
                    if v & !0x63e != 0 || v & 48 == 48 {
                        return None;
                    }
                    self.control = v;
                    if v & 512 != 0 {
                        self.count[0] = 0;
                        if v & 1024 == 0 {
                            self.count[1] = 0;
                        }
                    }
                    if v & 4 != 0 {
                        let block = self.block();
                        self.poly.copy_from_slice(&block[..8]);
                        self.advance();
                    }
                }
                Some(self.control)
            }
            0x388..=0x3a4 => register(&mut self.key[((o - 0x388) / 4) as usize], w, !0),
            0x3a8 | 0x3ac => register(&mut self.iv[((o - 0x3a8) / 4) as usize], w, !0),
            0x3b0 if w.is_none() => Some(0),
            0x3b8 | 0x3bc => register(&mut self.count[((o - 0x3b8) / 4) as usize], w, !0),
            0x3c0 if w.is_some() => {
                *self = Self {
                    clock: 1,
                    ..Default::default()
                };
                Some(0)
            }
            0x3c4..=0x3e0 if w.is_none() => Some(self.poly[((o - 0x3c4) / 4) as usize]),
            0x3e4 if w.is_none_or(|v| v == 0) => Some(0),
            _ => None,
        }
    }
    fn advance(&mut self) {
        self.count[0] = self.count[0].wrapping_add(1);
        if self.control & 1024 == 0 && self.count[0] == 0 {
            self.count[1] = self.count[1].wrapping_add(1);
        }
    }
    fn block(&self) -> [u32; 16] {
        let short = self.control & 8 != 0;
        let mut x = [0; 16];
        let constants = if short {
            b"expand 16-byte k"
        } else {
            b"expand 32-byte k"
        };
        for (v, k) in x.iter_mut().zip(constants.as_chunks::<4>().0) {
            *v = u32::from_le_bytes(*k);
        }
        x[4..12].copy_from_slice(&self.key);
        if short {
            x[8..12].copy_from_slice(&self.key[..4]);
        }
        x[12..14].copy_from_slice(&self.count);
        x[14..].copy_from_slice(&self.iv);
        let initial = x;
        for _ in 0..[10, 6, 4][(self.control >> 4 & 3) as usize] {
            for stride in [0, 1] {
                for a in 0..4 {
                    let b = 4 + (a + stride) % 4;
                    let c = 8 + (a + 2 * stride) % 4;
                    let d = 12 + (a + 3 * stride) % 4;
                    for (r, s) in [(16, 12), (8, 7)] {
                        x[a] = x[a].wrapping_add(x[b]);
                        x[d] = (x[d] ^ x[a]).rotate_left(r);
                        x[c] = x[c].wrapping_add(x[d]);
                        x[b] = (x[b] ^ x[c]).rotate_left(s);
                    }
                }
            }
        }
        for (v, k) in x.iter_mut().zip(initial) {
            *v = v.wrapping_add(k);
        }
        x
    }
    pub fn apply(&mut self, data: &mut [u8]) {
        for part in data.chunks_mut(64) {
            let stream = self.block().map(u32::to_le_bytes);
            for (v, k) in part.iter_mut().zip(stream.as_flattened()) {
                *v ^= *k;
            }
            self.advance();
        }
    }
}
