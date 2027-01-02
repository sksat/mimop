//! RM0433 §25.6–7. Unit indices count words, block offsets count bytes.
use super::*;
pub(super) const ISR: usize = 0;
pub(super) const IER: usize = 1;
pub(super) const CR: usize = 2;
pub(super) const CFGR: usize = 3;
pub(super) const CFGR2: usize = 4;
pub(super) const SMPR1: usize = 5;
pub(super) const SMPR2: usize = 6;
pub(super) const PCSEL: usize = 7;
pub(super) const LTR1: usize = 8;
pub(super) const HTR1: usize = 9;
pub(super) const SQR1: usize = 12;
pub(super) const SQR2: usize = 13;
pub(super) const SQR3: usize = 14;
pub(super) const SQR4: usize = 15;
pub(super) const DR: usize = 16;
pub(super) const JSQR: usize = 19;
pub(super) const OFR1: usize = 24;
pub(super) const OFR2: usize = 25;
pub(super) const OFR3: usize = 26;
pub(super) const OFR4: usize = 27;
pub(super) const JDR1: usize = 32;
pub(super) const JDR2: usize = 33;
pub(super) const JDR3: usize = 34;
pub(super) const JDR4: usize = 35;
pub(super) const AWD2CR: usize = 40;
pub(super) const AWD3CR: usize = 41;
pub(super) const LTR2: usize = 44;
pub(super) const HTR2: usize = 45;
pub(super) const LTR3: usize = 46;
pub(super) const HTR3: usize = 47;
pub(super) const DIFSEL: usize = 48;
pub(super) const CALFACT: usize = 49;
pub(super) const CALFACT2: usize = 50;
pub(super) const CSR: u32 = 0x300;
pub(super) const CCR: u32 = 0x308;
pub(super) const CDR: u32 = 0x30c;
pub(super) const CDR2: u32 = 0x310;

// ISR and IER
pub(super) const ADRDY: u32 = 1;
pub(super) const EOSMP: u32 = 1 << 1;
pub(super) const EOC: u32 = 1 << 2;
pub(super) const EOS: u32 = 1 << 3;
pub(super) const OVR: u32 = 1 << 4;
pub(super) const JEOC: u32 = 1 << 5;
pub(super) const JEOS: u32 = 1 << 6;
pub(super) const AWD1: u32 = 1 << 7;
pub(super) const AWD2: u32 = 1 << 8;
pub(super) const AWD3: u32 = 1 << 9;
pub(super) const JQOVF: u32 = 1 << 10;
pub(super) const LDORDY: u32 = 1 << 12;
pub(super) const INTERRUPTS: u32 =
    ADRDY | EOSMP | EOC | EOS | OVR | JEOC | JEOS | AWD1 | AWD2 | AWD3 | JQOVF;

// CR
pub(super) const ADEN: u32 = 1;
pub(super) const ADDIS: u32 = 1 << 1;
pub(super) const ADSTART: u32 = 1 << 2;
pub(super) const JADSTART: u32 = 1 << 3;
pub(super) const ADSTP: u32 = 1 << 4;
pub(super) const JADSTP: u32 = 1 << 5;
pub(super) const BOOST: u32 = 3 << 8;
pub(super) const ADCALLIN: u32 = 1 << 16;
pub(super) const LINCALRDYW: u32 = 63 << 22;
pub(super) const ADVREGEN: u32 = 1 << 28;
pub(super) const DEEPPWD: u32 = 1 << 29;
pub(super) const ADCALDIF: u32 = 1 << 30;
pub(super) const ADCAL: u32 = 1 << 31;
pub(super) const START: [u32; 2] = [ADSTART, JADSTART];
pub(super) const STARTS: u32 = ADSTART | JADSTART;
const CR_CONFIG: u32 = BOOST | ADCALLIN | LINCALRDYW | ADVREGEN | DEEPPWD | ADCALDIF;
const CR_MASK: u32 = CR_CONFIG | ADEN | ADDIS | STARTS | ADSTP | JADSTP | ADCAL;

