//! Independent STM32F1 converters (RM0008 §11). Deadlines are HCLK ticks.
use mimop::time::Tick;
use serde::{Deserialize, Serialize};
pub mod reg {
    pub const SR: u32 = 0x00;
    pub const CR1: u32 = 0x04;
    pub const CR2: u32 = 0x08;
    pub const SMPR1: u32 = 0x0c;
    pub const SMPR2: u32 = 0x10;
    pub const JOFR1: u32 = 0x14;
    pub const JOFR2: u32 = 0x18;
    pub const JOFR3: u32 = 0x1c;
    pub const JOFR4: u32 = 0x20;
    pub const HTR: u32 = 0x24;
    pub const LTR: u32 = 0x28;
    pub const SQR1: u32 = 0x2c;
    pub const SQR2: u32 = 0x30;
    pub const SQR3: u32 = 0x34;
    pub const JSQR: u32 = 0x38;
    pub const JDR1: u32 = 0x3c;
    pub const JDR2: u32 = 0x40;
    pub const JDR3: u32 = 0x44;
    pub const JDR4: u32 = 0x48;
    pub const DR: u32 = 0x4c;
}
use reg::*;
const AWD: u32 = 1;
const EOC: u32 = 2;
const JEOC: u32 = 4;
const JSTRT: u32 = 1 << 3;
const STRT: u32 = 1 << 4;
const EOCIE: u32 = 1 << 5;
const AWDIE: u32 = 1 << 6;
const JEOCIE: u32 = 1 << 7;
const SCAN: u32 = 1 << 8;
const AWDSGL: u32 = 1 << 9;
const JAUTO: u32 = 1 << 10;
const DISCEN: u32 = 1 << 11;
const JDISCEN: u32 = 1 << 12;
const JAWDEN: u32 = 1 << 22;
const AWDEN: u32 = 1 << 23;
const ADON: u32 = 1;
const CONT: u32 = 2;
const CAL: u32 = 4;
const RSTCAL: u32 = 8;
const DMA: u32 = 1 << 8;
const ALIGN: u32 = 1 << 11;
const JEXTTRIG: u32 = 1 << 15;
const EXTTRIG: u32 = 1 << 20;
const JSWSTART: u32 = 1 << 21;
const SWSTART: u32 = 1 << 22;
const TSVREFE: u32 = 1 << 23;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Compare(usize, usize),
    Exti(u8),
    Software,
    Timer(mimop_stm32_common::ip::tim::trgo::Source),
}
use Trigger::*;

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Group {
    Regular(u8),
    // An interrupted rank loses its sample and starts again after JEOC.
    Injected { rank: u8, resume: Option<u8> },
}
use Group::*;

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Phase {
    Idle,
    Calibration,
    Sampling(Group, u8),
    Converting(Group, u8, u16),
}
use Phase::*;

#[derive(Clone, Serialize, Deserialize)]
pub struct Adc {
    alternate: bool,
    slow: bool,
    second: bool,
    regs: [u32; 20],
    phase: Phase,
    due: Option<Tick>,
    paused: Option<Tick>,
    divider: u64,
    overclock: bool,
    request: bool,
    regular_cursor: u8,
    injected_cursor: u8,
}
type Status = Result<(), &'static str>;
impl Adc {
    pub(crate) fn freeze(&mut self, dt: u64) {
        if self.paused.is_none()
            && let Some(t) = &mut self.due
        {
            t.0 = t.0.saturating_add(dt);
        }
    }
    pub fn new(second: bool) -> Self {
        let mut adc = Self {
            alternate: false,
            slow: false,
            second,
            regs: [0; 20],
            phase: Idle,
            due: None,
            paused: Some(Tick(0)),
            divider: 2,
            overclock: false,
            request: false,
            regular_cursor: 0,
            injected_cursor: 0,
        };
        adc.set(HTR, 4095);
        adc
    }

