//! Digital Bank 0 pad controls.
use mimop::board_io::PadDrive;

/// Effective pad controls, separate from software readback because RP2350
/// isolation freezes the controls. Bit vectors change only on writes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PadBank {
    pub ie: u64,
    pub od: u64,
    pub iso: u64,
    up: u64,
    down: u64,
    keep: u64,
    latched_out: u64,
    latched_oe: u64,
    pub mask: u64,
    level: u64,
    pub e9: bool,
}
impl PadBank {
    pub fn rp2040() -> Self {
        Self {
            ie: u64::MAX,
            od: 0,
            iso: 0,
            up: 0,
            // Reset value of PDE.
            down: u64::MAX,
            keep: 0,
            latched_out: 0,
            latched_oe: 0,
            mask: 0,
            level: 0,
            e9: false,
        }
    }
    pub fn rp2350() -> Self {
        Self {
            ie: 0,
            iso: (1 << 48) - 1,
            ..Self::rp2040()
        }
    }
    /// Isolates every RP2350 pad in its reset state (§9.7).
    pub fn reset_latches(&mut self) {
        *self = Self {
            mask: self.mask,
            level: self.level,
            e9: self.e9,
            ..Self::rp2350()
        };
    }
    pub fn external(&mut self, mask: u64, level: u64) {
        self.mask = mask;
        self.level = level & mask;
    }
    /// The pull resistor of a pad. A pad with both, the bus keeper, does not hold a wire.
    pub fn pull(&self, pin: u8) -> PadDrive {
        let bit = 1 << pin;
        if self.up & bit != 0 {
            PadDrive::PullUp
        } else if self.down & bit != 0 {
            PadDrive::PullDown
        } else {
            PadDrive::Floating
        }
    }
    pub fn configure(&mut self, pin: u32, cfg: u32, out: u64, oe: u64, previous: u64) {
        let bit = 1u64 << pin;
        let set = |word: &mut u64, yes: bool| *word = (*word & !bit) | if yes { bit } else { 0 };
        if cfg & 256 != 0 {
            if self.iso & bit == 0 {
                // §9.7: capture pre-write controls, including keeper polarity.
                set(&mut self.latched_out, out & bit != 0);
                set(&mut self.latched_oe, oe & !self.od & bit != 0);
                if self.keep & bit != 0 {
                    set(&mut self.up, previous & bit != 0);
                    set(&mut self.down, previous & bit == 0);
                    self.keep &= !bit;
                }
                self.iso |= bit;
            }
            return;
        }
        self.iso &= !bit;
        set(&mut self.ie, cfg & 64 != 0);
        set(&mut self.od, cfg & 128 != 0);
        set(&mut self.up, cfg & 12 == 8);
        set(&mut self.down, cfg & 12 == 4);
        set(&mut self.keep, cfg & 12 == 12);
    }
    pub fn drive(&self, out: u64, oe: u64) -> (u64, u64) {
        (
            (out & !self.iso) | (self.latched_out & self.iso),
            (oe & !(self.od | self.iso)) | (self.latched_oe & self.iso),
        )
    }
    pub fn floating(&self, previous: u64) -> u64 {
        // D.5.1: approximate crossing the undefined region on release
        // from high. A strong low or IE=0 breaks leakage; PDE alone cannot.
        let retain = self.keep | if self.e9 { self.ie } else { 0 };
        // No analog noise model: a floating pin without pulls defaults low.
        self.level | ((self.up | (previous & retain)) & !self.mask)
    }
    pub fn levels(&self, out: u64, oe: u64, previous: u64) -> u64 {
        let (out, oe) = self.drive(out, oe);
        (out & oe) | (self.floating(previous) & !oe)
    }
    pub fn history_dependent(&self) -> bool {
        self.keep != 0 || (self.e9 && self.ie != 0)
    }
    pub fn needs_precise_drive(&self, muxed: u64) -> bool {
        self.history_dependent()
            || (self.od | self.iso) & muxed != 0
            || self.iso & self.latched_oe != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RP2040 §§2.19.4, 2.19.6.3 and RP2350 §§9.6, 9.11.3.
    // Both reset to PDE=1, PUE=0. Only RP2040 starts with IE set.
    #[test]
    fn pulls_and_drive_priority() {
        let mut p = PadBank::rp2040();
        assert_eq!(p.floating(1) & 1, 0);
        for (cfg, previous, expected) in [(8, 0, 1), (4, 1, 0), (0, 1, 0), (12, 1, 1), (12, 0, 0)] {
            p.configure(0, cfg | 64, 0, 0, previous);
            assert_eq!(p.floating(previous) & 1, expected);
            for high in [0, 1] {
                p.external(1, high);
                assert_eq!(p.floating(previous) & 1, high);
                assert_eq!(p.levels(high ^ 1, 1, previous) & 1, high ^ 1);
            }
            p.external(0, 0);
        }
        p.configure(0, 0x88, 0, 0, 0);
        assert_eq!(p.levels(0, 1, 0) & 1, 1); // OD wins over OE
        assert_eq!(p.ie & 1, 0);
    }

    #[test]
    fn a2_leakage_requires_an_enabled_input_and_yields_to_strong_low() {
        let mut p = PadBank::rp2350();
        p.e9 = true;
        assert_eq!(p.floating(1), 0);
        p.configure(0, 0x44, 0, 0, 0);
        assert_eq!(p.floating(0), 0);
        assert_eq!(p.floating(1), 1);
        p.external(1, 0);
        assert_eq!(p.floating(1), 0);
        p.external(0, 0);
        p.configure(0, 4, 0, 0, 1);
        assert_eq!(p.floating(1), 0);
    }

    // RP2350 §9.7 freezes controls, not the return signal.
    #[test]
    fn isolation_latches_drive_and_input_enable() {
        let mut p = PadBank::rp2350();
        let bit = 1 << 47;
        assert_eq!(p.levels(bit, bit, 0) | p.ie, 0);
        p.configure(47, 0x48, 0, 0, 0);
        p.configure(47, 0x100, bit, bit, bit);
        assert!(p.needs_precise_drive(0));
        assert_eq!(p.levels(0, 0, 0) & p.ie, bit);
        p.configure(47, 0x44, 0, 0, 0);
        assert_eq!(p.levels(0, 0, bit), 0);
        p.configure(47, 0x144, 0, 0, 0);
        p.external(bit, bit);
        assert_eq!(p.levels(0, 0, 0) & p.ie, bit);
    }
}
