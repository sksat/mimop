use super::*;

pub(super) const ADC: u32 = 512;
const START: u32 = 1 << 22;
const DIVIDERS: [u32; 16] = [
    0, 1, 257, 19, 20, 53, 38, 55, 56, 73, 74, 91, 92, 109, 110, 127,
];
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Adc {
    status: u32,
    ctl: u32,
    config: u32,
    sample: [u32; 2],
    channel: u32,
    clock: u32,
    result: u32,
    pub(super) pending: Option<(u64, u32)>,
}
impl Default for Adc {
    fn default() -> Self {
        Self {
            status: 0,
            ctl: 0,
            config: 0,
            sample: [0; 2],
            channel: 0,
            clock: 3,
            result: 0,
            pending: None,
        }
    }
}
impl Adc {
    pub(super) fn due(&self) -> u64 {
        self.pending.map_or(u64::MAX, |p| p.0)
    }
    pub(super) fn request(&self) -> bool {
        self.config & 256 != 0 && self.status & 2 != 0
    }
    pub(super) fn read_data(&mut self) -> u32 {
        self.status &= !2;
        self.result
    }
    pub(super) fn irq(&self) -> bool {
        self.status & 2 != 0 && self.ctl & 32 != 0
    }
    pub(crate) fn event(&mut self, now: u64) {
        if let Some((due, value)) = self.pending
            && due <= now
        {
            self.result = value;
            self.pending = None;
            self.status |= 2;
        }
    }
}
impl Fabric {
    pub(super) fn adc_access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or_default();
        let adc = &mut self.adc;
        let reg = match a {
            0 => {
                if w.is_some() {
                    adc.status &= v;
                }
                return Ok(adc.status);
            }
            4 if v & !32 == 0 => &mut adc.ctl,
            8 if v & !(0x1e0901 | START) == 0 => {
                if v & START != 0 {
                    if v & 0x1e0001 != 0x1e0001 || adc.pending.is_some() {
                        return Err(format!("ADC1 software trigger {v:#x}"));
                    }
                    let c = adc.channel as usize;
                    let sample = adc.sample[c / 10] >> (3 * (c % 10)) & 7;
                    // The reset encoding is absent from the RM divider table.
                    let div = if adc.clock == 3 {
                        4
                    } else {
                        DIVIDERS
                            .iter()
                            .position(|&x| x == adc.clock)
                            .ok_or("ADC1 divider")? as u64
                            + 1
                    };
                    let mut mv = self.analog[c].unwrap_or(0);
                    if self.g8u6 && c == 10 {
                        mv = if self.pads[1][9].high { mv / 2 } else { 0 };
                    }
                    let result = (mv.min(3300) * 4095 + 1650) / 3300;
                    adc.pending = Some((
                        self.cycles + (17 + u64::from(sample)) * div,
                        if v & 2048 != 0 { result << 4 } else { result },
                    ));
                    adc.status |= 16;
                }
                if w.is_some() {
                    adc.config = v & !START;
                }
                return Ok(adc.config);
            }
            12 if v <= 4095 => &mut adc.sample[1],
            16 if v < 1 << 30 => &mut adc.sample[0],
            44 | 48 if v == 0 => return Ok(0),
            52 if v < 14 => &mut adc.channel,
            76 if w.is_none() => {
                return Ok(adc.read_data());
            }
            80 if v == 3 || DIVIDERS.contains(&v) => &mut adc.clock,
            _ => return Err(format!("unsupported ADC1 +{a:#x} {w:x?}")),
        };
        if w.is_some() {
            *reg = v;
        }
        Ok(*reg)
    }
}

impl Adc {
    pub(super) fn valid(&self) -> bool {
        self.channel < 14
            && (self.clock == 3 || DIVIDERS.contains(&self.clock))
            && self.status & !18 == 0
            && self.ctl & !32 == 0
            && self.config & !0x1e0901 == 0
            && self.result <= 65535
    }
}
