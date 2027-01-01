#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Interp {
    accum: [u32; 2],
    base: [u32; 3],
    ctrl: [u32; 2],
}

const SIGNED: u32 = 1 << 15;
const BLEND: u32 = 1 << 21;
const CLAMP: u32 = 1 << 22;

impl Interp {
    fn input(&self, i: usize) -> u32 {
        self.accum[i ^ ((self.ctrl[i] >> 16) & 1) as usize]
    }
    fn overflow(&self, i: usize, e1: bool) -> bool {
        let ctrl = self.ctrl[i];
        let shift = ctrl & 31;
        let input = self.input(i);
        let shifted = if e1 {
            input.rotate_right(shift)
        } else {
            input >> shift
        };
        shifted >> ((ctrl >> 10) & 31) > 1
    }
    fn masked(&self, i: usize) -> u32 {
        let ctrl = self.ctrl[i];
        let lsb = (ctrl >> 5) & 31;
        let top = 31 - ((ctrl >> 10) & 31);
        let v = (self.input(i).rotate_right(ctrl & 31) & (u32::MAX << lsb)) << top;
        if ctrl & SIGNED != 0 {
            ((v as i32) >> top) as u32
        } else {
            v >> top
        }
    }
    fn results(&self) -> [u32; 3] {
        let [x, y] = [self.masked(0), self.masked(1)];
        let lane = |i: usize, v| {
            self.base[i].wrapping_add(if self.ctrl[i] & (1 << 18) != 0 {
                self.input(i)
            } else {
                v
            })
        };
        let mut out = [
            lane(0, x),
            lane(1, y),
            self.base[2].wrapping_add(x).wrapping_add(y),
        ];
        if self.ctrl[0] & BLEND != 0 {
            let fraction = y & 255;
            let extend = |v: u32| {
                if self.ctrl[1] & SIGNED != 0 {
                    v as i32 as i64
                } else {
                    v as i64
                }
            };
            let [a, b] = [extend(self.base[0]), extend(self.base[1])];
            out = [
                fraction,
                (a + (((b - a) * i64::from(fraction)) >> 8)) as u32,
                self.base[2].wrapping_add(x),
            ];
        } else if self.ctrl[0] & CLAMP != 0 {
            let bias = if self.ctrl[0] & SIGNED != 0 {
                1 << 31
            } else {
                0
            };
            out[0] = (x ^ bias).max(self.base[0] ^ bias).min(self.base[1] ^ bias) ^ bias;
        }
        out
    }
    pub(super) fn peek(&self, offset: u32, e1: bool) -> u32 {
        let reg = ((offset & 63) / 4) as usize;
        match reg {
            0..=1 => self.accum[reg],
            2..=4 => self.base[reg - 2],
            5..=10 => {
                let i = (reg - 5) % 3;
                let force = if i == 2 {
                    0
                } else {
                    (self.ctrl[i] & (3 << 19)) << 9
                };
                self.results()[i] | force
            }
            11 => {
                let flags =
                    u32::from(self.overflow(0, e1)) | (u32::from(self.overflow(1, e1)) << 1);
                self.ctrl[0] | (flags << 23) | (u32::from(flags != 0) << 25)
            }
            12 => self.ctrl[1],
            13..=14 => self.masked(reg - 13),
            _ => 0,
        }
    }
    pub(super) fn read(&mut self, offset: u32, e1: bool) -> u32 {
        let v = self.peek(offset, e1);
        if matches!(offset & 63, 0x14 | 0x18 | 0x1c) {
            let result = self.results();
            self.accum = std::array::from_fn(|i| result[i ^ ((self.ctrl[i] >> 17) & 1) as usize]);
        }
        v
    }
    pub(super) fn write(&mut self, offset: u32, v: u32) {
        let reg = ((offset & 63) / 4) as usize;
        match reg {
            0..=1 => self.accum[reg] = v,
            2..=4 => self.base[reg - 2] = v,
            11 => self.ctrl[0] = v & (0x1fffff | if offset & 64 == 0 { BLEND } else { CLAMP }),
            12 => self.ctrl[1] = v & 0x1fffff,
            13..=14 => self.accum[reg - 13] = self.accum[reg - 13].wrapping_add(v & 0xffffff),
            15 => {
                for i in 0..2 {
                    let half = (v >> (i * 16)) as u16;
                    self.base[i] = if self.ctrl[i] & SIGNED != 0 {
                        half as i16 as u32
                    } else {
                        half as u32
                    };
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{errata::*, sio::Sio};

    // RP2350 D.9.1 and §3.1.11 tables 52 and 68. All steppings are affected.
    #[test]
    fn rotated_low_bits_only_overflow_with_e1() {
        for revision in REGISTRY.revisions {
            for enabled in [false, true] {
                let v = REGISTRY.variant(revision, "QFN60").unwrap();
                let mut config = ErrataConfig::new(v);
                if !enabled {
                    config = config.with_override("RP2350-E1", mimop::errata::Override::ForceOff);
                }
                let mut s = Sio::with_errata(REGISTRY.resolve(&config).unwrap());
                for (core, base) in [(0, 0x80), (1, 0xc0)] {
                    s.write(core, base, 1);
                    s.write(core, base + 0x2c, 1 | (7 << 10));
                    assert_eq!(s.debug_read(1 - core, base), 0);
                    assert_eq!(s.read(core, base + 0x2c) >> 23, if enabled { 5 } else { 0 });
                    s.write(core, base + 4, 512);
                    s.write(core, base + 0x30, 1 | (7 << 10));
                    assert_eq!(s.read(core, base + 0x2c) >> 23, if enabled { 7 } else { 6 });
                    s.write(core, base + 8, 42);
                    assert_eq!(s.debug_read(core, base + 0x14), 42);
                    assert_eq!(s.read(core, base), 1);
                    assert_eq!(s.read(core, base + 0x14), 42);
                    assert_eq!(s.read(core, base), 42);
                }
            }
        }
    }
}