    pub fn writable_mask(&self, o: u32) -> u32 {
        match o {
            SR => 31,
            CR1 if self.second => 0xc0ffff,
            CR1 => 0xcfffff,
            CR2 if self.second => 0xfef90f & !(DMA | TSVREFE),
            CR2 => 0xfef90f,
            SMPR1 | SQR1 => 0xffffff,
            SMPR2 | SQR2 | SQR3 => 0x3fffffff,
            JOFR1 | JOFR2 | JOFR3 | JOFR4 | HTR | LTR => 4095,
            JSQR => 0x3fffff,
            _ => 0,
        }
    }

    pub fn peek(&self, o: u32) -> u32 {
        self.regs.get((o / 4) as usize).copied().unwrap_or(0)
    }

    fn set(&mut self, o: u32, v: u32) {
        self.regs[(o / 4) as usize] = v
    }

    pub(crate) fn read(&mut self, o: u32) -> u32 {
        if o == DR {
            self.set(SR, self.peek(SR) & !EOC);
            self.request = false;
        }
        self.peek(o)
    }

    pub(crate) fn next_event(&self) -> Option<Tick> {
        if self.paused.is_none() {
            self.due
        } else {
            None
        }
    }

    pub(crate) fn irq(&self) -> bool {
        let sr = self.peek(SR);
        let cr = self.peek(CR1);
        self.paused.is_none()
            && ((sr & EOC != 0 && cr & EOCIE != 0)
                || (sr & AWD != 0 && cr & AWDIE != 0)
                || (sr & JEOC != 0 && cr & JEOCIE != 0))
    }

    pub(crate) fn dma_request(&self) -> bool {
        self.paused.is_none() && self.request
    }

    pub(crate) fn clock(
        &mut self,
        now: Tick,
        enabled: bool,
        divider: u64,
        overclock: bool,
    ) -> Status {
        if enabled {
            if let Some(at) = self.paused.take()
                && let Some(t) = &mut self.due
            {
                t.0 += now.0 - at.0;
            }
        } else {
            self.paused.get_or_insert(now);
        }
        if self.due.is_some() && (self.divider != divider || self.overclock != overclock) {
            return Err("unsupported: ADC clock change during conversion or calibration");
        }
        self.divider = divider;
        self.overclock = overclock;
        Ok(())
    }

    pub(crate) fn trigger(&self, injected: bool) -> Option<Trigger> {
        let cr = self.peek(CR2);
        use mimop_stm32_common::ip::tim::trgo::Source::{Cc, Trgo};
        if injected && cr & JEXTTRIG != 0 {
            Some(match cr >> 12 & 7 {
                1 => Compare(0, 3),
                3 => Compare(1, 0),
                4 => Compare(2, 3),
                6 => Exti(15),
                7 => Software,
                0 => Timer(Trgo(0)),
                2 => Timer(Trgo(1)),
                5 => Timer(Trgo(3)),
                _ => unreachable!(),
            })
        } else if !injected && cr & EXTTRIG != 0 {
            Some(match cr >> 17 & 7 {
                ch @ 0..=2 => Timer(Cc(0, ch as usize)),
                3 => Timer(Cc(1, 1)),
                4 => Timer(Trgo(2)),
                5 => Timer(Cc(3, 3)),
                6 => Exti(11),
                7 => Software,
                _ => unreachable!(),
            })
        } else {
            None
        }
    }

    pub(crate) fn armed(&self) -> bool {
        self.paused.is_none() && self.peek(CR2) & ADON != 0
    }

    pub(crate) fn check_triggers(&self, mapr: u32) -> Status {
        for injected in [false, true] {
            let remap = 1 << (17 + 2 * self.second as u32 + (!injected) as u32);
            if matches!(self.trigger(injected), Some(Exti(_))) && mapr & remap != 0 {
                return Err("unsupported: ADC TIM8 TRGO remap");
            }
        }
        if self.peek(CR1) & JAUTO != 0 && self.peek(CR2) & JEXTTRIG != 0 {
            return Err("unsupported: ADC JAUTO with JEXTTRIG");
        }
        Ok(())
    }

