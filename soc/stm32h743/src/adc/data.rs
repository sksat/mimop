//! RM0433 §25.4.27, §25.4.30–31.
use super::*;
impl Adc {
    /// ADCy_AWDx_OUT (RM0433 §25.4.30), three bits for each ADC.
    pub(crate) fn watchdog_outputs(&self) -> u32 {
        self.units.iter().rev().fold(0, |word, u| {
            let enabled = u32::from(u.r[CFGR] & (AWD1EN | JAWD1EN) != 0)
                | u32::from(u.r[AWD2CR] != 0) << 1
                | u32::from(u.r[AWD3CR] != 0) << 2;
            word << 3 | u32::from(u.awd_out) & enabled
        })
    }
}
impl Unit {
    pub(super) fn check_format(&self) -> Result<(), &'static str> {
        let os = self.r[CFGR2];
        if field(os, OVSS) > 11 {
            return Err("unsupported ADC OVSS");
        }
        // Table 220 takes precedence over the forced-mode descriptions.
        if os & ROVSE != 0
            && ((os & (JOVSE | TROVS) != 0 && os & ROVSM == 0)
                || os & (JOVSE | TROVS) == (JOVSE | TROVS))
        {
            return Err("unsupported ADC oversampling combination");
        }
        for i in 0..4 {
            let sat = self.r[OFR1 + i] & SSATE != 0;
            let shift = os & (RSHIFT1 << i) != 0;
            if (sat || shift)
                && (sat && shift || os & (ROVSE | JOVSE) != 0 || !matches!(self.bits()?, 8 | 16))
            {
                return Err("unsupported ADC offset format");
            }
        }
        Ok(())
    }
    pub(super) fn result(&mut self, ch: u32, j: usize, sum: u32) -> u32 {
        let os = self.r[CFGR2];
        let over = os & [ROVSE, JOVSE][j] != 0;
        let cfg = self.r[CFGR];
        let gap = 16 - self.scan.bits;
        let compare = if over { sum } else { sum << gap };
        let watch =
            cfg & [AWD1EN, JAWD1EN][j] != 0 && (cfg & AWD1SGL == 0 || field(cfg, AWD1CH) == ch);
        for (i, (enabled, k)) in [
            (watch, LTR1),
            (self.r[AWD2CR] & (1 << ch) != 0, LTR2),
            (self.r[AWD3CR] & (1 << ch) != 0, LTR3),
        ]
        .into_iter()
        .enumerate()
        {
            if !enabled {
                continue;
            }
            let outside = compare < self.r[k] || compare > self.r[k + 1];
            if outside {
                self.r[ISR] |= [AWD1, AWD2, AWD3][i]
            }
            self.awd_out = self.awd_out & !(1 << i) | u8::from(outside) << i;
        }
        let mut value = sum as i64;
        for i in 0..4 {
            let ofr = self.r[OFR1 + i];
            let offset = ofr & OFFSET_MASK;
            if offset == 0 || field(ofr, OFFSET_CH) != ch {
                continue;
            }
            // Table 215 encodes offset in left-aligned units.
            value -= (offset >> gap) as i64;
            if ofr & SSATE != 0 {
                let sign = 1i64 << (self.scan.bits - 1);
                value = value.clamp(-sign, sign - 1);
            }
            value >>= field(os, RSHIFT1 << i);
            break;
        }
        let shift = field(os, OVSS);
        if over && shift > 0 {
            value = (value + (1 << (shift - 1))) >> shift
        }
        (value as u32) << field(os, LSHIFT)
    }
}
