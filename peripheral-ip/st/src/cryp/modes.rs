use super::*;
use crypto::{aes, des, ghash};
fn join(w: &[u32]) -> u128 {
    w.iter().fold(0, |x, &v| x << 32 | v as u128)
}
fn counter(x: u128, delta: i32) -> u128 {
    (x & !0xffffffffu128) | ((x as u32).wrapping_add_signed(delta) as u128)
}
impl Cryp {
    // Embassy can reload INIT immediately after start(). A cleared or stale
    // bank must not suppress a new message's initialization (RM0433 §35.4.8).
    pub(super) fn initial_context(&self, mode: u32) -> bool {
        let [mac, ctr, h, mask] = self.context;
        if ctr != join(&self.iv) {
            return false;
        }
        if mode == CCM {
            return mac != 0;
        }
        let key = &self.key[4 - 2 * self.size() as usize..];
        mac == 0
            && h == aes::block(key, 0, false)
            && mask == aes::block(key, counter(ctr, -2), false)
    }
    fn des(&self, x: u64, decrypt: bool) -> u64 {
        let run = |i: usize, v, d| des::block(join(&self.key[i..i + 2]) as u64, v, d);
        match self.mode() {
            2 | 3 => run(2, x, decrypt),
            _ if decrypt => run(2, run(4, run(6, x, true), false), true),
            _ => run(6, run(4, run(2, x, false), true), false),
        }
    }
    pub(super) fn process(&mut self) -> u128 {
        let mode = self.mode();
        let decrypt = self.cr & DECRYPT != 0;
        let start = 4 - 2 * self.size() as usize;
        let key = &self.key[start..];
        let aes = |x| aes::block(key, x, false);
        let iv = join(&self.iv);
        let x = self.block;
        match mode {
            PREPARE => {
                aes::prepare(&mut self.key[start..]);
                0
            }
            CTR => {
                self.iv[3] = self.iv[3].wrapping_add(1);
                aes(iv) ^ x
            }
            0..=CBC => {
                let n = if mode < ECB { 2 } else { 4 };
                let cbc = mode & 1 != 0;
                let chain = if cbc { join(&self.iv[..n]) } else { 0 };
                let input = if decrypt { x } else { x ^ chain };
                let mut y = if mode < ECB {
                    self.des(input as u64, decrypt) as u128
                } else {
                    aes::block(key, input, decrypt)
                };
                if decrypt {
                    y ^= chain
                }
                if cbc {
                    let next = if decrypt { x } else { y };
                    for (i, iv) in self.iv[..n].iter_mut().enumerate() {
                        *iv = (next >> (32 * (n - 1 - i))) as u32
                    }
                }
                y
            }
            _ => self.authenticated(mode == GCM, decrypt, iv, x),
        }
    }
    fn authenticated(&mut self, gcm: bool, decrypt: bool, iv: u128, x: u128) -> u128 {
        let key = &self.key[4 - 2 * self.size() as usize..];
        let aes = |x| aes::block(key, x, false);
        let [mac, ctr, h, mask] = self.context;
        let auth = |v| {
            if gcm {
                ghash::multiply(mac ^ v, h)
            } else {
                aes(mac ^ v)
            }
        };
        match self.phase() {
            INIT => {
                self.authenticated_mode = self.mode();
                self.final_blocks = 0;
                self.swapped_final = false;
                self.restored = 0;
                self.context = if gcm {
                    // §35.4.8 exposes the counter one block ahead of the keystream.
                    self.iv[3] = self.iv[3].wrapping_add(1);
                    [0, counter(iv, 1), aes(0), aes(counter(iv, -1))]
                } else {
                    [aes(x), iv, 0, 0]
                };
                0
            }
            HEADER => {
                self.context[0] = auth(x);
                0
            }
            PAYLOAD => {
                let y = x ^ aes(if gcm { counter(ctr, -1) } else { ctr });
                // The STM32H7 HAL sets NPBLB only where the authenticated text is the
                // keystream output. Input text already carries the driver's padding.
                let text = if gcm != decrypt {
                    y & (u128::MAX << (8 * ((self.cr & NPBLB) >> 20)))
                } else {
                    x
                };
                self.context[0] = auth(text);
                self.context[1] = counter(ctr, 1);
                self.iv[3] = self.context[1] as u32;
                y
            }
            _ if gcm => {
                self.context[0] = auth(x);
                self.context[0] ^ mask
            }
            _ => mac ^ aes(x),
        }
    }
}
