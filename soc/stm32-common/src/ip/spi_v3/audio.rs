//! RM0433 §50.9. CK advances the shifter, MCK can run before SPE.
use super::*;
use mimop::components::audio::{AudioPort, AudioSample, AudioStandard};

#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
pub struct AudioPins {
    pub ck: bool,
    pub ws: bool,
    pub mck: bool,
    pub sd: bool,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub(super) struct Audio {
    pins: AudioPins,
    due: Option<Tick>,
    phase: u128,
    external_phase: u32,
    sub: u8,
    startup: u8,
    running: bool,
    completed: bool,
    right: bool,
    bit: u8,
    input: u32,
    output: i32,
    previous: [i32; 2],
    underrun: Option<bool>,
    overrun: Option<bool>,
    synced: bool,
}

impl<I: SpiV3Instance> SpiV3<I> {
    // Store remaining ticks while gated, so a stopped parent clock cannot advance CK.
    pub(super) fn gate_audio(&mut self, enabled: bool, now: Tick) {
        if let Some(due) = self.audio.as_mut().and_then(|a| a.due.as_mut()) {
            due.0 = if enabled {
                now.0.saturating_add(due.0)
            } else {
                due.0.saturating_sub(now.0)
            };
        } else if enabled {
            if let Some(a) = &mut self.audio {
                a.phase = u128::from(std::mem::take(&mut a.external_phase)) * u128::from(self.num);
            }
            self.config_audio(now);
        }
    }
    pub(super) fn reset_audio_phase(&mut self) {
        if let Some(a) = &mut self.audio {
            a.phase = 0;
        }
    }
    pub(super) fn audio_valid(&self) -> bool {
        self.port.as_deref().is_none_or(AudioPort::valid)
            && self.audio.is_some() == (self.is_audio() && self.audio_error().is_none())
            && self.audio.as_ref().is_none_or(|a| {
                a.external_phase < self.divider()
                    && (a.bit < self.audio_length()
                        || !self.audio_master() && a.bit == self.audio_length())
                    && a.startup <= 4
                    && a.sub < 128 / self.slot()
                    && a.phase < 2 * u128::from(self.den)
                    && (!a.running || self.cr1 & (CR1_SPE | CR1_CSTART) == CR1_SPE | CR1_CSTART)
                    && self.active.is_none()
                    && self.remaining == 0
            })
    }
    pub fn is_audio(&self) -> bool {
        self.i2scfgr & I2SCFGR_I2SMOD != 0
    }
    pub fn audio_master(&self) -> bool {
        matches!(self.audio_mode(), 2 | 3 | 5)
    }
    pub(super) fn audio_mode(&self) -> u32 {
        (self.i2scfgr >> 1) & 7
    }
    pub fn attached_audio(&self) -> Option<&AudioPort> {
        self.port.as_deref()
    }
    pub fn inherit_audio(&mut self, previous: &mut Self) {
        self.port = previous.port.take();
    }
    pub fn detach_audio(&mut self) {
        self.port = None;
    }
    pub fn audio_port(&mut self) -> &mut AudioPort {
        self.port.get_or_insert_with(Default::default)
    }
    pub fn audio_pins(&self) -> AudioPins {
        self.audio
            .as_ref()
            .map_or_else(Default::default, |a| a.pins)
    }
    pub(super) fn audio_due(&self) -> Option<Tick> {
        self.audio.as_ref().and_then(|a| a.due)
    }
    pub(super) fn audio_bits(&self) -> u8 {
        match (self.i2scfgr >> 8) & 3 {
            0 => 16,
            1 => 24,
            _ => 32,
        }
    }
    fn slot(&self) -> u8 {
        if self.i2scfgr & I2SCFGR_CHLEN != 0 {
            32
        } else {
            16
        }
    }
    fn fixed_channel(&self) -> bool {
        self.audio_master()
            || self.i2scfgr & I2SCFGR_FIXCH != 0
            || self.standard() == AudioStandard::Right
    }
    fn audio_length(&self) -> u8 {
        if self.fixed_channel() {
            self.slot()
        } else {
            self.audio_bits()
        }
    }
    fn pcm(&self) -> bool {
        self.i2scfgr & I2SCFGR_I2SSTD_MASK == I2SCFGR_I2SSTD_MASK
    }
    fn standard(&self) -> AudioStandard {
        match (self.i2scfgr >> 4) & 3 {
            0 => AudioStandard::Philips,
            1 => AudioStandard::Left,
            2 => AudioStandard::Right,
            _ if self.i2scfgr & I2SCFGR_PCMSYNC != 0 => AudioStandard::PcmLong,
            _ => AudioStandard::PcmShort,
        }
    }
    fn divider(&self) -> u32 {
        let div = (self.i2scfgr >> 16) & 255;
        if div == 0 {
            1
        } else {
            2 * div + ((self.i2scfgr >> 24) & 1)
        }
    }
    pub(super) fn audio_error(&self) -> Option<&'static str> {
        if self.audio_mode() > 5 {
            Some("I2S reserved mode")
        } else if self.i2scfgr & I2SCFGR_DATLEN_MASK == I2SCFGR_DATLEN_MASK
            || self.audio_bits() > self.audio_length()
        {
            Some("I2S data length")
        } else if self.divider() == 3 && self.audio_master() {
            Some("I2S reserved divisor")
        } else if self.packet() > self.capacity() / 2 {
            Some("I2S threshold exceeds half the FIFO")
        } else {
            None
        }
    }
    fn idle(&self) -> bool {
        self.i2scfgr & I2SCFGR_CKPOL != 0
    }
    fn inverted(&self) -> bool {
        self.i2scfgr & I2SCFGR_WSINV != 0
    }
    fn mck(&self) -> bool {
        self.i2scfgr & I2SCFGR_MCKOE != 0
    }
    fn idle_ws(&self) -> bool {
        (self.standard() == AudioStandard::Philips) ^ self.inverted()
    }
    fn schedule_audio(&self, a: &mut Audio, now: Tick) {
        if !self.clock_enabled
            || !self.audio_master()
            || !(self.mck() || a.running)
            || now.0 == u64::MAX
        {
            a.due = None;
            return;
        }
        let den = 2 * u128::from(self.den);
        let period = u128::from(self.num) * u128::from(self.divider());
        let duration = period.saturating_sub(a.phase);
        let ticks = duration.div_ceil(den);
        a.phase = a.phase + ticks * den - period;
        a.due = Some(Tick(
            now.0
                .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX)),
        ));
    }

    pub(super) fn config_audio(&mut self, now: Tick) {
        if !self.is_audio() || self.audio_error().is_some() {
            self.audio = None;
            return;
        }
        let mut a = self.audio.take().unwrap_or_default();
        if self.cr1 & CR1_SPE == 0 {
            a.running = false;
            a.pins.ck = self.idle();
            a.pins.ws = self.idle_ws();
            a.pins.sd = false;
            a.bit = 0;
            a.synced = false;
            a.right = false;
            a.input = 0;
            a.underrun = None;
            a.overrun = None;
        } else if !a.running
            && self.cr1 & CR1_CSTART != 0
            && (!self.transmit() || self.tx.len() >= self.width() || !self.audio_master())
        {
            a.running = true;
            a.completed = false;
            a.startup = 4;
            a.sub = 0;
        }
        if !self.mck() && !a.running {
            a.due = None;
        } else if a.due.is_none() {
            self.schedule_audio(&mut a, now);
        }
        self.audio = Some(a);
    }
    pub(super) fn audio_control(&mut self, value: u32) {
        let start = if self.flags & SR_SUSP == 0 {
            value & CR1_CSTART
        } else {
            0
        };
        self.cr1 = (value & !CR1_CSTART) | start | (self.cr1 & (CR1_CSTART | CR1_CSUSP));
        if self.cr1 & CR1_SPE == 0 {
            self.cr1 &= !(CR1_CSTART | CR1_CSUSP);
            self.tx.clear();
            self.rx.clear();
            self.flags &= !(SR_UDR | SR_OVR | SR_CRCE);
        }
    }

    fn audio_load(&mut self, a: &mut Audio) {
        let channel = usize::from(a.right);
        if self.transmit() {
            if self.tx.len() < self.width() {
                self.flags |= SR_UDR;
                a.underrun.get_or_insert(a.right);
            }
            if self.flags & SR_UDR == 0 && a.underrun.is_none_or(|ch| ch == a.right) {
                a.underrun = None;
                let raw = self.tx.pop_word(self.width());
                let shift = 32 - self.audio_bits();
                a.previous[channel] = ((raw << shift) as i32) >> shift;
            }
            a.output = a.previous[channel];
        }
    }

    fn audio_send(&mut self, a: &mut Audio) {
        if a.bit == 0 {
            self.audio_load(a);
        }
        let wire = engine::wire_order(
            a.output as u32,
            self.audio_bits(),
            self.cfg2 & CFG2_LSBFRST != 0,
        );
        a.pins.sd = self.transmit()
            && self
                .standard()
                .data_bit(wire as i32, self.audio_bits(), self.audio_length(), a.bit);
        if self.audio_master() {
            a.pins.ws = self.standard().ws(a.right, a.bit, self.slot()) ^ self.inverted();
        }
    }

    fn audio_sample(&mut self, a: &mut Audio, now: Tick, data: bool) {
        let bits = self.audio_bits();
        let offset = if self.standard() == AudioStandard::Right {
            self.slot() - bits
        } else {
            0
        };
        if (offset..offset + bits).contains(&a.bit) {
            a.input = (a.input << 1) | u32::from(data);
        }
        a.bit += 1;
        if a.bit < self.audio_length() {
            return;
        }
        a.input = engine::wire_order(a.input, bits, self.cfg2 & CFG2_LSBFRST != 0);
        let channel = u8::from(a.right);
        let tx = self.transmit();
        let rx = self.receive();
        if let Some(port) = &mut self.port {
            if tx {
                port.capture(AudioSample {
                    tick: now,
                    channel,
                    value: a.output,
                });
            }
            if rx && let Some(sample) = port.try_input(now, channel) {
                a.input = sample as u32 & (u32::MAX >> (32 - bits));
            }
        }
        if rx {
            let width = self.width();
            if self.rx.len() + width > self.capacity() {
                self.flags |= SR_OVR;
                a.overrun.get_or_insert(a.right);
            }
            if self.flags & SR_OVR == 0 && a.overrun.is_none_or(|ch| ch == a.right) {
                a.overrun = None;
                self.rx.push_word(a.input, width);
            }
        }
        a.input = 0;
        if self.audio_master() {
            a.bit = 0;
            a.right = !self.pcm() && !a.right;
            a.completed = !a.right;
        }
    }

    /// The external clock owns slave progress. Philips and PCM announce a slot
    /// on the preceding sample edge, justified formats on the MSB itself.
    pub fn audio_edge(&mut self, now: Tick, clock: bool, ws: bool, data: bool) {
        if self.audio_master() || !self.clock_enabled {
            return;
        }
        let Some(mut a) = self.audio.take() else {
            return;
        };
        if a.running && clock != a.pins.ck {
            a.pins.ck = clock;
            let first = ws != self.idle_ws();
            let boundary = ws != a.pins.ws && (!self.pcm() || first) && (a.synced || first);
            let justified = matches!(self.standard(), AudioStandard::Left | AudioStandard::Right);
            let length = self.audio_length();
            if clock != self.idle() {
                let begin = |a: &mut Audio, flags: &mut u32| {
                    if a.synced && a.bit < length {
                        *flags |= SR_TIFRE;
                    }
                    a.synced = true;
                    a.input = 0;
                    a.bit = 0;
                    a.right = !first;
                };
                if justified && boundary {
                    begin(&mut a, &mut self.flags);
                }
                if a.synced {
                    if a.bit < length {
                        self.audio_sample(&mut a, now, data);
                    } else if self.fixed_channel() {
                        self.flags |= SR_TIFRE;
                    }
                }
                if !justified && boundary {
                    begin(&mut a, &mut self.flags);
                }
                a.pins.ws = ws;
            } else if justified && boundary {
                // Present the new MSB before the sampling edge validates WS.
                let previous = (a.bit, a.right);
                a.bit = 0;
                a.right = !first;
                self.audio_send(&mut a);
                (a.bit, a.right) = previous;
            } else if a.synced && a.bit < length {
                self.audio_send(&mut a);
            } else {
                a.pins.sd = false;
            }
        }
        self.audio = Some(a);
    }

    pub fn sync_audio(&mut self, now: Tick, data: bool) {
        if !self.clock_enabled {
            return;
        }
        let Some(mut a) = self.audio.take() else {
            return;
        };
        while let Some(at) = a.due.filter(|t| *t <= now) {
            self.audio_clock(&mut a, at, data);
            self.schedule_audio(&mut a, at);
        }
        self.audio = Some(a);
    }

    pub fn audio_ckin(&mut self, now: Tick, data: bool) -> bool {
        if !self.audio_master() || !self.audio.as_ref().is_some_and(|a| a.running || self.mck()) {
            return false;
        }
        let mut a = self.audio.take().unwrap();
        // Convert the gated deadline to elapsed half-cycles just once,
        // before consuming the first external pulse.
        if let Some(left) = a.due.take() {
            let remaining = (u128::from(left.0) * u128::from(self.den))
                .saturating_mul(2)
                .saturating_sub(a.phase)
                .div_ceil(u128::from(self.num));
            a.external_phase = u128::from(self.divider()).saturating_sub(remaining) as u32;
            a.phase = 0;
        }
        a.external_phase += 2;
        while a.external_phase >= self.divider() {
            a.external_phase -= self.divider();
            self.audio_clock(&mut a, now, data);
        }
        self.audio = Some(a);
        true
    }

    fn audio_clock(&mut self, a: &mut Audio, at: Tick, data: bool) {
        if self.mck() {
            a.pins.mck = !a.pins.mck;
        }
        if a.running {
            a.sub += 1;
            if a.sub == if self.mck() { 128 / self.slot() } else { 1 } {
                a.sub = 0;
                a.pins.ck = !a.pins.ck;
                if a.pins.ck != self.idle() {
                    if a.synced {
                        a.synced = false;
                    } else if a.startup == 0 {
                        self.audio_sample(a, at, data);
                    }
                } else if a.startup != 0 {
                    a.startup -= 1;
                    if a.startup == 0 {
                        if matches!(self.standard(), AudioStandard::Left | AudioStandard::Right) {
                            self.audio_send(a);
                        } else {
                            a.pins.ws = !self.idle_ws();
                            a.synced = true;
                        }
                    }
                } else if a.bit == 0 && a.completed && self.cr1 & CR1_CSUSP != 0 {
                    self.stop(SR_SUSP);
                    a.running = false;
                    a.pins.ws = self.idle_ws();
                    a.pins.sd = false;
                } else {
                    self.audio_send(a);
                }
            }
        }
    }
}
