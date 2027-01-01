//! SIO interpolators (RP2040 §2.3.1.6, RP2350 §3.1.10).

/// One interpolator. Each core has an INTERP0 with blend mode and an INTERP1 with clamp mode.
#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Interp {
    accum: [u32; 2],
    base: [u32; 3],
    ctrl: [u32; 2],
}

/// How a lane moves its accumulator to the right before masking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    /// RP2040: shifted-in bits are zero.
    Logical,
    /// RP2350: rotate.
    Rotate,
    /// RP2350 with E1: bits rotated out at the bottom also count as overflow.
    RotateIntoOverflow,
}

const SIGNED: u32 = 1 << 15;
const BLEND: u32 = 1 << 21;
const CLAMP: u32 = 1 << 22;

impl Interp {
    fn input(&self, i: usize) -> u32 {
        self.accum[i ^ ((self.ctrl[i] >> 16) & 1) as usize]
    }
    fn overflow(&self, i: usize, shift: Shift) -> bool {
        let ctrl = self.ctrl[i];
        let shifted = if shift == Shift::RotateIntoOverflow {
            self.input(i).rotate_right(ctrl & 31)
        } else {
            self.input(i) >> (ctrl & 31)
        };
        shifted >> ((ctrl >> 10) & 31) > 1
    }
    fn masked(&self, i: usize, shift: Shift) -> u32 {
        let ctrl = self.ctrl[i];
        let lsb = (ctrl >> 5) & 31;
        let top = 31 - ((ctrl >> 10) & 31);
        let shifted = if shift == Shift::Logical {
            self.input(i) >> (ctrl & 31)
        } else {
            self.input(i).rotate_right(ctrl & 31)
        };
        let v = (shifted & (u32::MAX << lsb)) << top;
        if ctrl & SIGNED != 0 {
            ((v as i32) >> top) as u32
        } else {
            v >> top
        }
    }
    fn results(&self, shift: Shift) -> [u32; 3] {
        let [x, y] = [self.masked(0, shift), self.masked(1, shift)];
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
    /// Reads a register without popping. `offset` is relative to the SIO base.
    pub fn peek(&self, offset: u32, shift: Shift) -> u32 {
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
                self.results(shift)[i] | force
            }
            11 => {
                let flags =
                    u32::from(self.overflow(0, shift)) | (u32::from(self.overflow(1, shift)) << 1);
                self.ctrl[0] | (flags << 23) | (u32::from(flags != 0) << 25)
            }
            12 => self.ctrl[1],
            13..=14 => self.masked(reg - 13, shift),
            _ => 0,
        }
    }
    /// Reads a register. Reading a POP register updates the accumulators.
    pub fn read(&mut self, offset: u32, shift: Shift) -> u32 {
        let v = self.peek(offset, shift);
        if matches!(offset & 63, 0x14 | 0x18 | 0x1c) {
            let result = self.results(shift);
            self.accum = std::array::from_fn(|i| result[i ^ ((self.ctrl[i] >> 17) & 1) as usize]);
        }
        v
    }
    /// Writes a register. Address bit 6 selects the features of INTERP0 or INTERP1.
    pub fn write(&mut self, offset: u32, v: u32) {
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
                    // Lane 1 controls both halves in blend mode.
                    let lane = if self.ctrl[0] & BLEND != 0 { 1 } else { i };
                    self.base[i] = if self.ctrl[lane] & SIGNED != 0 {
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
    use super::*;

    const ACCUM0: u32 = 0x80;
    const ACCUM1: u32 = 0x84;
    const BASE0: u32 = 0x88;
    const BASE1: u32 = 0x8c;
    const BASE2: u32 = 0x90;
    const POP_LANE0: u32 = 0x94;
    const POP_FULL: u32 = 0x9c;
    const PEEK_LANE0: u32 = 0xa0;
    const PEEK_LANE1: u32 = 0xa4;
    const PEEK_FULL: u32 = 0xa8;
    const CTRL0: u32 = 0xac;
    const CTRL1: u32 = 0xb0;
    const ADD0: u32 = 0xb4;
    const BASE_1AND0: u32 = 0xbc;
    const FULL_MASK: u32 = 31 << 10;

    fn with(writes: &[(u32, u32)]) -> Interp {
        let mut i = Interp::default();
        for &(offset, value) in writes {
            i.write(offset, value);
        }
        i
    }

    // RP2040 §2.3.1.6.1 and its moving mask example.
    #[test]
    fn lane_shift_and_mask() {
        for shift in [Shift::Logical, Shift::Rotate] {
            for i in 0..8 {
                let (lsb, msb) = (i * 4, i * 4 + 3);
                let it = with(&[(ACCUM0, 0x1234_abcd), (CTRL0, (lsb << 5) | (msb << 10))]);
                assert_eq!(it.peek(ADD0, shift), 0x1234_abcd & (15 << lsb));
            }
            // Sign extension from MASK_MSB.
            let it = with(&[(ACCUM0, 0x8000), (CTRL0, SIGNED | (15 << 10))]);
            assert_eq!(it.peek(PEEK_LANE0, shift), 0xffff_8000);
        }
    }

    // RP2040 shifts zeros in (table of CTRL_LANE0), RP2350 §3.1.10 rotates.
    #[test]
    fn shift_or_rotate() {
        let it = with(&[(ACCUM0, 0x8000_0003), (CTRL0, 1 | FULL_MASK)]);
        assert_eq!(it.peek(PEEK_LANE0, Shift::Logical), 0x4000_0001);
        assert_eq!(it.peek(PEEK_LANE0, Shift::Rotate), 0xc000_0001);
        let it = with(&[(ACCUM0, 1), (CTRL0, 1 | (7 << 10))]);
        for (shift, flags) in [
            (Shift::Logical, 0),
            (Shift::Rotate, 0),
            (Shift::RotateIntoOverflow, 5),
        ] {
            assert_eq!(it.peek(CTRL0, shift) >> 23, flags);
        }
    }

    // RP2040 §2.3.1.6.1, "9 times table": POP writes the results back.
    #[test]
    fn pop_accumulates() {
        let mut it = with(&[(CTRL0, FULL_MASK), (BASE0, 9), (ACCUM0, 0)]);
        for n in 1..=10 {
            assert_eq!(it.peek(PEEK_LANE0, Shift::Logical), 9 * n);
            assert_eq!(it.read(POP_LANE0, Shift::Logical), 9 * n);
        }
        // CROSS_RESULT exchanges the values written back.
        let mut it = with(&[
            (CTRL0, FULL_MASK | (1 << 17)),
            (CTRL1, FULL_MASK | (1 << 17)),
            (ACCUM0, 1),
            (ACCUM1, 100),
            (BASE0, 2),
            (BASE1, 200),
            (BASE2, 1000),
        ]);
        assert_eq!(it.read(POP_FULL, Shift::Logical), 1101);
        assert_eq!(it.peek(ACCUM0, Shift::Logical), 300);
        assert_eq!(it.peek(ACCUM1, Shift::Logical), 3);
    }

    // RP2040 §2.3.1.6.2, examples simple_blend1 to simple_blend3.
    #[test]
    fn blend() {
        let mut it = with(&[
            (CTRL0, FULL_MASK | BLEND),
            (CTRL1, FULL_MASK),
            (BASE0, 500),
            (BASE1, 1000),
        ]);
        for (alpha, value) in [(0, 500), (51, 599), (102, 699), (153, 798), (255, 998)] {
            it.write(ACCUM1, alpha);
            assert_eq!(it.peek(PEEK_LANE1, Shift::Logical), value);
            assert_eq!(it.peek(PEEK_LANE0, Shift::Logical), alpha);
        }
        let signed = with(&[
            (CTRL0, FULL_MASK | BLEND),
            (CTRL1, FULL_MASK | SIGNED),
            (BASE0, -1000i32 as u32),
            (BASE1, 1000),
            (ACCUM1, 0),
        ]);
        assert_eq!(signed.peek(PEEK_LANE1, Shift::Logical) as i32, -1000);
    }

    // In blend mode CTRL_LANE1_SIGNED extends both halves, otherwise each lane its own.
    #[test]
    fn base_1and0_extension() {
        for (blend, signed0, signed1, base0, base1) in [
            (0, 0, 0, 0xf000, 0x8000),
            (0, SIGNED, 0, 0xffff_f000, 0x8000),
            (0, 0, SIGNED, 0xf000, 0xffff_8000),
            (BLEND, SIGNED, 0, 0xf000, 0x8000),
            (BLEND, 0, SIGNED, 0xffff_f000, 0xffff_8000),
        ] {
            let it = with(&[
                (CTRL0, blend | signed0),
                (CTRL1, signed1),
                (BASE_1AND0, 0x8000_f000),
            ]);
            assert_eq!(it.peek(BASE0, Shift::Logical), base0);
            assert_eq!(it.peek(BASE1, Shift::Logical), base1);
        }
    }

    // RP2040 §2.3.1.6.3. Only INTERP1 clamps and only INTERP0 blends.
    #[test]
    fn clamp() {
        let clamp = |signed, value: i32| {
            with(&[
                (CTRL0 + 0x40, FULL_MASK | CLAMP | signed),
                (BASE0, 0),
                (BASE1, 255),
                (ACCUM0, value as u32),
            ])
            .peek(PEEK_LANE0, Shift::Logical)
        };
        assert_eq!([clamp(SIGNED, -1024), clamp(0, -1024)], [0, 255]);
        assert_eq!([clamp(SIGNED, 100), clamp(SIGNED, 1023)], [100, 255]);
        assert_eq!(with(&[(CTRL0, CLAMP)]).peek(CTRL0, Shift::Logical), 0);
        assert_eq!(
            with(&[(CTRL0 + 0x40, BLEND)]).peek(CTRL0, Shift::Logical),
            0
        );
    }

    #[test]
    fn force_msb_stays_on_the_bus() {
        let mut it = with(&[(CTRL0, FULL_MASK | (2 << 19)), (ACCUM0, 4)]);
        assert_eq!(it.read(POP_LANE0, Shift::Logical), 0x2000_0004);
        assert_eq!(it.peek(ACCUM0, Shift::Logical), 4);
        assert_eq!(it.peek(PEEK_FULL, Shift::Logical), 4);
    }
}
