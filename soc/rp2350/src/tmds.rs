//! TMDS encoding of DVI 1.0 §3.2, shared by the SIO (RP2350 datasheet §3.1.9)
//! and the HSTX command expander (§12.11.5).

/// Encode one byte. `balance` counts the ones sent so far minus the zeros.
fn encode(data: u8, balance: &mut i8) -> u16 {
    let ones = data.count_ones();
    let xnor = ones > 4 || (ones == 4 && data & 1 == 0);
    // Each bit combines with all lower ones: a prefix XOR.
    let mut q = data;
    q ^= q << 1;
    q ^= q << 2;
    q ^= q << 4;
    if xnor {
        q ^= 0xaa;
    }
    let excess = 2 * q.count_ones() as i8 - 8;
    let invert = if *balance == 0 || excess == 0 {
        xnor
    } else {
        (*balance > 0) == (excess > 0)
    };
    let symbol =
        u16::from(if invert { !q } else { q }) | u16::from(!xnor) << 8 | u16::from(invert) << 9;
    *balance += 2 * symbol.count_ones() as i8 - 10;
    symbol
}

/// The three lanes of a link with their running DC balance.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Lanes([i8; 3]);

impl Lanes {
    /// The encoder keeps the balance even and within ten bits.
    pub(crate) fn valid(&self) -> bool {
        self.0.iter().all(|b| b.abs() <= 10 && b % 2 == 0)
    }

    /// `aligned` carries the colour MSB in bit 7. `nbits` is the register field:
    /// one less than the number of bits that count.
    pub fn encode(&mut self, lane: usize, aligned: u32, nbits: u32) -> u32 {
        let mask = (0xff00_u32 >> ((nbits & 7) + 1)) as u8;
        encode(aligned as u8 & mask, &mut self.0[lane]).into()
    }
}

/// The encoder of one core behind `SIO_TMDS_*`.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SioTmds {
    ctrl: u32,
    data: u32,
    lanes: Lanes,
}

pub const TMDS_CTRL: u32 = 0x1c0;
pub const TMDS_WDATA: u32 = 0x1c4;
pub const TMDS_PEEK_SINGLE: u32 = 0x1c8;
pub const TMDS_POP_DOUBLE_L2: u32 = 0x1e4;
const CTRL_MASK: u32 = 0x0f9f_ffff;
const CLEAR_BALANCE: u32 = 1 << 28;
const PIX2_NOSHIFT: u32 = 1 << 27;
const INTERLEAVE: u32 = 1 << 23;

impl SioTmds {
    pub(crate) fn valid(&self) -> bool {
        self.ctrl & !CTRL_MASK == 0 && self.lanes.valid()
    }

    pub fn write(&mut self, offset: u32, value: u32) {
        match offset {
            TMDS_CTRL => {
                self.ctrl = value & CTRL_MASK;
                if value & CLEAR_BALANCE != 0 {
                    self.lanes = Lanes::default();
                }
            }
            TMDS_WDATA => self.data = value,
            _ => {}
        }
    }

    pub fn peek(&self, offset: u32) -> u32 {
        self.clone().read(offset)
    }

    pub fn read(&mut self, offset: u32) -> u32 {
        if offset == TMDS_CTRL {
            return self.ctrl;
        }
        let Some(port) = offset
            .checked_sub(TMDS_PEEK_SINGLE)
            .filter(|_| offset <= TMDS_POP_DOUBLE_L2)
        else {
            return 0;
        };
        let pop = port & 4 != 0;
        let shift = match self.ctrl >> 24 & 7 {
            n @ 1..=5 => 1 << (n - 1),
            _ => 0,
        };
        let (value, shift) = if port < 8 {
            let symbols = [0, 1, 2].map(|lane| self.lane(lane, self.data));
            (self.pack(symbols), shift)
        } else {
            let lane = (port / 8 - 1) as usize;
            let total = if self.ctrl & PIX2_NOSHIFT != 0 {
                shift
            } else {
                2 * shift
            };
            let second = shifted(self.data, total - shift);
            (
                self.lane(lane, self.data) | self.lane(lane, second) << 10,
                total,
            )
        };
        if pop {
            self.data = shifted(self.data, shift);
        }
        value
    }

    fn lane(&mut self, lane: usize, data: u32) -> u32 {
        let rotate = self.ctrl >> (4 * lane) & 15;
        let nbits = self.ctrl >> (12 + 3 * lane);
        let aligned = (data as u16).rotate_right(rotate);
        self.lanes.encode(lane, aligned.into(), nbits)
    }

    fn pack(&self, symbols: [u32; 3]) -> u32 {
        if self.ctrl & INTERLEAVE == 0 {
            return symbols[0] | symbols[1] << 10 | symbols[2] << 20;
        }
        (0..5).fold(0, |word, chunk| {
            (0..3).fold(word, |word, lane| {
                word | (symbols[lane] >> (2 * chunk) & 3) << (6 * chunk + 2 * lane)
            })
        })
    }
}

