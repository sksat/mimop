use super::*;
const LOCK: u32 = 1 << 31;
const POS: [[usize; 2]; 3] = [[67, 0], [12, 11], [13, 14]];
const NEG: [[usize; 2]; 3] = [[51, 23], [22, 51], [2, 51]];
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Analog {
    pub(super) ctrl: [u32; 2],
    key: [bool; 3],
    cfg: u32,
    interval: u32,
    rank: [usize; 2],
    next: Option<u64>,
    pub(super) band: u32,
    level: [bool; 3],
    pub(super) extra: [u32; 12],
}
const EXTRA: [usize; 12] = [11, 12, 13, 14, 22, 23, 27, 28, 30, 31, 32, 67];
impl Default for Analog {
    fn default() -> Self {
        Self {
            ctrl: [0x81d801d8, LOCK],
            key: [false; 3],
            cfg: 128,
            interval: 0,
            rank: [0; 2],
            next: None,
            band: 0,
            level: [false; 3],
            extra: [0; 12],
        }
    }
}
impl Fabric {
    pub(super) fn analog_access(&mut self, off: u32, w: Option<u32>) -> Result<u32, String> {
        let a = &mut self.amplifiers;
        match off {
            0 | 2 => {
                if let Some(v) = w {
                    if a.cfg & 128 != 0 {
                        return Err("OPA poll locked".into());
                    }
                    if off == 0 && v < 32768 {
                        a.cfg = v & 4095 | a.cfg & v & 0x7000;
                    } else if off == 2 && v < 8192 && v & 1536 != 1536 && v & 6144 != 6144 {
                        a.interval = v;
                    } else {
                        return Err("reserved OPA polling setting".into());
                    }
                    a.rank = [0; 2];
                    a.next =
                        (a.cfg & 3 != 0).then(|| self.now + 48 * u64::from(1 + (a.interval & 511)));
                    self.resolve()?;
                }
                Ok(if off == 0 {
                    self.amplifiers.cfg
                } else {
                    self.amplifiers.interval & 511
                })
            }
            12 | 16 | 20 if w.is_some() => {
                let i = ((off - 12) / 4) as usize;
                match (std::mem::take(&mut a.key[i]), w) {
                    (false, Some(0x45670123)) => a.key[i] = true,
                    (true, Some(0xcdef89ab)) if i == 2 => a.cfg &= !128,
                    (true, Some(0xcdef89ab)) => a.ctrl[i] &= !LOCK,
                    _ => return Err("invalid analog unlock sequence".into()),
                }
                Ok(0)
            }
            4 | 8 => {
                let i = (off / 4 - 1) as usize;
                if let Some(v) = w {
                    if a.ctrl[i] & LOCK != 0 {
                        return Err("analog register locked".into());
                    }
                    if i == 0 {
                        if v & !(LOCK | 0x1fb01fb) != 0 {
                            return Err("reserved OPA bits".into());
                        }
                        for cfg in [v, v >> 16] {
                            if cfg & 1 != 0
                                && (cfg & 24 == 24
                                    || cfg & 32 != 0 && !(2..=6).contains(&(cfg >> 6 & 7))
                                    || cfg & 32 == 0 && cfg >> 6 & 7 > 1)
                            {
                                return Err("unsupported OPA input selection".into());
                            }
                        }
                    } else if v & !(LOCK | 0x7fff) != 0 {
                        return Err("reserved CMP bits".into());
                    }
                    a.ctrl[i] = v;
                    self.resolve()?;
                }
                Ok(self.amplifiers.ctrl[i])
            }
            _ => Err(format!("unsupported analog register {off:#x}")),
        }
    }
    pub(super) fn opa_lines(&self, p: &mut Pfic) {
        let c = self.amplifiers.cfg;
        p.line(48, c & (c >> 4) & 0x700 != 0);
        p.line(2, c & 2048 != 0 && c & 0x3000 != 0);
    }
    pub(super) fn opa_brake(&self, t: usize) -> bool {
        let c = self.amplifiers.cfg;
        let i = t ^ ((c >> 6 & 1) as usize);
        c & (4 << i) != 0 && self.opa_high(i)
    }
    fn opa_high(&self, i: usize) -> bool {
        self.pga(i).is_some_and(|(_, mv)| mv >= 1650)
    }
    fn opa_reset(&self) -> bool {
        (0..2).any(|i| self.amplifiers.cfg & (16 << i) != 0 && self.opa_high(i))
    }
    pub(super) fn opa_due(&self) -> u64 {
        if self.amplifiers.cfg & 48 != 0 && self.opa_reset() {
            return self.cycles;
        }
        self.amplifiers.next.map_or(u64::MAX, |t| {
            self.last
                .saturating_add(t.saturating_sub(self.sync_tick).div_ceil(self.div()))
        })
    }
    pub(super) fn opa_event(&mut self) -> Result<bool, String> {
        if let Some(t) = self.amplifiers.next
            && self.now >= t
        {
            for i in 0..2 {
                if self.amplifiers.cfg & (1 << i) == 0 {
                    continue;
                }
                let high = self.opa_high(i);
                let a = &mut self.amplifiers;
                if high {
                    a.cfg |= 4096 << i;
                }
                let length = 1 + (a.interval >> (9 + i * 2) & 3) as usize;
                a.rank[i] = (a.rank[i] + 1) % length;
            }
            let a = &mut self.amplifiers;
            a.cfg |= 0x4000;
            a.next = Some(t + 48 * u64::from(1 + (a.interval & 511)));
            self.resolve()?;
        }
        Ok(self.opa_reset())
    }
    fn mv(&self, pin: usize) -> u32 {
        let ch = match pin {
            0..=7 => pin,
            24 | 25 => pin - 16,
            51 => 13,
            _ => return self.amplifiers.extra[EXTRA.iter().position(|&p| p == pin).unwrap()],
        };
        self.analog[ch].unwrap_or(0)
    }
    fn pga(&self, i: usize) -> Option<(usize, u32)> {
        let cfg = self.amplifiers.ctrl[0] >> (16 * i);
        if cfg & 1 == 0 {
            return None;
        }
        let rank = if self.amplifiers.cfg & (1 << i) != 0 {
            self.amplifiers.rank[i]
        } else {
            (cfg >> 3 & 3) as usize
        };
        let pin = *[[24, 32, 28], [7, 27, 31]][i].get(rank)?;
        let out = [[3, 29], [4, 2]][i][(cfg >> 1 & 1) as usize];
        let n = (cfg >> 6 & 7) as usize;
        if n <= 1 {
            let neg = [[6, 30], [5, 25]][i][n];
            return Some((out, if self.mv(pin) > self.mv(neg) { 3300 } else { 0 }));
        }
        if n == 2 {
            return Some((
                out,
                (16 * i64::from(self.mv(pin)) - 15 * i64::from(self.mv(1))).clamp(0, 3300) as u32,
            ));
        }
        let gain = *[0, 0, 0, 4, 8, 16, 32, 0].get((cfg >> 6 & 7) as usize)?;
        Some((out, self.mv(pin).saturating_mul(gain).min(3300)))
    }
    pub(super) fn amplified(&self, c: usize) -> Option<u32> {
        if self.amplifiers.ctrl[0] & 0x10001 == 0 {
            return None;
        }
        (0..2)
            .filter_map(|i| self.pga(i))
            .find(|&(out, _)| out == c)
            .map(|(_, mv)| mv)
    }
    pub(super) fn cmp(&self, i: usize, pad: bool) -> Option<bool> {
        let cfg = self.amplifiers.ctrl[1] >> (5 * i);
        if cfg & 3 != 1 + 2 * u32::from(pad) {
            return None;
        }
        Some(self.amplifiers.level[i])
    }
    pub(super) fn update_cmp(&mut self) {
        if self.amplifiers.ctrl[1] & 0x421 == 0 {
            return;
        }
        for i in 0..3 {
            let cfg = self.amplifiers.ctrl[1] >> (5 * i);
            if cfg & 1 == 0 {
                self.amplifiers.level[i] = false;
                continue;
            }
            let p = POS[i][(cfg >> 3 & 1) as usize];
            let n = NEG[i][(cfg >> 2 & 1) as usize];
            let diff =
                i64::from(self.mv(p)) - i64::from(self.amplified(n).unwrap_or_else(|| self.mv(n)));
            let band = i64::from(self.amplifiers.band);
            if cfg & 16 == 0 || diff.abs() > band {
                self.amplifiers.level[i] = diff > 0;
            }
        }
    }
}
impl crate::System {
    /// Set the distance from equality to either switching threshold when HYEN is set.
    pub fn set_cmp_hysteresis_mv(&mut self, half_width: u32) -> Result<(), String> {
        self.bus.amplifiers.band = half_width;
        self.analog_change()
    }
    /// Ideal PGA output at the selected pin, in millivolts.
    pub fn opa_output_mv(&self, opa: u8) -> Option<u32> {
        if !(1..=2).contains(&opa) {
            return None;
        }
        self.bus.pga(usize::from(opa - 1)).map(|(_, mv)| mv)
    }
    /// Inputs without an ADC channel use the package pin name.
    pub fn set_analog_pin_mv(&mut self, port: PortId, pin: usize, mv: u32) -> Result<(), String> {
        if pin >= 24 {
            return Err("invalid pin".into());
        }
        let i = EXTRA
            .iter()
            .position(|&p| p == 24 * port as usize + pin)
            .ok_or("expected dedicated analog input")?;
        self.bus.amplifiers.extra[i] = mv;
        self.analog_change()
    }
    pub(crate) fn analog_change(&mut self) -> Result<(), String> {
        if self.bus.amplifiers.ctrl[1] & 0x421 != 0 || self.bus.amplifiers.cfg & 60 != 0 {
            self.bus.now = self.now;
            self.bus.sync();
            self.bus.resolve()?;
            self.bus.external_change(&mut self.hart.pfic);
        }
        Ok(())
    }
}
