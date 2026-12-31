//! STM32 RTC v2. The bus supplies oscillator cycles and owns the EXTI routing.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy)]
pub struct Capabilities {
    pub backup_words: u32,
    pub tampers: u8,
    pub option_mask: u32,
    pub extended_tamper: bool,
}
pub const H7: Capabilities = Capabilities {
    backup_words: 32,
    tampers: 3,
    option_mask: 3,
    extended_tamper: true,
};
pub const L476: Capabilities = H7;
pub const F411: Capabilities = Capabilities {
    backup_words: 20,
    tampers: 2,
    option_mask: 0,
    extended_tamper: false,
};
pub const F446: Capabilities = F411;

impl Capabilities {
    pub fn implemented(self, offset: u32) -> bool {
        offset.is_multiple_of(4)
            && offset < BKP0R + self.backup_words * 4
            && offset != 0x18
            && (offset != OR || self.option_mask != 0)
    }
}

pub const TR: u32 = 0x00;
pub const DR: u32 = 0x04;
pub const CR: u32 = 0x08;
pub const ISR: u32 = 0x0c;
pub const PRER: u32 = 0x10;
pub const WUTR: u32 = 0x14;
pub const ALRMAR: u32 = 0x1c;
pub const ALRMBR: u32 = 0x20;
pub const WPR: u32 = 0x24;
pub const SSR: u32 = 0x28;
pub const SHIFTR: u32 = 0x2c;
pub const TSTR: u32 = 0x30;
pub const TSDR: u32 = 0x34;
pub const TSSSR: u32 = 0x38;
pub const CALR: u32 = 0x3c;
pub const TAMPCR: u32 = 0x40;
pub const ALRMASSR: u32 = 0x44;
pub const ALRMBSSR: u32 = 0x48;
pub const OR: u32 = 0x4c;
pub const BKP0R: u32 = 0x50;
const BKP31R: u32 = 0xcc;