    pub(crate) fn write(
        &mut self,
        o: u32,
        value: u32,
        lanes: u32,
        now: Tick,
        mapr: u32,
        starts: &mut [bool; 2],
    ) -> Status {
        let mask = self.writable_mask(o);
        if mask == 0 {
            return Ok(());
        }
        let old = self.peek(o);
        let v = crate::merge(old, value, lanes, mask);
        if o == SR {
            self.set(SR, old & v);
            return Ok(());
        }
        if o == CR1 {
            if (v >> 16) & 15 > 9 {
                return Err("unsupported: ADC dual mode");
            }
            if (v ^ old) & 0xf0000 != 0 {
                self.alternate = false;
                self.slow = false;
            }
            let modes = v & (DISCEN | JDISCEN | JAUTO);
            if modes.count_ones() > 1 || (v & DISCEN != 0 && self.peek(CR2) & CONT != 0) {
                return Err("unsupported: conflicting ADC discontinuous modes");
            }
        }
        if o == CR2 && v & CONT != 0 && self.peek(CR1) & DISCEN != 0 {
            return Err("unsupported: ADC discontinuous mode");
        }
        if v != old {
            if matches!(o, SQR1 | SQR2 | SQR3)
                || (o == CR1 && (old ^ v) & (SCAN | DISCEN | 7 << 13) != 0)
            {
                self.regular_cursor = 0;
            }
            if o == JSQR || (o == CR1 && (old ^ v) & (SCAN | JDISCEN) != 0) {
                self.injected_cursor = 0;
            }
        }
        self.set(o, v);
        if v != old
            && let Sampling(group, _) | Converting(group, _, _) = &mut self.phase
        {
            // RM0008 §11.3.3: a change resets the conversion and starts the new group.
            let restart = match (o, &mut *group) {
                (SQR1 | SQR2 | SQR3, Regular(rank)) | (JSQR, Injected { rank, .. }) => {
                    *rank = 0;
                    true
                }
                (
                    SQR1 | SQR2 | SQR3,
                    Injected {
                        resume: Some(r), ..
                    },
                ) => {
                    *r = 0;
                    false
                }
                _ => false,
            };
            if restart {
                let group = *group;
                return self.begin(group, now);
            }
        }
        if matches!(o, CR1 | CR2) {
            self.check_triggers(mapr)?;
        }
        if o != CR2 {
            return Ok(());
        }
        if v & DMA == 0 {
            self.request = false;
        }
        let commands = CAL | RSTCAL | SWSTART | JSWSTART;
        self.set(CR2, v & !(SWSTART | JSWSTART));
        if v & ADON == 0 {
            self.regular_cursor = 0;
            self.injected_cursor = 0;
            self.slow = false;
            self.alternate = false;
            self.phase = Idle;
            self.due = None;
            self.request = false;
            self.set(CR2, v & !commands);
            return Ok(());
        }
        let calibration = v & (CAL | RSTCAL);
        if calibration != 0 {
            if !matches!(self.phase, Idle | Calibration)
                || calibration == (CAL | RSTCAL)
                || (matches!(self.phase, Calibration) && old & (CAL | RSTCAL) != calibration)
                || v & (SWSTART | JSWSTART) != 0
            {
                return Err("unsupported: ADC overlapping calibration");
            }
            if matches!(self.phase, Idle) {
                self.phase = Calibration;
                self.due = Some(Tick(now.0 + 83 * self.divider));
            }
            return Ok(());
        }
        if matches!(self.phase, Calibration) {
            return Err("unsupported: ADC calibration interrupted");
        }
        if old & ADON == 0 {
            return Ok(());
        }
        // §11.12.3: only a write touching ADON with all other bits unchanged retriggers.
        if (lanes & ADON != 0 && old == v)
            || (v & SWSTART != 0 && self.trigger(false) == Some(Software))
        {
            starts[0] = true;
        }
        if v & JSWSTART != 0 && self.trigger(true) == Some(Software) {
            starts[1] = true;
        }
        Ok(())
    }

    fn dual(&self) -> u32 {
        self.peek(CR1) >> 16 & 15
    }