// CFGR
pub(super) const DMNGT: u32 = 3;
pub(super) const DMA_ONE_SHOT: u32 = 1;
pub(super) const DFSDM: u32 = 2;
pub(super) const DMA_CIRCULAR: u32 = 3;
pub(super) const RES: u32 = 7 << 2;
pub(super) const EXTSEL: u32 = 31 << 5;
pub(super) const EXTEN: u32 = 3 << 10;
pub(super) const OVRMOD: u32 = 1 << 12;
pub(super) const CONT: u32 = 1 << 13;
pub(super) const AUTDLY: u32 = 1 << 14;
pub(super) const DISCEN: u32 = 1 << 16;
pub(super) const DISCNUM: u32 = 7 << 17;
pub(super) const JDISCEN: u32 = 1 << 20;
pub(super) const JQM: u32 = 1 << 21;
pub(super) const AWD1SGL: u32 = 1 << 22;
pub(super) const AWD1EN: u32 = 1 << 23;
pub(super) const JAWD1EN: u32 = 1 << 24;
pub(super) const JAUTO: u32 = 1 << 25;
pub(super) const AWD1CH: u32 = 31 << 26;
pub(super) const JQDIS: u32 = 1 << 31;
pub(super) const CFGR_MASK: u32 = DMNGT
    | RES
    | EXTSEL
    | EXTEN
    | OVRMOD
    | CONT
    | AUTDLY
    | DISCEN
    | DISCNUM
    | JDISCEN
    | JQM
    | AWD1SGL
    | AWD1EN
    | JAWD1EN
    | JAUTO
    | AWD1CH
    | JQDIS;

// CFGR2
pub(super) const ROVSE: u32 = 1;
pub(super) const JOVSE: u32 = 1 << 1;
pub(super) const OVSS: u32 = 15 << 5;
pub(super) const TROVS: u32 = 1 << 9;
pub(super) const ROVSM: u32 = 1 << 10;
pub(super) const RSHIFT1: u32 = 1 << 11;
pub(super) const RSHIFT2: u32 = 1 << 12;
pub(super) const RSHIFT3: u32 = 1 << 13;
pub(super) const RSHIFT4: u32 = 1 << 14;
pub(super) const OSVR: u32 = 1023 << 16;
pub(super) const LSHIFT: u32 = 15 << 28;
pub(super) const CFGR2_MASK: u32 =
    ROVSE | JOVSE | OVSS | TROVS | ROVSM | RSHIFT1 | RSHIFT2 | RSHIFT3 | RSHIFT4 | OSVR | LSHIFT;

// CCR
pub(super) const DUAL: u32 = 31;
pub(super) const DELAY: u32 = 15 << 8;
pub(super) const DAMDF: u32 = 3 << 14;
pub(super) const CKMODE: u32 = 3 << 16;
pub(super) const PRESC: u32 = 15 << 18;
pub(super) const VREFEN: u32 = 1 << 22;
pub(super) const TSEN: u32 = 1 << 23;
pub(super) const VBATEN: u32 = 1 << 24;
const INTERNAL_SOURCES: u32 = VREFEN | TSEN | VBATEN;
pub(super) const CCR_MASK: u32 = DUAL | DELAY | DAMDF | CKMODE | PRESC | INTERNAL_SOURCES;

// JSQR
pub(super) const JL: u32 = 3;
pub(super) const JEXTSEL: u32 = 31 << 2;
pub(super) const JEXTEN: u32 = 3 << 7;

pub(super) const OFFSET_CH: u32 = 31 << 26;
pub(super) const SQR1_L: u32 = 15;
pub(super) const CALFACT_S: u32 = 0x7ff;
pub(super) const CALFACT_D: u32 = CALFACT_S << 16;
pub(super) const THRESHOLD_MASK: u32 = 0x3ffffff;
pub(super) const SSATE: u32 = 1 << 31;
pub(super) const OFFSET_MASK: u32 = 0x3ffffff;
pub(super) const CHANNEL_MASK: u32 = 0xfffff;

pub(super) fn field(value: u32, mask: u32) -> u32 {
    (value & mask) >> mask.trailing_zeros()
}

