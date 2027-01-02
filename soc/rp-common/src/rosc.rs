//! Ring oscillator (RP2040 datasheet §2.17, RP2350 §8.3).
//!
//! Real frequencies vary with process, voltage and temperature. Here the oscillator runs at
//! the frequency that the datasheet calls nominal, scaled by the range, the drive strengths
//! and the divider. The datasheet does not describe the randomiser of RP2350, so a randomised
//! stage has its default drive.
use crate::write_kind::WriteKind;
use mimop::derived_clock::DerivedClock;

pub const DORMANT: u32 = 0x636f_6d61;
pub const WAKE: u32 = 0x7761_6b65;
const ENABLE: u32 = 0xfab;
const DISABLE: u32 = 0xd1e;
const PASSWORD: u32 = 0x9696;
const BADWRITE: u32 = 1 << 24;
/// DS0_RANDOM and DS1_RANDOM of FREQA.
const RANDOMISED: u32 = 0x88;

// Offsets of RP2350. RP2040 has no RANDOM register.
const CTRL: u32 = 0;
const FREQA: u32 = 4;
const FREQB: u32 = 8;
const RANDOM: u32 = 0xc;
const DORMANT_REG: u32 = 0x10;
const DIV: u32 = 0x14;
const PHASE: u32 = 0x18;
const STATUS: u32 = 0x1c;
const RANDOMBIT: u32 = 0x20;
const COUNT: u32 = 0x24;

/// `NOMINAL` is the clk_sys whose periods measure time.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rosc<const NOMINAL: u64, const RP2350: bool> {
    ctrl: u32,
    drive: [u32; 2],
    seed: u32,
    dormant: bool,
    div: u32,
    phase: u32,
    badwrite: bool,
    /// RP2350 A3 and later reset with the randomiser on.
    randomised: bool,
    /// State behind RANDOMBIT. It is deterministic and must not serve as entropy.
    bits: u32,
    /// Periods of the output since the reset.
    output: DerivedClock,
    /// COUNT reaches zero when the output has this count.
    count_end: u64,
}

impl<const NOMINAL: u64, const RP2350: bool> Default for Rosc<NOMINAL, RP2350> {
    fn default() -> Self {
        let mut rosc = Self {
            ctrl: 0xaa0,
            drive: [0; 2],
            seed: 0x3f04_b16d,
            dormant: false,
            div: if RP2350 { 0xaa08 } else { 0xab0 },
            phase: 8,
            badwrite: false,
            randomised: false,
            bits: 0x9e37_79b9,
            output: DerivedClock::new(1, 0),
            count_end: 0,
        };
        rosc.retime(0);
        rosc
    }
}

impl<const NOMINAL: u64, const RP2350: bool> Rosc<NOMINAL, RP2350> {
    /// Output of the undivided LOW ring with default drive.
    const RING_HZ: u64 = if RP2350 { 88_000_000 } else { 104_000_000 };
    /// Output after a reset.
    pub const RESET_HZ: u64 = Self::RING_HZ / if RP2350 { 8 } else { 16 };

    /// Selects the reset value of FREQA and resets the block.
    pub fn set_randomised(&mut self, randomised: bool, time: u64) {
        self.randomised = randomised;
        self.reset(time);
    }

    pub fn reset(&mut self, time: u64) {
        let randomised = self.randomised;
        *self = Self {
            randomised,
            drive: [if randomised { RANDOMISED } else { 0 }, 0],
            ..Self::default()
        };
        self.output.restart(time);
    }

    pub fn contains(address: u32) -> bool {
        address & !0xfff == if RP2350 { 0x400e_8000 } else { 0x4006_0000 }
    }

    fn register(offset: u32) -> u32 {
        if RP2350 || offset < RANDOM {
            offset
        } else {
            offset + 4
        }
    }

    fn enabled(&self) -> bool {
        self.ctrl >> 12 != DISABLE
    }

    /// Frequencies of `rosc_clksrc` and `rosc_clksrc_ph`, zero while they stand still.
    pub fn output_hz(&self) -> [u64; 2] {
        if !self.enabled() {
            return [0; 2];
        }
        // The delay of a stage is the inverse of its drive. That agrees with the ranges
        // (4/3, 2 and 4 times the frequency) and the 22 % that two random stages add.
        let stages = match self.ctrl & 0xfff {
            0xfa5 => 6,
            0xfa7 => 4,
            0xfa6 => 2,
            _ => 8,
        };
        let in_loop = if RP2350 { 0..stages } else { 8 - stages..8 };
        let delay: u64 = in_loop
            .map(|stage| {
                let field = self.drive[stage / 4] >> (stage % 4 * 4);
                let random = RP2350 && stage < 2 && field & 8 != 0;
                let bits = if random { 0 } else { (field & 7).count_ones() };
                12 / u64::from(bits + 1)
            })
            .sum();
        let hz = Self::RING_HZ * 96 / delay / self.divisor();
        let stopped = self.phase >> 4 == 0xaa && self.phase & 8 == 0;
        [hz, if stopped { 0 } else { hz }]
    }