    pub(crate) fn pair_start(pair: &mut [Self; 2], i: usize, injected: bool, now: Tick) -> Status {
        let [master, slave] = pair;
        let mode = master.dual();
        let linked = if injected {
            matches!(mode, 1..=5 | 9)
        } else {
            matches!(mode,1..=4|6..=8)
        };
        if i == 1 {
            return slave.start(injected, now);
        }
        if !linked || !slave.armed() || slave.trigger(injected).is_none() {
            return master.start(injected, now);
        }
        if injected {
            if matches!(mode, 2 | 9) {
                let target = master.alternate;
                master.alternate = !target;
                return if target {
                    slave.start(true, now)
                } else {
                    master.start(true, now)
                };
            }
            slave.start(true, now)?;
            return master.start(true, now);
        }
        if !matches!(master.phase, Idle) || !matches!(slave.phase, Idle) {
            return Ok(());
        }
        let delay = match mode {
            3 | 7 => 7,
            4 | 8 => 14,
            _ => 0,
        };
        for adc in [&mut *master, &mut *slave] {
            adc.slow = delay == 14;
            if adc.slow && (adc.peek(CR2) & CONT != 0 || adc.peek(SQR1) >> 20 != 0) {
                return Err("unsupported: slow interleaved ADC scan or continuous mode");
            }
        }
        slave.start(false, now)?;
        master.start(false, Tick(now.0 + delay * master.divider))
    }

    pub(crate) fn pack(pair: &mut [Self; 2]) {
        let [master, slave] = pair;
        if matches!(master.dual(),1..=4|6..=8) {
            master.set(DR, (master.peek(DR) & 0xffff) | (slave.peek(DR) << 16));
        }
    }

    pub(crate) fn start(&mut self, injected: bool, now: Tick) -> Status {
        if !self.armed() || matches!(self.phase, Calibration) {
            return Ok(());
        }
        let group = match (injected, self.phase) {
            (false, Idle) => Regular(self.regular_cursor),
            (true, Idle) => Injected {
                rank: self.injected_cursor,
                resume: None,
            },
            (true, Sampling(Regular(r), _) | Converting(Regular(r), _, _)) => Injected {
                rank: self.injected_cursor,
                resume: Some(r),
            },
            _ => return Ok(()),
        };
        self.begin(group, now)
    }

    fn begin(&mut self, group: Group, now: Tick) -> Status {
        if self.overclock {
            return Err("unsupported: ADCCLK exceeds 14 MHz");
        }
        let (flag, ch) = match group {
            Regular(rank) => (
                STRT,
                self.peek(SQR3 - 4 * u32::from(rank / 6)) >> (5 * (rank % 6)) & 31,
            ),
            Injected { rank, .. } => {
                // RM0008 §11: short sequences end at JSQ4, but results start at JDR1.
                let jsqr = self.peek(JSQR);
                (
                    JSTRT,
                    jsqr >> (5 * (3 - (jsqr >> 20) + u32::from(rank))) & 31,
                )
            }
        };
        if ch > 17 {
            return Err("unsupported: ADC channel above 17");
        }
        self.set(SR, self.peek(SR) | flag);
        let smp = self.peek(if ch < 10 { SMPR2 } else { SMPR1 }) >> (3 * (ch % 10)) & 7;
        // ADCPRE is even, so each ADC half-cycle is an integral HCLK count.
        let half_cycles = [3, 15, 27, 57, 83, 111, 143, 479][smp as usize];
        self.phase = Sampling(group, ch as u8);
        self.due = Some(Tick(now.0 + half_cycles * (self.divider / 2)));
        Ok(())
    }

    pub(crate) fn advance(&mut self, now: Tick, voltage: impl FnOnce(u8) -> u32) -> Status {
        self.due = None;
        match std::mem::replace(&mut self.phase, Idle) {
            Idle => {}
            Calibration => {
                self.set(CR2, self.peek(CR2) & !(CAL | RSTCAL));
                self.set(DR, 0);
            }
            Sampling(group, ch) => {
                let mv = match ch {
                    16 | 17 if self.peek(CR2) & TSVREFE == 0 => 0,
                    _ => voltage(ch),
                };
                let raw = ((mv * 4095 + 1650) / 3300) as u16;
                self.phase = Converting(group, ch, raw);
                self.due = Some(Tick(now.0 + 25 * (self.divider / 2)));
            }
            Converting(group, ch, raw) => self.finish(group, ch, u32::from(raw), now)?,
        }
        Ok(())
    }