fn mask(i: usize) -> u32 {
    match i {
        ISR | IER => INTERRUPTS,
        CR => CR_MASK,
        CFGR => CFGR_MASK,
        CFGR2 => CFGR2_MASK,
        SMPR1 | SMPR2 | CALFACT2 => 0x3fffffff,
        PCSEL | AWD2CR | AWD3CR | DIFSEL => CHANNEL_MASK,
        LTR1 | HTR1 | LTR2..=HTR3 => THRESHOLD_MASK,
        SQR1 => 0x1f7df7cf,
        SQR2 | SQR3 => 0x1f7df7df,
        SQR4 => 0x7df,
        JSQR => 0xfbefbfff,
        OFR1 | OFR2 | OFR3 | OFR4 => !0,
        CALFACT => CALFACT_S | CALFACT_D,
        _ => 0,
    }
}
fn decode(b: Block, o: u32) -> Result<(usize, usize), &'static str> {
    let i = b.units().start + (o / 256) as usize;
    let k = (o % 256 / 4) as usize;
    if !o.is_multiple_of(4)
        || !b.units().contains(&i)
        || mask(k) == 0 && !matches!(k, DR | JDR1 | JDR2 | JDR3 | JDR4)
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
            CSR => Ok(b.units().enumerate().fold(0, |v, (j, i)| {
                v | (self.units[i].r[ISR] & INTERRUPTS) << (16 * j)
            })),
            CCR => Ok(c.ccr),
            CDR if b as usize == 0 && self.packed() => {
                let lo = self.units[0].data_read(DR);
                let hi = self.units[1].data_read(DR);
                Ok(if c.ccr & DAMDF == DAMDF {
                    (lo & 255) | ((hi & 255) << 8)
                } else {
                    (lo & 65535) | (hi << 16)
                })
            }
            CDR2 if b as usize == 0 && self.cdr2_enabled() => {
                let i = usize::from(c.cdr2_slave);
                if self.units[i].r[ISR] & EOC != 0 {
                    self.common[0].cdr2_slave = i == 0;
                }
                Ok(self.units[i].data_read(DR))
            }
            CDR | CDR2 => Err("unsupported ADC dual data"),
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
        if o == CCR {
            let locked = b.units().fold(0, |mut locked, i| {
                let cr = self.units[i].r[CR];
                if cr & (ADEN | ADCAL | ADSTART) != 0 {
                    locked |= CKMODE | PRESC | DELAY | DUAL;
                }
                if cr & ADSTART != 0 {
                    locked |= DAMDF;
                }
                // Embassy selects internal inputs after ADEN. Relax §25.7
                // for these three bits until either group starts.
                if cr & STARTS != 0 {
                    locked |= INTERNAL_SOURCES;
                }
                locked
            });
            let old = c.ccr;
            let limit = update(&mut c.ccr, v, lanes & CCR_MASK, locked);
            if (old ^ c.ccr) & (DUAL | DAMDF) != 0 {
                c.cdr2_slave = false;
            }
            return Ok(limit);
        }
        if matches!(o, CSR | CDR | CDR2) {
            return Ok(None);
        }
        let (i, k) = decode(b, o)?;
        let u = &mut self.units[i];
        let cr = u.r[CR];
        let reg = cr & ADSTART != 0;
        let inj = cr & JADSTART != 0;
        if k == JSQR && u.r[CFGR] & JQDIS == 0 {
            if u.queue.full() {
                u.r[ISR] |= JQOVF;
                return Ok(None);
            }
            let mut context = u.r[JSQR];
            update(&mut context, v, lanes & mask(k), 0);
            if context & JEXTEN == 0 {
                return Err("ADC injected queue requires hardware trigger");
            }
            let mut trial = u.clone();
            trial.r[JSQR] = context;
            trial.source(1)?;
            let mut missing = false;
            if inj {
                missing = trial.check_context(i, c)?;
            }
            u.queue.push(&mut u.r[JSQR], context);
            return Ok(missing.then_some(Limit::MissingPcsel));
        }
        let locked = match k {
            ISR => {
                u.r[ISR] &= !(v & lanes & INTERRUPTS);
                if v & lanes & EOC != 0 {
                    u.take_head();
                } else {
                    u.acknowledge();
                }
                return Ok(None);
            }
            CR => {
                let mut next = u.clone();
                let mut limit = next.command(i, c, self.hz, v & lanes, lanes)?;
                let mode = c.ccr & DUAL;
                let paired = match mode {
                    1..=3 => STARTS | ADSTP | JADSTP,
                    5 | 9 => JADSTART | JADSTP,
                    6 | 7 => ADSTART | ADSTP,
                    _ => 0,
                };
                let cmd = v & lanes & paired & !cr;
                if i == 0 && cmd != 0 {
                    let mut slave = self.units[1].clone();
                    if slave.r[CR] & ADEN == 0 {
                        return Err("unsupported ADC dual mode");
                    }
                    let shared = CONT | AUTDLY | DISCEN | DISCNUM | JDISCEN | JQM | JAUTO;
                    let fields = shared
                        | if matches!(mode, 5 | 9) {
                            0
                        } else {
                            EXTSEL | EXTEN
                        };
                    slave.r[CFGR] = (slave.r[CFGR] & !fields) | (next.r[CFGR] & fields);
                    if !matches!(mode, 6 | 7) {
                        let fields = JEXTSEL | JEXTEN;
                        slave.r[JSQR] = (slave.r[JSQR] & !fields) | (next.r[JSQR] & fields);
                    }
                    if cmd & ADSTART != 0 {
                        slave.slave_delay = if matches!(mode, 3 | 7) {
                            next.interleaved_delay(c.ccr)?
                        } else {
                            0
                        };
                    }
                    if cmd & JADSTART != 0 && matches!(mode, 2 | 9) && next.r[JSQR] & JEXTEN == 0 {
                        return Err("ADC alternate mode requires injected hardware trigger");
                    }
                    let other = slave.command(1, c, self.hz, cmd, paired)?;
                    limit = limit.or(other);
                    if cmd & JADSTART != 0 {
                        c.alternate_slave = false;
                    }
                    self.units[1] = slave;
                }
                self.units[i] = next;
                return Ok(limit);
            }
            IER => {
                if reg && inj {
                    !0
                } else if reg {
                    !(JEOC | JEOS | JQOVF)
                } else if inj {
                    !(EOSMP | EOC | EOS | OVR)
                } else {
                    0
                }
            }
            CFGR => {
                if reg && inj {
                    !0
                } else if reg {
                    !(JDISCEN | JQM | JAWD1EN)
                } else if inj {
                    !(EXTSEL | EXTEN | OVRMOD | CONT | DISCEN | DISCNUM | AWD1EN)
                } else {
                    0
                }
            }
            CFGR2 if !reg && inj => ROVSE | JOVSE,
            SQR1..=SQR4 if !reg => 0,
            JSQR if !inj => 0,
            DIFSEL if cr & (ADCAL | ADEN) != 0 => !0,
            CALFACT | CALFACT2 if cr & ADEN == 0 => !0,
            _ if reg || inj => !0,
            _ => 0,
        };
        let old = u.r[k];
        let report = update(&mut u.r[k], v, lanes & mask(k), locked);
        // A replacement sequence cannot inherit a partial discontinuous scan.
        if old != u.r[k] {
            if k == CFGR2
                && inj
                && let Err(reason) = u.check_format()
            {
                u.r[k] = old;
                return Err(reason);
            }
            match k {
                SQR1..=SQR4 => u.clear_rank(0),
                JSQR => u.clear_rank(1),
                CFGR if (old ^ u.r[k]) & JQDIS != 0 => {
                    u.queue.flush(&mut u.r[JSQR], true);
                    u.clear_rank(1);
                }
                CFGR2 if !reg => u.clear_rank(0),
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
        match field(self.r[CFGR], RES) {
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
        let mut locked = if old & (ADEN | ADCAL) != 0 {
            DEEPPWD | ADVREGEN | ADCALLIN | ADCALDIF
        } else {
            0
        };
        if old & ADEN == 0 || old & STARTS != 0 {
            locked |= LINCALRDYW
        }
        if old & STARTS != 0 {
            locked |= BOOST
        }
        let mut limit = update(&mut self.r[CR], v, lanes & CR_CONFIG, locked);
        // §25.4.6 gives entry into deep power-down priority over ADVREGEN.
        if old & DEEPPWD == 0 && self.r[CR] & DEEPPWD != 0 {
            self.r[CR] &= !ADVREGEN;
        }
        let cr = self.r[CR];
        let changed = (old ^ cr) & LINCALRDYW;
        if changed.count_ones() > 1 {
            return Err("multiple ADC LINCALRDYW toggles");
        }
        if changed != 0 {
            let i = changed.trailing_zeros() as usize - LINCALRDYW.trailing_zeros() as usize;
            if cr & changed != 0 {
                self.linear[i] = self.r[CALFACT2] & if i == 5 { 1023 } else { 0x3fffffff }
            } else {
                self.r[CALFACT2] = self.linear[i]
            }
        }
        if cr & DEEPPWD != 0 {
            if cr & ADVREGEN != 0 {
                return Err("ADC ADVREGEN requires DEEPPWD cleared");
            }
            self.r[CALFACT] = 0;
            self.r[CALFACT2] = 0;
            self.linear = [0; 6];
            self.r[CR] &= !LINCALRDYW;
        }
        if cr & ADVREGEN == 0 {
            self.r[ISR] &= !LDORDY;
            self.begin(Phase::Idle, 0)
        } else if old & ADVREGEN == 0 {
            self.begin(Phase::Ldo, 1)
        }
        if v & ADDIS != 0 {
            if old & (ADEN | STARTS) != ADEN {
                return Ok(Some(Limit::Locked));
            }
            self.r[CR] &= !ADEN;
            self.flush_injected();
            self.scan = Scan::default();
            self.awd_out = 0;
            self.r[DR] = 0;
            self.r[ISR] &= !(ADRDY | EOC);
            self.begin(Phase::Idle, 0);
            return Ok(limit);
        }
        for j in 0..2 {
            if v & [ADSTP, JADSTP][j] != 0 {
                if old & START[j] == 0 {
                    limit = Some(Limit::Locked)
                } else {
                    if j == 0 && self.r[CFGR] & JAUTO != 0 {
                        self.abort(1);
                    }
                    if j == 1 {
                        self.flush_injected();
                    }
                    self.abort(j);
                    self.r[CR] &= !START[j]
                }
            }
        }
        let cmd = v & !old & (ADCAL | ADEN | STARTS);
        if cmd & STARTS != 0 && (old & ADEN == 0 || self.phase == Phase::Enable) {
            return Err("ADC start before ADRDY");
        }
        if cmd & ADCAL != 0 && (cr | v) & ADEN != 0 {
            return Err("ADCAL requires ADEN cleared");
        }
        if cmd & ADEN != 0 && old & ADCAL != 0 {
            return Err("ADEN during ADCAL");
        }
        if cmd != 0 {
            if self.r[ISR] & LDORDY == 0 {
                return Err("ADC regulator not ready before ADCAL/ADEN");
            }
            let (n, d) = c.rate()?;
            if hz as u128 * d as u128 > (12_500_000u128 << (field(cr, BOOST))) * n as u128 {
                limit = Some(Limit::Boost)
            }
            if cmd & ADCAL != 0 {
                self.r[CR] |= ADCAL;
                self.begin(
                    Phase::Calibration,
                    if cr & ADCALLIN != 0 {
                        LINEAR_CAL_HALF_CYCLES
                    } else {
                        CAL_HALF_CYCLES
                    },
                )
            } else if cmd & ADEN != 0 {
                self.r[CR] |= ADEN;
                self.begin(Phase::Enable, enable_half_cycles(self.bits()?))
            } else {
                limit = limit.or(self.arm(i, c, cmd)?);
            }
        }
        Ok(limit)
    }

    pub(super) fn valid_registers(&self) -> bool {
        self.r.iter().enumerate().all(|(k, v)| {
            let allowed = match k {
                ISR => LDORDY | INTERRUPTS,
                CR => mask(CR) & !(ADDIS | ADSTP | JADSTP),
                DR | JDR1 | JDR2 | JDR3 | JDR4 => !0,
                _ => mask(k),
            };
            v & !allowed == 0
        }) && self
            .queue
            .valid(self.r[JSQR], self.r[CFGR] & JQDIS == 0, |v| {
                v & !mask(JSQR) == 0 && v & JEXTEN != 0 && field(v, JEXTSEL) <= 20
            })
            && self.linear.iter().all(|&v| v < 1 << 30)
            && self.linear[5] < 1024
    }
}
pub(crate) const LINEAR: [u32; 6] = [1; 6];