    fn divisor(&self) -> u64 {
        let (pass, steps, invalid) = if RP2350 {
            (0xaa00, 256, 256)
        } else {
            (0xaa0, 32, 31)
        };
        match self.div.checked_sub(pass) {
            Some(0) => steps,
            Some(div) if u64::from(div) < steps => div.into(),
            _ => invalid,
        }
    }

    fn retime(&mut self, time: u64) {
        self.output.set_ratio(time, NOMINAL, self.output_hz()[0]);
    }

    /// The chip stands still for `span` from `time` on. Only DORMANT stops the oscillator.
    pub fn defer(&mut self, time: u64, span: u64) {
        if self.dormant {
            self.output.defer(time, span);
        }
    }

    pub fn dormant(&self) -> bool {
        self.dormant
    }

    /// Ends DORMANT. Returns the time until the cores have their clock again. Neither
    /// datasheet gives an exact figure, here it is one period of the oscillator.
    pub fn wake(&mut self) -> u64 {
        self.dormant = false;
        NOMINAL.div_ceil(self.output_hz()[0].max(1))
    }

    /// Value without the side effect that [`Self::read`] has.
    pub fn peek(&self, offset: u32, time: u64) -> u32 {
        match Self::register(offset) {
            CTRL => self.ctrl,
            FREQA => self.drive[0],
            FREQB => self.drive[1],
            RANDOM => self.seed,
            DORMANT_REG => {
                if self.dormant {
                    DORMANT
                } else {
                    WAKE
                }
            }
            DIV => self.div,
            PHASE => self.phase,
            // STABLE, DIV_RUNNING and ENABLED. The oscillator starts immediately.
            STATUS => {
                (u32::from(self.enabled()) * 0x8001_1000) | (u32::from(self.badwrite) * BADWRITE)
            }
            RANDOMBIT => self.bits & 1,
            COUNT => self.count_end.saturating_sub(self.output.at(time)) as u32,
            _ => 0,
        }
    }