/// A shift by 32 leaves the data as it is (TMDS_CTRL.PIX_SHIFT).
fn shifted(data: u32, by: u32) -> u32 {
    data.checked_shr(by).unwrap_or(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DVI 1.0 figure 3-6.
    fn decode(symbol: u32) -> u8 {
        let q = if symbol & 0x200 != 0 { !symbol } else { symbol } as u8;
        let d = q ^ (q << 1);
        if symbol & 0x100 != 0 { d } else { d ^ 0xfe }
    }

    #[test]
    fn symbols_decode_with_few_transitions_and_bounded_balance() {
        // Worked through DVI 1.0 figure 3-5 by hand.
        let mut b = 0;
        assert_eq!([0, 0].map(|d| encode(d, &mut b)), [0x100, 0x3ff]);
        assert_eq!(b, 2);
        b = 0;
        assert_eq!([0xff, 0xff].map(|d| encode(d, &mut b)), [0x200, 0x0ff]);
        assert_eq!(b, -2);
        b = 0;
        assert_eq!((encode(0x10, &mut b), b), (0x1f0, 0));

        let mut balance = 0;
        let mut data = 1u8;
        for _ in 0..100_000 {
            data = data.wrapping_mul(141).wrapping_add(53) ^ (balance as u8);
            let s = encode(data, &mut balance);
            assert_eq!(decode(s.into()), data);
            let transitions = (s ^ (s >> 1)) & 0x7f;
            assert!(transitions.count_ones() <= 5, "{data:#x} {s:#x}");
            assert!(balance.abs() <= 10 && balance % 2 == 0, "{balance}");
        }
    }

    fn colours(word: u32) -> [u8; 3] {
        [0, 10, 20].map(|n| decode(word >> n & 0x3ff))
    }

    /// Rotations and widths of the RGB565 example in §3.1.11.
    const RGB565: u32 = 4 << 18 | 5 << 15 | 4 << 12 | 8 << 8 | 3 << 4 | 13;

    #[test]
    fn rgb565_pixels_shift_only_on_pop() {
        let mut t = SioTmds::default();
        t.write(TMDS_CTRL, RGB565 | 5 << 24);
        t.write(TMDS_WDATA, 0xf81f_07e0);
        assert_eq!(t.read(TMDS_WDATA), 0, "write-only");
        assert_eq!(colours(t.peek(0x1cc)), [0, 0xfc, 0]);
        assert_eq!(colours(t.read(0x1c8)), [0, 0xfc, 0]);
        assert_eq!(colours(t.read(0x1cc)), [0, 0xfc, 0]);
        assert_eq!(colours(t.read(0x1c8)), [0xf8, 0, 0xf8]);
    }

    #[test]
    fn peek_advances_the_balance_and_ctrl_clears_it() {
        let mut t = SioTmds::default();
        t.write(TMDS_CTRL, RGB565);
        assert_eq!(t.peek(0x1c8), t.peek(0x1c8));
        assert_eq!(t.read(0x1c8), 0x1004_0100);
        assert_eq!(t.read(0x1c8), 0x3fff_ffff);
        t.write(TMDS_CTRL, RGB565 | CLEAR_BALANCE);
        assert_eq!(t.read(TMDS_CTRL), RGB565, "self-clearing");
        assert_eq!(t.read(0x1c8), 0x1004_0100);
    }

    #[test]
    fn interleaving_places_two_bits_of_each_lane_per_chunk() {
        let mut plain = SioTmds::default();
        plain.write(TMDS_CTRL, RGB565);
        plain.write(TMDS_WDATA, 0x5a96);
        let mut zipped = plain.clone();
        zipped.write(TMDS_CTRL, RGB565 | INTERLEAVE);
        let (plain, zipped) = (plain.read(0x1c8), zipped.read(0x1c8));
        for lane in 0..3 {
            for bit in 0..10 {
                let at = bit / 2 * 6 + lane * 2 + bit % 2;
                assert_eq!(plain >> (10 * lane + bit) & 1, zipped >> at & 1);
            }
        }
    }

    #[test]
    fn double_reads_encode_two_pixels_of_one_lane() {
        let pair = |w: u32| [decode(w & 0x3ff), decode(w >> 10 & 0x3ff)];
        // One byte per pixel, the same byte on each lane.
        let bytes = 7 << 18 | 7 << 15 | 7 << 12 | 4 << 24;
        let mut t = SioTmds::default();
        t.write(TMDS_CTRL, bytes);
        t.write(TMDS_WDATA, 0x4433_2211);
        assert_eq!(pair(t.read(0x1d0)), [0x11, 0x22]);
        assert_eq!(pair(t.read(0x1d8)), [0x11, 0x22]);
        assert_eq!(pair(t.read(0x1e4)), [0x11, 0x22]);
        assert_eq!(pair(t.read(0x1d4)), [0x33, 0x44]);

        t.write(TMDS_CTRL, bytes | PIX2_NOSHIFT);
        t.write(TMDS_WDATA, 0x4433_2211);
        assert_eq!(pair(t.read(0x1dc)), [0x11, 0x11]);
        assert_eq!(pair(t.read(0x1dc)), [0x22, 0x22]);
    }

    #[test]
    fn a_double_pop_of_sixteen_bits_keeps_the_data() {
        let mut t = SioTmds::default();
        t.write(TMDS_CTRL, RGB565 | 5 << 24);
        t.write(TMDS_WDATA, 0xf81f_07e0);
        t.read(0x1d4);
        assert_eq!(colours(t.read(0x1c8)), [0, 0xfc, 0]);
    }
}
