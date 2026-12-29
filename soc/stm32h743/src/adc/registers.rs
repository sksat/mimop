//! RM0433 §25.6–7. Unit indices count words, block offsets count bytes.
use super::*;
pub(super) const CR: usize = 2;
pub(super) const CFG: usize = 3;
pub(super) const CAL: u32 = 1 << 31;
pub(super) const DEEP: u32 = 1 << 29;
pub(super) const REG: u32 = 1 << 28;
pub(super) const LINEAR: u32 = 63 << 22;
pub(super) const LDO: u32 = 1 << 12;

fn mask(i: usize) -> u32 {
    match i {
        0 | 1 => 0x7ff,
        2 => 0xffc1033f,
        3 => 0xffff7fff,
        4 => 0xf3ff7fe3,
        5 | 6 | 50 => 0x3fffffff,
        7 | 40 | 41 | 48 => 0xfffff,
        8 | 9 | 44..=47 => 0x3ffffff,
        12 => 0x1f7df7cf,
        13 | 14 => 0x1f7df7df,
        15 => 0x7df,
        19 => 0xfbefbfff,
        24..=27 => !0,
        49 => 0x7ff07ff,
        _ => 0,
    }
}
fn decode(b: Block, o: u32) -> Result<(usize, usize), &'static str> {
    let i = b.units().start + (o / 256) as usize;
    let k = (o % 256 / 4) as usize;
    if !o.is_multiple_of(4) || !b.units().contains(&i) || mask(k) == 0 && !matches!(k, 16 | 32..=35)
    {
        return Err("unknown ADC register");
    }
    Ok((i, k))
}
impl Adc {
    pub fn peek(&self, b: Block, o: u32, now: Tick) -> Result<u32, &'static str> {
        let mut a = self.clone();
        a.read(b, o, now)
    }
    pub fn read(&mut self, b: Block, o: u32, now: Tick) -> Result<u32, &'static str> {
        self.sync(now);
        let c = &self.common[b as usize];
        if !c.clocks.bus {
            return Ok(0);
        }
        match o {
            0x300 => Ok(b
                .units()
                .enumerate()
                .fold(0, |v, (j, i)| v | (self.units[i].r[0] & 2047) << (16 * j))),
            0x308 => Ok(c.ccr),
            0x30c | 0x310 => Err("unsupported ADC dual data"),
            _ => {
                let (i, k) = decode(b, o)?;
                let u = &mut self.units[i];
                Ok(u.data_read(k))
            }
        }
    }
    /// Aligned byte offset and bit mask of the written lanes.
    pub fn write(&mut self, b: Block, o: u32, v: u32, lanes: u32, now: Tick) -> Write {
        self.sync(now);
        let c = &mut self.common[b as usize];
        if !c.clocks.bus {
            return Ok(None);
        }
        if o == 0x308 {
            let locked = b.units().fold(0, |bits, i| {
                let cr = self.units[i].r[CR];
                // Embassy enables internal sources after ADEN. Relax §25.7
                // for those bits only, until either group starts.
                let sources = 7 << 22;
                let locked = if cr & 4 != 0 {
                    !0
                } else if cr & (CAL | 1) != 0 {
                    !(0xc000 | sources)
                } else {
                    0
                };
                bits | locked | if cr & 8 != 0 { sources } else { 0 }
            });
            return Ok(update(&mut c.ccr, v, lanes & 0x1ffcf1f, locked));
        }
        if matches!(o, 0x300 | 0x30c | 0x310) {
            return Ok(None);
        }
        let (i, k) = decode(b, o)?;
        let u = &mut self.units[i];
        let cr = u.r[CR];
        let reg = cr & 4 != 0;
        let inj = cr & 8 != 0;
        if k == 19 && !inj && u.r[CFG] & CAL == 0 && (v ^ u.r[19]) & lanes & mask(k) != 0 {
            return Err("unsupported ADC injected queue");
        }
        let locked = match k {
            0 => {
                u.r[0] &= !(v & lanes & 2047);
                u.acknowledge();
                return Ok(None);
            }
            CR => {
                let mut next = u.clone();
                let limit = next.command(i, c, self.hz, v & lanes, lanes)?;
                *u = next;
                return Ok(limit);
            }
            1 => {
                if reg && inj {
                    !0
                } else if reg {
                    !0x460
                } else if inj {
                    !0x1e
                } else {
                    0
                }
            }
            CFG => {
                if reg && inj {
                    !0
                } else if reg {
                    !0x1300000
                } else if inj {
                    !0x8f3fe0
                } else {
                    0
                }
            }
            4 if !reg && inj => 3,
            12..=15 if !reg => 0,
            19 if !inj => 0,
            48 if cr & (CAL | 1) != 0 => !0,
            49 | 50 if cr & 1 == 0 => !0,
            _ if reg || inj => !0,
            _ => 0,
        };
        let old = u.r[k];
        let report = update(&mut u.r[k], v, lanes & mask(k), locked);
        // A replacement sequence cannot inherit a partial discontinuous scan.
        if old != u.r[k] {
            if k == 4
                && inj
                && let Err(reason) = u.check_format()
            {
                u.r[k] = old;
                return Err(reason);
            }
            match k {
                12..=15 => u.clear_rank(0),
                19 => u.clear_rank(1),
                4 if !reg => u.clear_rank(0),
                _ => {}
            }
        }
        Ok(report)
    }
}
fn update(dst: &mut u32, v: u32, mask: u32, locked: u32) -> Option<Limit> {
    let diff = (*dst ^ v) & mask;
    *dst ^= diff & !locked;
    (diff & locked != 0).then_some(Limit::Locked)
}
impl Unit {
    pub(super) fn bits(&self) -> Result<u32, &'static str> {
        match self.r[CFG] >> 2 & 7 {
            0 => Ok(16),
            1 | 5 => Ok(14),
            2 | 6 => Ok(12),
            3 => Ok(10),
            7 => Ok(8),
            _ => Err("reserved ADC RES"),
        }
    }
    fn command(&mut self, i: usize, c: &Common, hz: u32, v: u32, lanes: u32) -> Write {
        let old = self.r[CR];
        let mut locked = if old & (1 | CAL) != 0 {
            DEEP | REG | 65536 | 1 << 30
        } else {
            0
        };
        if old & 1 == 0 || old & 12 != 0 {
            locked |= LINEAR
        }
        if old & 12 != 0 {
            locked |= 768
        }
        let mut limit = update(&mut self.r[CR], v, lanes & 0x7fc10300, locked);
        // §25.4.6 gives entry into deep power-down priority over ADVREGEN.
        if old & DEEP == 0 && self.r[CR] & DEEP != 0 {
            self.r[CR] &= !REG;
        }
        let cr = self.r[CR];
        let changed = (old ^ cr) & LINEAR;
        if changed.count_ones() > 1 {
            return Err("multiple ADC LINCALRDYW toggles");
        }
        if changed != 0 {
            let i = changed.trailing_zeros() as usize - 22;
            if cr & changed != 0 {
                self.linear[i] = self.r[50] & if i == 5 { 1023 } else { 0x3fffffff }
            } else {
                self.r[50] = self.linear[i]
            }
        }
        if cr & DEEP != 0 {
            if cr & REG != 0 {
                return Err("ADC ADVREGEN requires DEEPPWD cleared");
            }
            self.r[49] = 0;
            self.r[50] = 0;
            self.linear = [0; 6];
            self.r[CR] &= !LINEAR;
        }
        if cr & REG == 0 {
            self.r[0] &= !LDO;
            self.begin(Phase::Idle, 0)
        } else if old & REG == 0 {
            self.begin(Phase::Ldo, 1)
        }
        if v & 2 != 0 {
            if old & 13 != 1 {
                return Ok(Some(Limit::Locked));
            }
            self.r[CR] &= !1;
            self.scan = Scan::default();
            self.r[16] = 0;
            self.r[0] &= !1;
            self.begin(Phase::Idle, 0);
            return Ok(limit);
        }
        for j in 0..2 {
            if v & (16 << j) != 0 {
                if old & (4 << j) == 0 {
                    limit = Some(Limit::Locked)
                } else {
                    self.abort(j);
                    self.r[CR] &= !(4 << j)
                }
            }
        }
        let cmd = v & !old & (CAL | 13);
        if cmd & 12 != 0 && (old & 1 == 0 || self.phase == Phase::Enable) {
            return Err("ADC start before ADRDY");
        }
        if cmd & CAL != 0 && (cr | v) & 1 != 0 {
            return Err("ADCAL requires ADEN cleared");
        }
        if cmd & 1 != 0 && old & CAL != 0 {
            return Err("ADEN during ADCAL");
        }
        if cmd != 0 {
            if self.r[0] & LDO == 0 {
                return Err("ADC regulator not ready before ADCAL/ADEN");
            }
            let (n, d) = c.rate()?;
            if hz as u128 * d as u128 > (12_500_000u128 << (cr >> 8 & 3)) * n as u128 {
                limit = Some(Limit::Boost)
            }
            if cmd & CAL != 0 {
                self.r[CR] |= CAL;
                self.begin(
                    Phase::Calibration,
                    if cr & 65536 != 0 { 330020 } else { 2560 },
                )
            } else if cmd & 1 != 0 {
                self.r[CR] |= 1;
                self.begin(Phase::Enable, 4 + self.bits()?)
            } else {
                limit = limit.or(self.arm(i, c, cmd)?);
            }
        }
        Ok(limit)
    }
}

impl Unit {
    pub(super) fn valid_registers(&self) -> bool {
        self.r.iter().enumerate().all(|(k, v)| {
            let allowed = match k {
                0 => LDO | 1023,
                CR => mask(CR) & !0x32,
                16 | 32..=35 => !0,
                _ => mask(k),
            };
            v & !allowed == 0
        }) && self.linear.iter().all(|&v| v < 1 << 30)
            && self.linear[5] < 1024
    }
}