    pub fn read(&mut self, offset: u32, time: u64) -> u32 {
        if Self::register(offset) == RANDOMBIT && self.enabled() {
            self.bits ^= self.bits << 13;
            self.bits ^= self.bits >> 17;
            self.bits ^= self.bits << 5;
        }
        self.peek(offset, time)
    }

    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, time: u64) {
        let register = Self::register(offset);
        let raw = value;
        let value = kind.apply(self.peek(offset, time), value);
        let valid = match register {
            CTRL => {
                self.ctrl = value & 0xff_ffff;
                matches!(self.ctrl >> 12, ENABLE | DISABLE)
                    // 0xaa0 is the reset value, which the SDK writes back.
                    && matches!(self.ctrl & 0xfff, 0xaa0 | 0xfa4..=0xfa7)
            }
            FREQA | FREQB => {
                let bank = (register / 4 - 1) as usize;
                let random = if RP2350 && bank == 0 { RANDOMISED } else { 0 };
                let valid = value >> 16 == PASSWORD;
                self.drive[bank] = if valid {
                    value & (0xffff_7777 | random)
                } else {
                    0
                };
                valid
            }
            RANDOM => {
                self.seed = value;
                true
            }
            DORMANT_REG => {
                self.dormant = value == DORMANT;
                matches!(value, DORMANT | WAKE)
            }
            DIV => {
                let (pass, steps) = if RP2350 { (0xaa00, 256) } else { (0xaa0, 32) };
                self.div = value & if RP2350 { 0xffff } else { 0xfff };
                (pass..pass + steps).contains(&self.div)
            }
            PHASE => {
                self.phase = value & 0xfff;
                self.phase >> 4 == 0xaa
            }
            STATUS => {
                // The SDK clears the flag through the atomic clear alias.
                self.badwrite &= raw & BADWRITE == 0;
                true
            }
            COUNT => {
                let count = value & if RP2350 { 0xffff } else { 0xff };
                self.count_end = self.output.at(time) + u64::from(count);
                true
            }
            _ => true,
        };
        self.badwrite |= !valid;
        self.retime(time);
    }

    pub fn valid(&self) -> bool {
        self.output.valid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WriteKind::Normal;
    type Rp2040 = Rosc<125_000_000, false>;
    type Rp2350 = Rosc<150_000_000, true>;

    #[test]
    fn nominal_frequencies_after_a_reset() {
        assert_eq!(Rp2040::default().output_hz(), [6_500_000; 2]);
        assert_eq!(Rp2350::default().output_hz(), [11_000_000; 2]);
        assert_eq!(
            (Rp2040::RESET_HZ, Rp2350::RESET_HZ),
            (6_500_000, 11_000_000)
        );
        let mut a3 = Rp2350::default();
        a3.set_randomised(true, 0);
        assert_eq!((a3.peek(4, 0), a3.output_hz()[0]), (0x88, 11_000_000));
        for status in [Rp2040::default().peek(0x18, 0), a3.peek(0x1c, 0)] {
            assert_eq!(status, 0x8001_1000);
        }
    }

    #[test]
    fn range_drive_and_divider_scale_the_frequency() {
        let mut r = Rp2040::default();
        for (range, hz) in [
            (5, 8_666_666),
            (7, 13_000_000),
            (6, 26_000_000),
            (4, 6_500_000),
        ] {
            r.write(0, 0xfab << 12 | 0xfa0 | range, Normal, 0);
            assert_eq!(r.output_hz()[0], hz);
        }
        // One bit doubles the drive of every stage and three bits quadruple it.
        for (bits, hz) in [(0x1111, 13_000_000), (0x7777, 26_000_000)] {
            r.write(4, 0x9696 << 16 | bits, Normal, 0);
            r.write(8, 0x9696 << 16 | bits, Normal, 0);
            assert_eq!(r.output_hz()[0], hz);
        }
        // HIGH uses stages 4 to 7, which FREQB drives.
        r.write(0, 0xfab << 12 | 0xfa7, Normal, 0);
        r.write(4, 0x9696 << 16, Normal, 0);
        assert_eq!(r.output_hz()[0], 52_000_000);
        assert_eq!(r.peek(0x18, 0) & BADWRITE, 0);
        // Without the password all drive strengths go to zero.
        r.write(8, 0x7777, Normal, 0);
        assert_eq!((r.peek(8, 0), r.output_hz()[0]), (0, 13_000_000));
        for (div, divisor) in [(0xaa0, 32), (0xaa1, 1), (0xabf, 31), (0xac0, 31), (0, 31)] {
            r.write(0x10, div, Normal, 0);
            assert_eq!(r.output_hz()[0], 208_000_000 / divisor);
        }

        let mut r = Rp2350::default();
        r.write(0, 0xfab << 12 | 0xfa7, Normal, 0);
        // HIGH uses stages 0 to 3 of RP2350.
        r.write(8, 0x9696 << 16 | 0x7777, Normal, 0);
        assert_eq!(r.output_hz()[0], 22_000_000);
        for (div, divisor) in [(0xaa00, 256), (0xaa02, 2), (0xaaff, 255), (0xaa, 256)] {
            r.write(0x14, div, Normal, 0);
            assert_eq!(r.output_hz()[0], 176_000_000 / divisor);
        }
    }

    #[test]
    fn a_bad_write_stays_until_it_is_cleared() {
        for (offset, value) in [
            (0, 0xaa0),
            (4, 0),
            (8, 1),
            (0xc, 0),
            (0x10, 0xaa0 + 32),
            (0x14, 8),
        ] {
            let mut r = Rp2040::default();
            r.write(offset, value, Normal, 0);
            r.write(0x18, 0, Normal, 0);
            assert_eq!(r.peek(0x18, 0), 0x8101_1000, "{offset:#x}");
            r.write(0x18, BADWRITE, Normal, 0);
            assert_eq!(r.peek(0x18, 0), 0x8001_1000, "{offset:#x}");
        }
    }

    #[test]
    fn the_outputs_stop() {
        let mut r = Rp2040::default();
        r.write(0x14, 0xaa0, Normal, 0);
        assert_eq!(r.output_hz(), [6_500_000, 0]);
        r.write(0x14, 0x550, Normal, 0);
        assert_eq!(r.output_hz(), [6_500_000; 2]);
        let bit = r.read(0x1c, 0);
        r.write(0, 0xd1e << 12 | 0xfa4, Normal, 0);
        assert_eq!((r.output_hz(), r.peek(0x18, 0)), ([0; 2], BADWRITE));
        assert!((0..40).all(|_| r.read(0x1c, 0) == bit));
    }

    #[test]
    fn count_runs_down_at_the_output_frequency() {
        let mut r = Rp2040::default();
        r.write(0x20, 0x1ff, Normal, 1000);
        assert_eq!(r.peek(0x20, 1000), 0xff);
        // 13 cycles of 6.5 MHz last 2 µs.
        assert_eq!((r.peek(0x20, 1249), r.peek(0x20, 1250)), (0xf3, 0xf2));
        r.write(0x10, 0xaa8, Normal, 1250);
        assert_eq!(r.peek(0x20, 1500), 0xf2 - 26);
        r.write(0xc, DORMANT, Normal, 1500);
        r.defer(1500, 1_000_000);
        // 13 MHz after the change of the divider.
        assert_eq!((r.wake(), r.dormant()), (10, false));
        assert_eq!(r.peek(0x20, 1_001_500), 0xf2 - 26);
        assert_eq!(r.peek(0x20, 2_000_000), 0);

        let mut r = Rp2350::default();
        r.write(0x24, 0x1_2345, Normal, 0);
        assert_eq!(r.peek(0x24, 150), 0x2345 - 11);
    }
}
