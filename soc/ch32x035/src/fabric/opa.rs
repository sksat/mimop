use super::*;
const LOCK: u32 = 1 << 31;
const POS: [[usize; 2]; 3] = [[67, 0], [12, 11], [13, 14]];
const NEG: [[usize; 2]; 3] = [[51, 23], [22, 51], [2, 51]];
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Analog {
    pub(super) ctrl: [u32; 2],
    key: [bool; 2],
    pub(super) extra: [u32; 12],
}
const EXTRA: [usize; 12] = [11, 12, 13, 14, 22, 23, 27, 28, 30, 31, 32, 67];
impl Default for Analog {
    fn default() -> Self {
        Self {
            ctrl: [0x81d801d8, LOCK],
            key: [false; 2],
            extra: [0; 12],
        }
    }
}
impl Fabric {
    pub(super) fn analog_access(&mut self, off: u32, w: Option<u32>) -> Result<u32, String> {
        let a = &mut self.amplifiers;
        match off {
            12 | 16 if w.is_some() => {
                let i = ((off - 12) / 4) as usize;
                match (std::mem::take(&mut a.key[i]), w) {
                    (false, Some(0x45670123)) => a.key[i] = true,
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
                                    || cfg & 32 == 0
                                    || !(3..=6).contains(&(cfg >> 6 & 7)))
                            {
                                return Err("unsupported OPA input or external feedback".into());
                            }
                        }
                    } else if v & !(LOCK | 0x3def) != 0 {
                        return Err("unsupported CMP hysteresis or reserved bits".into());
                    }
                    a.ctrl[i] = v;
                    self.resolve()?;
                }
                Ok(self.amplifiers.ctrl[i])
            }
            _ => Err(format!("unsupported analog register {off:#x}")),
        }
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
        let pin = *[[24, 32, 28], [7, 27, 31]][i].get((cfg >> 3 & 3) as usize)?;
        let out = [[3, 29], [4, 2]][i][(cfg >> 1 & 1) as usize];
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
        let p = POS[i][(cfg >> 3 & 1) as usize];
        let n = NEG[i][(cfg >> 2 & 1) as usize];
        Some(self.mv(p) > self.amplified(n).unwrap_or_else(|| self.mv(n)))
    }
}
impl crate::System {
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
        if self.bus.amplifiers.ctrl[1] & 0x421 != 0 {
            self.bus.now = self.now;
            self.bus.sync();
            self.bus.resolve()?;
            self.bus.external_change(&mut self.hart.pfic);
        }
        Ok(())
    }
}
