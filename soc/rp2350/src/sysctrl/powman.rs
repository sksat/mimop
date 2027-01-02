//! POWMAN register subset, datasheet §6.4. Registers reset on power-on;
//! scratch and boot words persist through the low-power reset domains.
use mimop_rp_common::write_kind::WriteKind;
const MS: u128 = crate::timer::SYS_CLK_HZ as u128 / 1000;
const LP: u32 = 0x20c49c;
const XTAL: u32 = 12000 << 16;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Source {
    Lposc,
    Xosc,
    Gpio,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Powman {
    config: [u32; 24],
    scratch: [u32; 8],
    boot: [u32; 4],
    debug: u32,
    #[serde(skip)]
    pub(crate) debug_request: bool,
    bootdis: u32,
    instid: u32,
    state: u32,
    pwrup: [u32; 4],
    last: u32,
    set: u64,
    ms: u64,
    alarm: u64,
    timer: u32,
    source: Source,
    phase: u64,
    epoch: u64,
    pins: u64,
    inte: u32,
    intf: u32,
    #[serde(skip)]
    pub(crate) irq_changed: bool,
}
impl Default for Powman {
    fn default() -> Self {
        Self {
            config: [
                0,
                0x8050,
                0,
                0xb0,
                0xb4,
                0xb0,
                0,
                0xb1,
                0xb0,
                0xb1,
                0x203,
                1 << 16,
                0,
                0x1011f0,
                0,
                0x40,
                0x2011,
                63,
                63,
                0,
                32,
                0xc49c,
                12000,
                0,
            ],
            scratch: [0; 8],
            boot: [0; 4],
            debug: 0,
            debug_request: false,
            bootdis: 0,
            instid: 0,
            state: 0,
            pwrup: [63; 4],
            last: 0,
            set: 0,
            ms: 0,
            alarm: 0,
            timer: 0,
            source: Source::Lposc,
            phase: 0,
            epoch: 0,
            pins: 0,
            inte: 0,
            intf: 0,
            irq_changed: false,
        }
    }
}
impl Powman {
    pub(crate) fn check_sources(&self, xosc: bool, low_power: bool) -> Option<&'static str> {
        if self.config[19] & 16 != 0 && self.timer & 0x2000 != 0 {
            return Some("POWMAN LPCK and 1 Hz sync share one pin");
        }
        if self.pwrup.iter().any(|w| w & 64 != 0 && w & 63 >= 48) {
            return Some("POWMAN PWRUP source outside GPIO 0..47");
        }
        if self.timer & 2 == 0 {
            return None;
        }
        match self.source {
            Source::Xosc if !xosc || low_power => Some("POWMAN TIMER XOSC unavailable"),
            Source::Lposc if self.config[20] == 0 => Some("POWMAN LPOSC divider below one"),
            Source::Xosc if self.config[22] == 0 => Some("POWMAN XOSC divider below one"),
            Source::Gpio if self.timer & 0x2000 != 0 => {
                Some("POWMAN GPIO 1 kHz and 1 Hz share a single input")
            }
            _ => None,
        }
    }
    pub(crate) fn ns_allowed(&self, address: u32, write: bool) -> bool {
        (0x4c..=0x8b).contains(&(address & 4095)) && (!write || self.timer & 1 != 0)
    }
    fn switch_supply(&mut self, low: bool) {
        let seq = self.config[13];
        self.config[13] = (seq & !(1 << 20)) | if low { 0 } else { (seq & 0x1000) << 8 };
        for (base, enable, status) in [(3, 4, 16), (7, 6, 17)] {
            if seq & (1 << (enable + usize::from(!low))) != 0 {
                self.config[base] = self.config[base + if low { 1 } else { 2 }]
                    & if base == 3 { 0x1f2 } else { 0x1f1 };
                self.config[13] = self.config[13] & !(1 << status) | (u32::from(low) << status);
            }
        }
    }
    pub(crate) fn power_up(&mut self) -> [u32; 4] {
        self.switch_supply(false);
        self.last = self.wake();
        self.record_reset(25);
        let remaining = self.state & self.config[13] & 3;
        self.state = remaining * 17;
        self.bootdis >>= 1;
        self.boot
    }
    fn request(&mut self, req: u32) {
        let current = self.state & 15;
        self.state &= 0x30f;
        self.state |= current << 4;
        if req == current {
            return;
        }
        if req & 8 != 0 && self.wake() != 0 {
            self.state |= 0x100;
            return;
        }
        if req & 8 != 0 && current & !req != 0 {
            self.state |= 0x400;
            return;
        }
        self.state = self.state & !240 | req << 4 | if req & 8 != 0 { 0x1000 } else { 0x2000 };
    }
    pub(crate) fn transition(&mut self, stopped: bool) -> Option<u32> {
        if self.state & 0x1000 != 0 {
            if self.wake() != 0 {
                self.request(self.state & 15);
                self.state |= 512;
                return None;
            }
            if !stopped {
                return None;
            }
        } else if self.state & 0x2000 == 0 {
            return None;
        }
        let off = (self.state >> 4) & 15;
        if off & 8 != 0 {
            self.switch_supply(true);
        }
        self.state = self.state & 0x3f0 | off;
        Some(off)
    }
    /// The interrupt enable alone does not wake the oscillator.
    pub(crate) fn alarm_wake(&self) -> bool {
        self.timer & 0x70 == 0x70
    }
    pub(crate) fn powered_down(&self) -> bool {
        self.state & 8 != 0
    }
    pub(crate) fn sample(&mut self, pins: u64) {
        let pin = [12, 20, 14, 22][(self.config[19] & 3) as usize];
        if self.timer & 2 != 0 && pins & !self.pins & (1 << pin) != 0 {
            if self.source == Source::Lposc && self.config[19] & 16 != 0 {
                let den = self.rate().1;
                let elapsed = self.phase as u128 + (MS << 16);
                self.phase = (elapsed % den) as u64;
                self.increment((elapsed / den) as u64);
            } else if self.source == Source::Gpio {
                self.increment(1);
            } else if self.timer & 0x2000 != 0 {
                self.increment(1000 - self.ms % 1000);
                self.phase = 0;
            }
        }
        for w in &mut self.pwrup {
            if *w & 64 == 0 {
                *w &= 511;
                continue;
            }
            let input = 1u64 << (*w & 63);
            let high = pins & input != 0;
            let active = high == (*w & 128 != 0);
            let edge = *w & 256 != 0;
            let status =
                active && (!edge || (pins ^ self.pins) & input != 0) || edge && *w & 512 != 0;
            *w = (*w & 511) | ((high as u32) << 10) | ((status as u32) << 9);
        }
        self.pins = pins;
    }
    pub(crate) fn wake(&self) -> u32 {
        let mut bits = if self.timer & 0x70 == 0x70 { 64 } else { 0 };
        if self.debug_request && self.debug == 0 {
            bits |= 32;
        }
        for (i, w) in self.pwrup.iter().enumerate() {
            if w & 0x240 == 0x240 {
                bits |= 2 << i;
            }
        }
        bits
    }
    pub(crate) fn due(&self) -> u64 {
        if self.irq_changed || self.read(0xec) != 0 || self.state & 0x3000 != 0 {
            0
        } else {
            self.deadline()
        }
    }
    pub(super) fn image_handoff(&mut self) {
        self.state = 0;
    }
    pub(crate) fn record_reset(&mut self, bit: u8) {
        let flags = self.config[11] & 17;
        self.config[11] = 1 << bit
            | match bit {
                16 | 17 => 0,
                18 | 19 => flags & 1,
                21 => flags | 16,
                _ => flags,
            };
    }

    pub(crate) fn reset_manager(&mut self, bit: u8, now: u64) {
        let flags = self.config[11];
        self.reset_keep_scratch_boot();
        self.config[11] = flags;
        self.record_reset(bit);
        self.last = 1;
        self.epoch = now;
    }

    pub(crate) fn lose_power(&mut self) {
        *self = Self {
            pins: self.pins,
            debug_request: self.debug_request,
            ..Self::default()
        };
    }

    pub(crate) fn rescue(&mut self) {
        self.record_reset(21);
    }
    pub fn reset_keep_scratch_boot(&mut self) {
        *self = Self {
            pins: self.pins,
            debug_request: self.debug_request,
            scratch: self.scratch,
            boot: self.boot,
            ..Self::default()
        };
    }
    fn rate(&self) -> (u128, u128) {
        let (i, freq) = match self.source {
            Source::Lposc if self.config[19] & 16 != 0 => (20, 0),
            Source::Lposc => (20, LP),
            Source::Xosc => (22, XTAL),
            Source::Gpio => return (0, 1),
        };
        let divider = (self.config[i] << 16) | self.config[i + 1];
        (freq as u128, MS * divider.max(1) as u128)
    }
    fn increment(&mut self, n: u64) {
        let old = self.ms;
        self.ms = self.ms.wrapping_add(n);
        if self.timer & 16 != 0 && old < self.alarm && n >= self.alarm - old {
            self.timer |= 64;
        }
    }
    pub(crate) fn defer(&mut self, n: u64) {
        self.epoch += n;
    }
    pub(crate) fn advance(&mut self, now: u64) {
        if self.timer & 2 != 0 {
            let (rate, den) = self.rate();
            let elapsed = now.saturating_sub(self.epoch) as u128 * rate + self.phase as u128;
            self.phase = (elapsed % den) as u64;
            let mut delta = (elapsed / den) as u64;
            if self.timer & 0x2000 != 0 {
                // Only the external pulse can advance the seconds counter.
                delta = delta.min(999 - self.ms % 1000);
            }
            self.increment(delta);
        }
        self.epoch = now;
    }
    pub fn deadline(&self) -> u64 {
        if self.timer & 0x52 != 0x12 || self.alarm <= self.ms {
            return u64::MAX;
        }
        let (rate, den) = self.rate();
        if rate == 0 || self.timer & 0x2000 != 0 && self.ms / 1000 != self.alarm / 1000 {
            return u64::MAX;
        }
        let ticks = ((self.alarm - self.ms) as u128 * den)
            .saturating_sub(self.phase as u128)
            .div_ceil(rate);
        self.epoch
            .saturating_add(ticks.try_into().unwrap_or(u64::MAX))
    }
    pub fn read(&self, off: u32) -> u32 {
        let i = (off / 4) as usize;
        match off {
            0x38 => self.state,
            0..=0x5c => self.config[i],
            0x60..=0x6c => (self.set >> ((27 - i) * 16)) as u32 & 65535,
            0x70 => (self.ms >> 32) as u32,
            0x74 => self.ms as u32,
            0x78..=0x84 => (self.alarm >> ((33 - i) * 16)) as u32 & 65535,
            0x88 => {
                self.timer
                    | if self.timer & 2 == 0 {
                        0
                    } else {
                        (self.timer & 0x2000) << 6
                            | match self.source {
                                Source::Lposc => 1 << 17,
                                Source::Xosc => 1 << 16,
                                Source::Gpio => 1 << 18,
                            }
                    }
            }
            0x8c..=0x98 => self.pwrup[i - 35],
            0x9c => self.wake(),
            0xa0 => self.last,
            0xa4 => self.debug,
            0xa8 => self.bootdis,
            0xac => self.instid,
            0xb0..=0xcc => self.scratch[i - 44],
            0xd0..=0xdc => self.boot[i - 52],
            0xe0 => (self.timer & 64) >> 5 | (self.state & 0x300) >> 6,
            0xe4 => self.inte,
            0xe8 => self.intf,
            0xec => self.read(0xe0) & self.inte | self.intf,
            _ => 0,
        }
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        let i = (off / 4) as usize;
        if (0xb0..=0xdc).contains(&off) {
            let v = kind.apply(self.read(off), value);
            if i < 52 {
                self.scratch[i - 44] = v
            } else {
                self.boot[i - 52] = v
            }
            return;
        }
        if off == 0 {
            self.config[0] &= !value;
            return;
        }
        if value >> 16 != 0x5afe {
            self.config[0] = 1;
            return;
        }
        let data = value & 65535;
        let v = kind.apply(self.read(off), data);
        let pulse = kind.apply(0, data);
        let den = self.rate().1;
        let old_irq = self.read(0xec);
        match off {
            0x2c => self.config[11] = self.config[11] & !(data & 16 | 1) | v & 1,
            0x34 => self.config[13] = v & 0x11f3 | self.config[13] & 0x130000,
            0x38 => {
                self.state &= !(data & 0x300);
                if kind == WriteKind::Normal || data & 240 != 0 {
                    self.request((v >> 4) & 15);
                }
            }
            0..=0x5c => {
                const MASK: [u32; 24] = [
                    0, 0xb170, 0, 0x1f2, 0x1f6, 0x1f6, 0x1000, 0x1f1, 0x1f1, 0x1f1, 0x3f3, 0,
                    0x1111, 0, 0, 0x7ff, 65535, 0x703f, 0x703f, 0x13, 63, 65535, 65535, 65535,
                ];
                self.config[i] = v & MASK[i];
            }
            0x60..=0x6c | 0x78..=0x84 => {
                let (word, shift) = if i <= 27 {
                    (&mut self.set, (27 - i) * 16)
                } else if self.timer & 16 == 0 {
                    (&mut self.alarm, (33 - i) * 16)
                } else {
                    return;
                };
                *word = (*word & !(65535 << shift)) | ((v as u64 & 65535) << shift);
            }
            0x88 => {
                if pulse & 0x700 != 0 {
                    self.source = match pulse & 0x700 {
                        0x200 => Source::Xosc,
                        0x400 => Source::Gpio,
                        _ => Source::Lposc,
                    };
                }
                let old = self.timer;
                self.timer = v & 0x2033 | old & 64 & !data;
                if v & 2 != 0 && old & 2 == 0 {
                    self.ms = self.set;
                    self.phase = 0;
                }
                if pulse & 4 != 0 {
                    self.ms = 0;
                    self.phase = 0;
                }
                if self.timer & 18 == 18 && old & 18 != 18 && self.ms >= self.alarm {
                    self.timer |= 64;
                }
            }
            0x8c..=0x98 => {
                self.pwrup[i - 35] = v & 511 | self.pwrup[i - 35] & 512 & !data;
                self.sample(self.pins);
            }
            0xa4 => self.debug = v & 1,
            0xa8 => self.bootdis = (self.bootdis | pulse) & 2 | self.bootdis & 1 & !data,
            0xac => self.instid = v & 15,
            0xe4 => self.inte = v & 15,
            0xe8 => self.intf = v & 15,
            _ => {}
        }
        self.irq_changed |= old_irq != self.read(0xec);
        self.phase = (self.phase as u128 * self.rate().1 / den) as u64;
    }
}
impl mimop::state::RestoreState for Powman {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.phase as u128 >= self.rate().1
            || self.state & !0x3fff != 0
            || self.timer & !0x2073 != 0
        {
            return Err(mimop::state::StateError::InvalidState(
                "POWMAN timer or power state".into(),
            ));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    // RP2350 §§6.3.3, 6.4 SEQ_CFG. The settings latch on actual power transitions.
    #[test]
    fn p1_switches_regulator_detector_and_clock() {
        let mut p = Powman::default();
        p.write(0x14, 0x5afe_00c0, WriteKind::Normal);
        p.write(0x34, 0x5afe_00f0, WriteKind::Normal);
        // SEQ_CFG.RUN_LPOSC_IN_LP was removed (§6.4).
        p.write(0x88, 0x5afe_0102, WriteKind::Normal);
        assert_eq!(p.check_sources(false, true), None);
        assert_eq!(p.read(0x34) >> 16, 16);
        p.request(8);
        assert_eq!(p.transition(false), None);
        assert_eq!(p.read(0x1c) & 1, 1);
        assert_eq!(p.transition(true), Some(8));
        assert_eq!(p.read(0x34) >> 16, 3);
        assert_eq!(p.read(0x1c) & 1, 0);
        p.power_up();
        assert_eq!(p.read(0x34) >> 16, 0);
        assert_eq!(p.read(0x0c), 0xc0);
        assert_eq!(p.read(0x1c) & 1, 1);
        p.write(0x34, 0x5afe_1000, WriteKind::Normal);
        p.request(8);
        p.transition(true);
        assert_eq!(p.read(0x1c) & 1, 1);
        p.power_up();
        assert_eq!(p.read(0x34) >> 16, 16);
    }

    #[test]
    fn password_and_boot_words() {
        let mut p = Powman::default();
        assert_eq!(p.read(0x04), 0x8050);
        p.write(0x04, 0, WriteKind::Normal);
        assert_eq!(p.read(0x04), 0x8050);
        assert_eq!(p.read(0), 1);
        p.write(0, 1, WriteKind::Normal);
        assert_eq!(p.read(0), 0);
        p.write(0xd0, 0x1234_5678, WriteKind::Normal);
        assert_eq!(p.read(0xd0), 0x1234_5678);
        p.write(0x04, 0x5afe_0050, WriteKind::Normal);
        assert_eq!(p.read(0x04), 0x50);
    }
    #[test]
    fn fractional_switch_and_alarm() {
        let mut p = Powman::default();
        p.write(0x84, 0x5afe0002, WriteKind::Normal);
        p.write(0x88, 0x5afe0112, WriteKind::Normal);
        p.advance(75000);
        p.write(0x88, 0x5afe0200, WriteKind::Set);
        assert_eq!(p.deadline(), 300000);
        p.advance(299999);
        assert_eq!(p.read(0x74), 1);
        assert_eq!(p.read(0xe0), 0);
        p.advance(300000);
        assert_eq!(p.read(0xe0), 2);
        p.write(0x88, 0x5afe0040, WriteKind::Clr);
        assert_eq!(p.read(0xe0), 0);
    }
    #[test]
    fn external_lpck_drives_alarm_in_p1() {
        // RP2350 §12.10.5.2 and Table 529.
        let mut p = Powman::default();
        for (off, v) in [
            (0x4c, 17),
            (0x50, 32),
            (0x54, 0x8000),
            (0x84, 2),
            (0x88, 0x132),
        ] {
            p.write(off, 0x5afe0000 | v, WriteKind::Normal);
        }
        p.request(8);
        assert_eq!(p.transition(true), Some(8));
        p.advance(150000000);
        assert_eq!(p.read(0x74), 0);
        for i in 1..=65 {
            p.sample(1 << 20);
            p.sample(0);
            assert_eq!(p.wake(), if i < 65 { 0 } else { 64 });
        }
        p.power_up();
        assert_eq!(p.read(0xa0), 64);
    }
    #[test]
    fn gpio_clock_and_wake() {
        let mut p = Powman::default();
        p.write(0x88, 0x5afe0402, WriteKind::Normal);
        for i in 0..4 {
            p.write(0x8c + 4 * i, 0x5afe01cc, WriteKind::Normal);
        }
        p.sample(1 << 12);
        p.sample(0);
        assert_eq!(p.read(0x74), 1);
        assert_eq!(p.read(0x9c), 30);
        p.write(0x8c, 0x5afe0200, WriteKind::Clr);
        assert_eq!(p.read(0x9c), 28);
    }
    #[test]
    fn pending_wake_blocks_or_cancels_sleep() {
        let mut p = Powman {
            debug_request: true,
            ..Powman::default()
        };
        p.write(0x38, 0x5afe00f0, WriteKind::Normal);
        assert_eq!(p.read(0x38), 256);
        p.write(0xa4, 0x5afe0001, WriteKind::Normal);
        p.write(0x38, 0x5afe01f0, WriteKind::Normal);
        assert_eq!(p.read(0x38), 0x10f0);
        p.write(0x8c, 0x5afe0040, WriteKind::Normal);
        assert_eq!(p.transition(true), None);
        assert_eq!(p.read(0x38), 512);
        assert_eq!(p.read(0xe0), 8);
    }
    #[test]
    fn second_sync_preserves_oscillator_and_realigns_phase() {
        let mut p = Powman::default();
        p.write(0x88, 0x5afe2102, WriteKind::Normal);
        p.advance(75000);
        p.sample(1 << 12);
        assert_eq!(p.read(0x74), 1000);
        p.advance(224999);
        assert_eq!(p.read(0x74), 1000);
        p.advance(225000);
        assert_eq!(p.read(0x74), 1001);
        p.sample(0);
        p.write(0x84, 0x5afe07d0, WriteKind::Normal);
        p.write(0x88, 0x5afe0010, WriteKind::Set);
        assert_eq!(p.deadline(), u64::MAX);
        p.advance(150075000);
        assert_eq!(p.read(0xe0), 0);
        p.sample(1 << 12);
        assert_eq!(p.read(0x74), 2000);
        assert_eq!(p.read(0xe0), 2);
    }
}
