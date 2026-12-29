//! RM0433 §25.4.27, §25.4.30–31.
use super::*;
impl Unit {
    pub(super) fn check_format(&self) -> Result<(), &'static str> {
        let os = self.r[4];
        if os >> 5 & 15 > 10 {
            return Err("unsupported ADC OVSS");
        }
        // Table 220 takes precedence over the forced-mode descriptions.
        if os & 1 != 0 && ((os & 0x202 != 0 && os & 1024 == 0) || os & 0x202 == 0x202) {
            return Err("unsupported ADC oversampling combination");
        }
        for i in 0..4 {
            let sat = self.r[24 + i] >> 31 != 0;
            let shift = os & (2048 << i) != 0;
            if (sat || shift) && (sat && shift || os & 3 != 0 || !matches!(self.bits()?, 8 | 16)) {
                return Err("unsupported ADC offset format");
            }
        }
        Ok(())
    }
    pub(super) fn result(&mut self, ch: u32, j: usize, sum: u32) -> u32 {
        let os = self.r[4];
        let over = os & (1 << j) != 0;
        let cfg = self.r[CFG];
        let gap = 16 - self.scan.bits;
        let compare = if over { sum } else { sum << gap };
        let watch = cfg & (1 << (23 + j)) != 0 && (cfg & (1 << 22) == 0 || cfg >> 26 & 31 == ch);
        for (i, (enabled, k)) in [
            (watch, 8),
            (self.r[40] & (1 << ch) != 0, 44),
            (self.r[41] & (1 << ch) != 0, 46),
        ]
        .into_iter()
        .enumerate()
        {
            if enabled && (compare < self.r[k] || compare > self.r[k + 1]) {
                self.r[0] |= 128 << i
            }
        }
        let mut value = sum as i64;
        for i in 0..4 {
            let ofr = self.r[24 + i];
            let offset = ofr & 0x3ffffff;
            if offset == 0 || ofr >> 26 & 31 != ch {
                continue;
            }
            // Table 215 encodes offset in left-aligned units.
            value -= (offset >> gap) as i64;
            if ofr >> 31 != 0 {
                let sign = 1i64 << (self.scan.bits - 1);
                value = value.clamp(-sign, sign - 1);
            }
            value >>= os >> (11 + i) & 1;
            break;
        }
        let shift = os >> 5 & 15;
        if over && shift > 0 {
            value = (value + (1 << (shift - 1))) >> shift
        }
        (value as u32) << (os >> 28)
    }
}