const INIT: u32 = 128;
const INITF: u32 = 64;
const RSF: u32 = 32;
const BYPASS: u32 = 32;
const FMT: u32 = 64;
const WUTF: u32 = 1 << 10;
const WUTE: u32 = 1024;
const TSE: u32 = 1 << 11;
const TSF: u32 = 2048;
const RECALPF: u32 = 65536;
const WINDOW: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Calendar {
    tr: u32,
    dr: u32,
    ss: u32,
}
fn dec(x: u32) -> u32 {
    (x >> 4) * 10 + (x & 15)
}
fn bcd(x: u32) -> u32 {
    x / 10 * 16 + x % 10
}
fn hour(tr: u32, fmt: bool) -> u32 {
    let h = dec((tr >> 16) & 63);
    if fmt {
        h % 12 + 12 * ((tr >> 22) & 1)
    } else {
        h
    }
}
fn encode_hour(h: u32, fmt: bool) -> u32 {
    if fmt {
        bcd((h + 11) % 12 + 1) << 16 | (h / 12) << 22
    } else {
        bcd(h) << 16
    }
}
fn month_days(y: u32, m: u32) -> u32 {
    match m {
        2 => 28 + u32::from(y.is_multiple_of(4)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
impl Calendar {
    fn day(&mut self) {
        let mut y = dec(self.dr >> 16) % 100;
        let mut m = dec(self.dr >> 8 & 31).clamp(1, 12);
        let mut d = dec(self.dr & 63).max(1);
        let wd = (self.dr >> 13 & 7).max(1);
        d += 1;
        if d > month_days(y, m) {
            d = 1;
            if m == 12 {
                m = 1;
                y = (y + 1) % 100;
            } else {
                m += 1;
            }
        }
        self.dr = bcd(y) << 16 | (wd % 7 + 1) << 13 | bcd(m) << 8 | bcd(d);
    }
    fn seconds(self, fmt: bool) -> u32 {
        hour(self.tr, fmt) * 3600 + dec(self.tr >> 8 & 127) * 60 + dec(self.tr & 127)
    }
    fn advance(&mut self, seconds: u64, fmt: bool) {
        if seconds == 0 {
            return;
        }
        let t = u64::from(self.seconds(fmt)) + seconds;
        let days = t.div_euclid(86400);
        // Seven centuries repeat both the two-digit date and the weekday.
        for _ in 0..days % (36525 * 7) {
            self.day();
        }
        let s = t.rem_euclid(86400) as u32;
        self.tr = encode_hour(s / 3600, fmt) | bcd(s / 60 % 60) << 8 | bcd(s % 60);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rtc {
    cal: Calendar,
    locked: Option<(Option<u32>, u32)>,
    stamp: Calendar,
    cr: u32,
    flags: u32,
    prer: u32,
    wutr: u32,
    key: u8,
    alarm: [u32; 2],
    sub: [u32; 2],
    tamp: u32,
    option: u32,
    backup: [u32; 32],
    async_phase: u64,
    wake: u64,
    init_delay: u64,
    rsf_delay: u64,
    writable: [u64; 3],
    shift: Option<u32>,
    calr: u32,
    active_cal: u32,
    cal_phase: u64,
    pins: u8,
    tamper_delay: [u64; 3],
    stamp_delay: u64,
    erase: u8,
    protect_sram: bool,
    cal_delay: u64,
    restart: u64,
    shadow: Calendar,
    filter: [u64; 3],
    sample_phase: u64,
}

impl Default for Rtc {
    fn default() -> Self {
        Self {
            cal: Calendar {
                tr: 0,
                dr: 0x2101,
                ss: 255,
            },
            locked: None,
            stamp: Calendar {
                tr: 0,
                dr: 0,
                ss: 0,
            },
            cr: 0,
            flags: 7,
            prer: 0x7f00ff,
            wutr: 65535,
            key: 0,
            alarm: [0; 2],
            sub: [0; 2],
            tamp: 0,
            option: 0,
            backup: [0; 32],
            async_phase: 0,
            wake: 0,
            init_delay: 0,
            rsf_delay: 2,
            writable: [0; 3],
            shift: None,
            calr: 0,
            active_cal: 0,
            cal_phase: 0,
            pins: 0,
            tamper_delay: [0; 3],
            stamp_delay: 0,
            erase: 0,
            protect_sram: false,
            cal_delay: 0,
            restart: 0,
            shadow: Calendar {
                tr: 0,
                dr: 0x2101,
                ss: 0,
            },
            filter: [0; 3],
            sample_phase: 0,
        }
    }
}

impl Rtc {
    fn fmt(&self) -> bool {
        self.cr & FMT != 0
    }
    fn a(&self) -> u64 {
        u64::from((self.prer >> 16) + 1)
    }
    fn s(&self) -> u64 {
        u64::from((self.prer & 32767) + 1)
    }
    fn resync(&mut self) {
        self.flags &= !RSF;
        self.rsf_delay = if self.cr & BYPASS == 0 && self.flags & (INIT | 8) == 0 {
            2
        } else {
            0
        };
        self.locked = None;
    }
    pub fn read(&mut self, o: u32) -> u32 {
        match o {
            TR | DR | SSR => {
                // §46.3.9. SSR locks TR and DR, TR alone locks only DR.
                if self.cr & BYPASS != 0 {
                    return match o {
                        TR => self.cal.tr,
                        DR => self.cal.dr,
                        _ => self.cal.ss,
                    };
                }
                if o == DR {
                    return self.locked.take().map_or(self.shadow.dr, |(_, dr)| dr);
                }
                let (tr, _) = self.locked.get_or_insert((None, self.shadow.dr));
                if o == SSR {
                    tr.get_or_insert(self.shadow.tr);
                    self.shadow.ss
                } else {
                    tr.unwrap_or(self.shadow.tr)
                }
            }
            CR => self.cr,
            ISR => self.flags,
            PRER => self.prer,
            WUTR => self.wutr,
            ALRMAR | ALRMBR => self.alarm[((o - ALRMAR) as usize) / 4],
            TSTR => self.stamp.tr,
            TSDR => self.stamp.dr,
            TSSSR => self.stamp.ss,
            CALR => self.calr,
            TAMPCR => self.tamp,
            ALRMASSR | ALRMBSSR => self.sub[((o - ALRMASSR) as usize) / 4],
            OR => self.option,
            BKP0R..=BKP31R => self.backup[((o - BKP0R) as usize) / 4],
            _ => 0,
        }
    }
    pub fn write(&mut self, caps: Capabilities, o: u32, v: u32) -> Result<(), &'static str> {
        let unlocked = self.key == 0x53;
        let init = self.flags & INITF != 0;
        match o {
            WPR => {
                self.key = match (self.key, v as u8) {
                    (_, 0xca) => 0xca,
                    (0xca, 0x53) => 0x53,
                    _ => 0,
                }
            }
            ISR => {
                self.flags &= v | !0x2ff00;
                for i in 0..3 {
                    if self.tamper_delay[i] == 0 && self.flags & (8192 << i) == 0 {
                        self.erase &= !(1 << i);
                    }
                }
                if unlocked && (self.flags ^ v) & INIT != 0 {
                    if v & INIT != 0 {
                        self.flags |= INIT;
                        self.init_delay = 2;
                    } else {
                        self.init_delay = 0;
                        self.flags &= !(INIT | INITF | 16);
                        self.restore_alarm_writes();
                        if self.cal.dr >> 16 != 0 {
                            self.flags |= 16;
                        }
                        self.restart = 4;
                        self.async_phase = 0;
                        self.cal.ss = self.s() as u32 - 1;
                    }
                    self.resync();
                } else if unlocked && v & RSF == 0 && self.rsf_delay == 0 {
                    self.resync();
                }
            }
            TAMPCR => {
                self.tamp = v & if caps.extended_tamper {
                    0x1ffffff
                } else {
                    0xff9f
                };
                self.filter = [0; 3];

                self.sample_phase = 0;
                self.inputs(caps, self.pins);
            }
            BKP0R..=BKP31R if caps.implemented(o) && self.erase == 0 => {
                self.backup[((o - BKP0R) as usize) / 4] = v
            }
            OR => self.option = v & caps.option_mask,
            _ if !unlocked => (),
            TR if init => self.cal.tr = v & 0x7f7f7f,
            DR if init => self.cal.dr = v & 0xffff3f,
            CR => {
                if v & 0xe00000 != 0 {
                    return Err("RTC_OUT or RTC calibration output");
                }
                if init && v & 16 != 0 {
                    return Err("RTC reference clock (REFCKON)");
                }
                let old = self.cr;
                let fixed = if init { 0 } else { FMT | 16 } | if old & WUTE != 0 { 7 } else { 0 };
                self.cr = (v & 0x1fcff7f & !fixed) | (old & fixed);
                if (old ^ self.cr) & BYPASS != 0 {
                    self.resync();
                }
                for i in 0..3 {
                    let bit = 256 << i;
                    if self.cr & bit != 0 {
                        self.flags &= !(1 << i);
                        self.writable[i] = 0;
                    } else if old & bit != 0 {
                        self.writable[i] = 2;
                    }
                }
                if old & WUTE == 0 && self.cr & WUTE != 0 {
                    self.wake = self.period();
                }
                if self.flags & INIT == 0 {
                    match v >> 16 & 3 {
                        1 => self.cal.advance(3600, self.fmt()),
                        2 if hour(self.cal.tr, self.fmt()) != 0 => {
                            self.cal.tr = (self.cal.tr & 65535)
                                | encode_hour(hour(self.cal.tr, self.fmt()) - 1, self.fmt());
                        }
                        _ => (),
                    }
                }
            }
            PRER if init => self.prer = v & 0x7f7fff,
            WUTR if self.flags & 4 != 0 => self.wutr = v & 65535,
            ALRMAR | ALRMBR | ALRMASSR | ALRMBSSR => {
                let i = usize::from(o == ALRMBR || o == ALRMBSSR);
                if self.flags & (1 << i) != 0 {
                    if o < ALRMASSR {
                        self.alarm[i] = v;
                    } else {
                        self.sub[i] = v & 0xf007fff;
                    }
                }
            }
            SHIFTR if self.shift.is_none() && !init && u64::from(v & 32767) < self.s() => {
                self.shift = Some(v & 0x80007fff);
                self.flags |= 8;
                self.resync();
                self.rsf_delay = 0;
            }
            CALR if !init && self.flags & RECALPF == 0 => {
                self.calr = v & 0xe1ff & !(Self::scale(v) - 1);
                self.cal_delay = self.a() * 3;
                self.flags |= RECALPF;
            }

            _ => (),
        }
        Ok(())
    }
    pub fn clear_events(&mut self, mask: u32) {
        self.flags &= !(mask & 0xf00);
    }
    pub fn unlocked(&self) -> bool {
        self.key == 0x53
    }
    pub fn watching_pins(&self) -> bool {
        self.cr & TSE != 0 || self.tamp & 0x29 != 0
    }
    pub fn valid(&self) -> bool {
        self.prer & !0x7f7fff == 0
            && self.async_phase < 128
            && (self.flags & INIT != 0 || self.async_phase < self.a())
            && self.cal.ss <= 65535
            && self.cal.dr <= 0xffffff
            && self.wutr <= 65535
            && (self.cr & WUTE == 0 || (1..=self.period()).contains(&self.wake))
            && self.sub.iter().all(|x| x & !0xf007fff == 0)
            && self.cal_phase < WINDOW
            && self.sample_phase < self.sample_period()
    }
    fn restore_alarm_writes(&mut self) {
        for i in 0..2 {
            if self.cr & (256 << i) == 0 && self.writable[i] == 0 {
                self.flags |= 1 << i;
            }
        }
    }
    pub fn system_reset(&mut self) {
        self.restore_alarm_writes();
        self.flags &= !(INIT | INITF);
        self.init_delay = 0;
        self.async_phase %= self.a();
        self.shadow = Calendar {
            tr: 0,
            dr: 0x2101,
            ss: 0,
        };
        self.resync();
    }
    fn period(&self) -> u64 {
        let sel = self.cr & 7;
        let n = u64::from(self.wutr) + 1;
        match sel {
            0..=3 => n * (16 >> sel),
            4 | 5 => n,
            _ => 65536 + n,
        }
    }

    // Search only dates and times that can match. A date of 31 can skip a month.
    fn alarm_ticks(&self, i: usize) -> Option<u64> {
        let field = self.alarm[i];
        let sub = self.sub[i];
        let mask = (1 << (sub >> 24)) - 1;
        let target = sub & mask;
        let reload = self.s() as u32 - 1;
        let mut c = self.cal;
        let start = c.seconds(self.fmt()) % 86400;
        let matches =
            |value: u32, shift: u32| field & (128 << shift) != 0 || field >> shift & 127 == value;
        for day in 0..=62 {
            let date = if field & (1 << 30) != 0 {
                c.dr >> 13 & 7
            } else {
                c.dr & 63
            };
            if field >> 31 != 0 || field >> 24 & 63 == date {
                let first = if day == 0 { start } else { 0 };
                for h in first / 3600..24 {
                    if !matches(encode_hour(h, self.fmt()) >> 16, 16) {
                        continue;
                    }
                    for m in (first / 60).saturating_sub(h * 60)..60 {
                        if !matches(bcd(m), 8) {
                            continue;
                        }
                        let base = h * 3600 + m * 60;
                        let mut sec = first.saturating_sub(base);
                        if field & 128 == 0 {
                            let wanted = dec(field & 127);
                            if wanted < sec || wanted >= 60 || !matches(bcd(wanted), 0) {
                                continue;
                            }
                            sec = wanted;
                        }
                        while sec < 60 {
                            let delta = day * 86400 + base + sec - start;
                            if delta == 0 {
                                let d = (c.ss.wrapping_sub(target + 1) & mask) + 1;
                                if mask != 0 && d <= c.ss {
                                    return Some(d.into());
                                }
                            } else {
                                if target > reload {
                                    return None;
                                }
                                return Some(
                                    u64::from(c.ss)
                                        + 1
                                        + u64::from(delta - 1) * self.s()
                                        + u64::from((reload - target) & mask),
                                );
                            }
                            if field & 128 == 0 {
                                break;
                            }
                            sec += 1;
                        }
                    }
                }
            }
            c.day();
        }
        None
    }

    fn scale(cal: u32) -> u32 {
        if cal & 0x4000 != 0 {
            4
        } else if cal & 0x2000 != 0 {
            2
        } else {
            1
        }
    }
    // RM0433 §46.3.13. Count the crossings of each selected calibration counter bit.
    fn calibrated(&self, n: u64) -> u64 {
        if self.active_cal == 0 {
            return n;
        }
        let crossings = |period: u64, offset: u64| {
            let start = self.cal_phase + offset;
            (start + n) / period - start / period
        };
        let mut out = n;
        if self.active_cal & 0x8000 != 0 && self.a() >= 4 {
            out += crossings(2048, 0);
        }
        for bit in 0..9 {
            if self.active_cal & (1 << bit) != 0 {
                let p = WINDOW >> bit;
                out -= crossings(p, p / 2);
            }
        }
        out
    }
    fn raw(&self, ticks: u64) -> u64 {
        let n = ticks * self.a() - self.async_phase;
        let mut hi = n + n / 1024 + 16;
        let mut lo = 0;
        if self.active_cal == 0 {
            return n;
        }
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.calibrated(mid) >= n {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }
    fn alarm_due(&self, i: usize) -> Option<u64> {
        let bit = 256 << i;
        if self.flags & (INIT | bit) != 0 || self.cr & bit == 0 || self.restart != 0 {
            return None;
        }
        self.alarm_ticks(i).map(|n| self.raw(n))
    }
    fn wake_due(&self) -> Option<u64> {
        if self.cr & WUTE == 0 || self.flags & WUTF != 0 {
            return None;
        }
        if self.cr & 4 == 0 {
            return Some(self.wake);
        }
        if self.flags & INIT != 0 || self.restart != 0 {
            return None;
        }
        Some(self.raw(u64::from(self.cal.ss) + 1 + (self.wake - 1) * self.s()))
    }
    /// Without `shadow_clock` (Stop, Standby) the shadow registers wait for it to return.
    pub fn next_cycles(&self, shadow_clock: bool) -> Option<u64> {
        let delays = [
            self.init_delay,
            if shadow_clock { self.rsf_delay } else { 0 },
            self.restart,
            self.stamp_delay,
            self.cal_delay,
        ];
        delays
            .into_iter()
            .chain(self.writable)
            .chain(self.filter)
            .chain(self.tamper_delay)
            .filter(|&n| n != 0)
            .chain(
                self.shift
                    .filter(|_| self.flags & INIT == 0 && self.restart == 0)
                    .map(|_| self.raw(1)),
            )
            .chain(self.alarm_due(0))
            .chain(self.alarm_due(1))
            .chain(self.wake_due())
            .min()
    }

    pub fn advance(&mut self, cycles: u64) {
        self.advance_clock(cycles, true);
    }
    pub fn advance_clock(&mut self, mut cycles: u64, shadow_clock: bool) {
        while cycles != 0 {
            let n = cycles.min(self.next_cycles(shadow_clock).unwrap_or(cycles));
            cycles -= n;
            let mut seconds = 0;
            if self.flags & INIT == 0 && self.restart == 0 {
                for i in 0..2 {
                    if self.alarm_due(i) == Some(n) {
                        self.flags |= 256 << i;
                    }
                }
                let total = self.async_phase + self.calibrated(n);
                let ticks = total / self.a();
                self.async_phase = total % self.a();
                if ticks != 0 {
                    if let Some(v) = self.shift.take() {
                        self.cal.ss = (self.cal.ss + (v & 32767)) & 65535;
                        self.cal.advance(u64::from(v >> 31), self.fmt());
                        self.flags &= !8;
                        self.resync();
                        if shadow_clock && self.rsf_delay != 0 {
                            self.rsf_delay += n;
                        }
                    }
                    let left = u64::from(self.cal.ss);
                    if ticks > left {
                        let extra = ticks - left - 1;
                        seconds = 1 + extra / self.s();
                        self.cal.ss = (self.s() - 1 - extra % self.s()) as u32;
                        self.cal.advance(seconds, self.fmt());
                        self.flags = (self.flags & !16) | (u32::from(self.cal.dr >> 16 != 0) * 16);
                    } else {
                        self.cal.ss -= ticks as u32;
                    }
                }
            }
            if self.cr & WUTE != 0 {
                let elapsed = if self.cr & 4 == 0 { n } else { seconds };
                if elapsed >= self.wake {
                    self.flags |= WUTF;
                    self.wake = self.period() - (elapsed - self.wake) % self.period();
                } else {
                    self.wake -= elapsed;
                }
            }
            self.cal_phase = (self.cal_phase + n) % WINDOW;
            self.sample_phase = (self.sample_phase + n) % self.sample_period();
            let done = |d: &mut u64| {
                let hit = *d == n;
                *d = d.saturating_sub(n);
                hit
            };
            if done(&mut self.cal_delay) {
                self.active_cal = self.calr;
                self.flags &= !RECALPF;
                self.cal_phase = 0;
            }
            if done(&mut self.init_delay) {
                self.flags |= INITF;
                self.flags &= !3;
            }
            done(&mut self.restart);
            if shadow_clock && done(&mut self.rsf_delay) && self.flags & 8 == 0 {
                self.flags |= RSF;
            }
            if shadow_clock && self.flags & RSF != 0 {
                self.shadow = self.cal;
            }
            if done(&mut self.stamp_delay) {
                self.flags |= TSF;
            }
            for i in 0..3 {
                if done(&mut self.writable[i]) && (i == 2 || self.flags & INITF == 0) {
                    self.flags |= 1 << i;
                }
                if done(&mut self.tamper_delay[i]) {
                    self.flags |= 8192 << i;
                }
                if done(&mut self.filter[i]) {
                    self.tamper(i);
                }
            }
        }
    }
    fn capture(&mut self, delay: u64) {
        if self.flags & TSF != 0 || self.stamp_delay != 0 {
            self.flags |= 4096;
        } else {
            self.stamp = self.cal;
            self.stamp.dr &= 65535;
            self.stamp_delay = delay;
        }
    }
    fn tamper(&mut self, i: usize) {
        if self.flags & (8192 << i) != 0 || self.tamper_delay[i] != 0 {
            return;
        }
        let delay = 3 * self.a();
        if self.tamp & 128 != 0 {
            self.capture(delay);
        }
        let config = self.tamp >> (16 + 3 * i);
        if config & 4 != 0 {
            return;
        }
        if config & 2 == 0 {
            self.backup.fill(0);
            self.erase |= 1 << i;
            self.protect_sram = true;
        }
        if self.tamp & 0x1880 != 0 {
            self.tamper_delay[i] = delay;
        } else {
            self.flags |= 8192 << i;
        }
    }
    pub fn take_sram_protection(&mut self) -> bool {
        core::mem::take(&mut self.protect_sram)
    }
    fn sample_period(&self) -> u64 {
        32768 >> ((self.tamp >> 8) & 7)
    }
    pub fn inputs(&mut self, caps: Capabilities, pins: u8) {
        let changed = self.pins ^ pins;
        self.pins = pins;
        if self.cr & TSE != 0 && changed & 1 != 0 && (pins & 1 != 0) != (self.cr & 8 != 0) {
            self.capture(2 * self.a());
        }
        let filter = self.tamp >> 11 & 3;
        for i in 0..usize::from(caps.tampers) {
            let cfg = self.tamp >> [0, 3, 5][i];
            if cfg & 1 == 0 {
                continue;
            }
            let active = (pins & (1 << i) != 0) == (cfg & 2 != 0);
            if filter == 0 {
                if !active && changed & (1 << i) != 0 {
                    self.tamper(i);
                }
            } else if !active {
                self.filter[i] = 0;
            } else if self.filter[i] == 0
                && self.flags & (8192 << i) == 0
                && self.tamper_delay[i] == 0
            {
                self.filter[i] = (self.sample_period() << filter) - self.sample_phase;
            }
        }
    }
    /// Alarm, tamper/timestamp and periodic wakeup interrupt levels.
    pub fn interrupts(&self) -> [bool; 3] {
        let irq = self.flags & (self.cr >> 4);
        let tamp = (0..3)
            .any(|i| self.flags & (8192 << i) != 0 && self.tamp & (4 | (65536 << (3 * i))) != 0);
        [irq & 0x300 != 0, tamp || irq & TSF != 0, irq & WUTF != 0]
    }
}

impl Rtc {
    /// Alarm A/B and tamper 1..3 before interrupt masking.
    pub fn timer_triggers(&self) -> u32 {
        (self.flags >> 8 & 3) | (self.flags >> 11 & 28)
    }
}