    fn finish(&mut self, group: Group, ch: u8, raw: u32, now: Tick) -> Status {
        let cr = self.peek(CR1);
        let left = self.peek(CR2) & ALIGN != 0;
        let watchdog = match group {
            Regular(_) => AWDEN,
            Injected { .. } => JAWDEN,
        };
        if cr & watchdog != 0
            && (cr & AWDSGL == 0 || cr & 31 == u32::from(ch))
            && (raw < self.peek(LTR) || raw > self.peek(HTR))
        {
            self.set(SR, self.peek(SR) | AWD);
        }
        let next = match group {
            Regular(rank) => {
                self.set(DR, if left { raw << 4 } else { raw });
                self.set(SR, self.peek(SR) | EOC);
                self.request = self.peek(CR2) & DMA != 0;
                if self.slow {
                    // RM0008 §11.9.4 repeats each aperture every 28 clocks.
                    let smp = self.peek(if ch < 10 { SMPR2 } else { SMPR1 }) >> (3 * (ch % 10)) & 7;
                    let elapsed = match smp {
                        0 => 14,
                        1 => 20,
                        2 => 26,
                        _ => {
                            return Err(
                                "unsupported: slow interleaved ADC sample exceeds 14 clocks",
                            );
                        }
                    };
                    return self.begin(Regular(0), Tick(now.0 + (28 - elapsed) * self.divider));
                }
                if cr & SCAN != 0 && u32::from(rank) < self.peek(SQR1) >> 20 {
                    let count = 1 + ((cr >> 13) & 7) as u8;
                    if cr & DISCEN != 0 && (rank + 1).is_multiple_of(count) {
                        self.regular_cursor = rank + 1;
                        None
                    } else {
                        Some(Regular(rank + 1))
                    }
                } else {
                    self.regular_cursor = 0;
                    let resume = (self.peek(CR2) & CONT != 0).then_some(0);
                    if cr & JAUTO != 0 {
                        Some(Injected { rank: 0, resume })
                    } else {
                        resume.map(Regular)
                    }
                }
            }
            Injected { rank, resume } => {
                let offset = 4 * u32::from(rank);
                let signed = raw.wrapping_sub(self.peek(JOFR1 + offset));
                self.set(
                    JDR1 + offset,
                    (if left { signed << 3 } else { signed }) & 0xffff,
                );
                if cr & SCAN != 0 && u32::from(rank) < self.peek(JSQR) >> 20 {
                    if cr & JDISCEN != 0 {
                        self.injected_cursor = rank + 1;
                        resume.map(Regular)
                    } else {
                        Some(Injected {
                            rank: rank + 1,
                            resume,
                        })
                    }
                } else {
                    self.injected_cursor = 0;
                    self.set(SR, self.peek(SR) | JEOC | EOC);
                    resume.map(Regular)
                }
            }
        };
        if let Some(next) = next {
            self.begin(next, now)?;
        }
        Ok(())
    }

    pub(crate) fn valid(&self, second: bool, now: Tick) -> bool {
        let group_ok = match self.phase {
            Idle | Calibration => true,
            Sampling(g, _) | Converting(g, _, _) => match g {
                Regular(r) => r < 16,
                Injected { rank, resume } => rank <= 3 && resume.is_none_or(|r| r < 16),
            },
        };
        self.second == second
            && self.dual() <= 9
            && group_ok
            && u32::from(self.regular_cursor) <= self.peek(SQR1) >> 20
            && u32::from(self.injected_cursor) <= self.peek(JSQR) >> 20
            && matches!(
                self.divider,
                2 | 4 | 6 | 8 | 12 | 16 | 24 | 32 | 48 | 64 | 96 | 128
            )
            && self.peek(JSQR) <= 0x3fffff
            && self.peek(SQR1) <= 0xffffff
            && self.paused.is_none_or(|t| t <= now)
            && self.due.is_none_or(|t| t > self.paused.unwrap_or(now))
            && self.due.is_some() != matches!(self.phase, Idle)
    }
}
