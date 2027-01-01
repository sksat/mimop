//! RM0383 §20.4, RM0390 §26.6 and RM0444 §35.7 use a 16-bit shift register.
use super::*;
use mimop::components::audio::{AudioPort, AudioSample, AudioStandard};

const ENABLE: u32 = 1 << 10;
const MASTER: u32 = 1 << 9;
const RX: u32 = 1 << 8;
const SIDE: u32 = 1 << 2;
const MCK: u32 = 1 << 9;

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct I2sPins {
    pub ws: bool,
    pub ck: bool,
    pub sd: bool,
    pub mck: bool,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub(super) struct Audio {
    port: Option<AudioPort>,
    pins: I2sPins,
    outputs: Vec<(u8, AudioSignal)>,
    pub(super) sd_input: bool,
    num: u64,
    den: u64,
    phase: u128,
    external: Option<u16>,
    pub(super) due: Option<Tick>,
    sub: u8,
    bit: u8,
    right: bool,
    running: bool,
    lost: bool,
    queued: bool,
    side: bool,
    word: u32,
    pub(super) buffer: Option<u16>,
}

impl Audio {
    fn width(cfg: u32) -> u8 {
        16 + 8 * ((cfg >> 1) & 3) as u8
    }
    fn slot(cfg: u32) -> u8 {
        if cfg & 1 == 0 { 16 } else { 32 }
    }
    fn standard(cfg: u32) -> AudioStandard {
        match (cfg >> 4) & 3 {
            0 => AudioStandard::Philips,
            1 => AudioStandard::Left,
            2 => AudioStandard::Right,
            _ if cfg & 128 == 0 => AudioStandard::PcmShort,
            _ => AudioStandard::PcmLong,
        }
    }
    fn pcm(cfg: u32) -> bool {
        cfg & 48 == 48
    }
    fn enabled(cfg: u32) -> bool {
        cfg & ENABLE != 0
    }
    fn shift(cfg: u32) -> u8 {
        if Self::standard(cfg) == AudioStandard::Right {
            0
        } else {
            Self::slot(cfg) - Self::width(cfg)
        }
    }
    fn parts(cfg: u32) -> u8 {
        if Self::width(cfg) == 16 { 1 } else { 2 }
    }
    pub(super) fn valid(&self, cfg: u32) -> bool {
        self.bit < Self::slot(cfg)
            && (Self::width(cfg) <= Self::slot(cfg) || (!self.running && self.due.is_none()))
            && self
                .external
                .is_none_or(|n| n < 511 && self.due.is_none() && self.den == 0)
            && self.sub < 128 / Self::slot(cfg)
            && self.port.as_ref().is_none_or(AudioPort::valid)
            && self.phase < 2 * u128::from(self.den.max(1))
            && (self.due.is_none() || self.num > 0 && self.den > 0 && Self::enabled(cfg))
    }
    pub(super) fn status(&self, cfg: u32) -> u32 {
        let mut sr = 0;
        if Self::enabled(cfg) {
            if self.running {
                sr |= SR_BSY;
            }
            if cfg & RX == 0 && self.buffer.is_none() {
                sr |= SR_TXE;
            }
            if cfg & RX != 0 && self.buffer.is_some() {
                sr |= SR_RXNE;
            }
            if self.side && !Self::pcm(cfg) {
                sr |= SIDE;
            }
        }
        sr
    }
    pub(super) fn schedule(&mut self, cfg: u32, pr: u32, enabled: bool, now: Tick) {
        if !enabled
            || self.den == 0
            || self.num == 0
            || !Self::enabled(cfg)
            || cfg & MASTER == 0
            || pr & 255 < 2
            || Self::width(cfg) > Self::slot(cfg)
            || now.0 == u64::MAX
        {
            self.due = None;
            return;
        }
        if !self.running && (cfg & RX != 0 || self.buffer.is_some()) {
            self.running = true;
        }
        if self.due.is_some() || !self.running && pr & MCK == 0 && self.pins.ck == (cfg & 8 != 0) {
            return;
        }
        let divisor = 2 * (pr & 255) + ((pr >> 8) & 1);
        let den = u128::from(self.den) * 2;
        let period = u128::from(self.num) * u128::from(divisor);
        let ticks = period.saturating_sub(self.phase).div_ceil(den);
        self.phase = self.phase + ticks * den - period;
        self.due = Some(Tick(
            now.0
                .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX)),
        ));
    }
    fn load(&mut self, cfg: u32, now: Tick) {
        let width = Self::width(cfg);
        let slot = Self::slot(cfg);
        let mask = u32::MAX >> (32 - width);
        if self.bit == 0 {
            self.word = 0;
            if cfg & RX != 0 {
                let value = self
                    .port
                    .as_mut()
                    .and_then(|p| p.try_input(now, u8::from(self.right)));
                self.queued = value.is_some();
                self.word = (value.unwrap_or_default() as u32 & mask) << Self::shift(cfg);
            }
        }
        if cfg & RX == 0 && (self.bit == 0 || self.bit == 16 && Self::parts(cfg) == 2) {
            let data = u32::from(self.buffer.take().unwrap_or(0));
            let shift = if Self::parts(cfg) == 1 {
                Self::shift(cfg)
            } else {
                16 - self.bit
            };
            self.word |= (data << shift) & (mask << Self::shift(cfg));
            self.side = self.right ^ (self.bit == 16 || Self::parts(cfg) == 1);
        }
        if cfg & RX != 0 && !self.queued {
            self.word |= u32::from(self.sd_input) << (slot - 1 - self.bit);
        }
        self.pins.sd = cfg & RX == 0 && self.word & (1 << (slot - 1 - self.bit)) != 0;
        self.pins.ws = Self::standard(cfg).ws(self.right, self.bit, slot);
    }
    fn sample(&mut self, cfg: u32, now: Tick, errors: &mut u32) {
        let slot = Self::slot(cfg);
        self.bit += 1;
        if cfg & RX != 0 && (self.bit == slot || self.bit == 16 && Self::parts(cfg) == 2) {
            if self.buffer.is_some() {
                *errors |= SR_OVR;
            } else if *errors & SR_OVR == 0 {
                self.side = self.right;
                let shift = if Self::parts(cfg) == 1 {
                    Self::shift(cfg)
                } else {
                    slot - self.bit
                };
                self.buffer = Some((self.word >> shift) as u16);
            }
        }
        if self.bit != slot {
            return;
        }
        if cfg & RX == 0
            && let Some(p) = &mut self.port
        {
            let shift = 32 - Self::width(cfg);
            let value = (((self.word >> Self::shift(cfg)) << shift) as i32) >> shift;
            p.capture(AudioSample {
                tick: now,
                channel: u8::from(self.right),
                value,
            });
        }
        self.bit = 0;
        self.right = !Self::pcm(cfg) && !self.right;
        if cfg & (MASTER | RX) == MASTER && !self.right && self.buffer.is_none() {
            self.running = false;
        }
    }
    fn edge(&mut self, cfg: u32, pr: u32, t: Tick, errors: &mut u32, extension: Option<&mut Spi>) {
        if pr & MCK != 0 {
            self.pins.mck = !self.pins.mck;
        }
        if self.running || self.pins.ck != (cfg & 8 != 0) {
            self.sub += 1;
            if pr & MCK == 0 || self.sub == 128 / Self::slot(cfg) {
                self.sub = 0;
                self.pins.ck = !self.pins.ck;
                if self.pins.ck != (cfg & 8 != 0) {
                    self.load(cfg, t);
                    self.sample(cfg, t, errors);
                }
                if let Some(ext) = extension {
                    ext.i2s_shared_clock(self.pins.ck, self.pins.ws, t);
                }
            }
        }
    }
    pub(super) fn sync(
        &mut self,
        cfg: u32,
        pr: u32,
        now: Tick,
        errors: &mut u32,
        mut extension: Option<&mut Spi>,
    ) {
        while let Some(t) = self.due.filter(|t| *t <= now) {
            self.due = None;
            self.edge(cfg, pr, t, errors, extension.as_deref_mut());
            self.schedule(cfg, pr, true, t);
        }
    }
}

impl<I: Generation> Controller<I> {
    /// Supply external CK, WS and SD levels. Only the active CK edge samples SD.
    pub fn i2s_input(&mut self, ck: bool, ws: bool, sd: bool, now: Tick) -> Option<bool> {
        let cfg = self.i2scfgr;
        let Shift::Audio(a) = &mut self.active else {
            return None;
        };
        if !self.clock_enabled
            || cfg & (MASTER | ENABLE) != ENABLE
            || a.lost
            || Audio::width(cfg) > Audio::slot(cfg)
        {
            return None;
        }
        let edge = a.pins.ck != ck && ck != (cfg & 8 != 0);
        a.pins.ck = ck;
        a.pins.ws = ws;
        if edge {
            let slot = Audio::slot(cfg);
            if ws != Audio::standard(cfg).ws(a.right, a.bit, slot) {
                if a.running {
                    self.errors |= SR_FRE;
                    a.lost = true;
                }
                return None;
            }
            a.running = true;
            if cfg & RX != 0 {
                if a.bit == 0 {
                    let value = a
                        .port
                        .as_mut()
                        .and_then(|p| p.try_input(now, u8::from(a.right)));
                    a.queued = value.is_some();
                    a.word = (value.unwrap_or_default() as u32
                        & (u32::MAX >> (32 - Audio::width(cfg))))
                        << Audio::shift(cfg);
                }
                if !a.queued {
                    a.word |= u32::from(sd) << (slot - 1 - a.bit);
                }
                a.pins.sd = sd;
            } else {
                if (a.bit == 0 || a.bit == 16 && Audio::parts(cfg) == 2) && a.buffer.is_none() {
                    self.errors |= SR_UDR;
                }
                a.load(cfg, now);
            }
            a.sample(cfg, now, &mut self.errors);
        }
        (cfg & RX == 0).then_some(a.pins.sd)
    }

    pub fn i2s_selected(&self) -> bool {
        self.i2scfgr & I2SCFGR_I2SMOD != 0
    }
    pub fn attached_audio(&self) -> Option<&AudioPort> {
        match &self.active {
            Shift::Attached(p) => Some(p),
            Shift::Audio(a) => a.port.as_ref(),
            _ => None,
        }
    }
    pub fn attach_audio(
        &mut self,
        route: Vec<(mimop::bus_component::BusSignal, u16)>,
    ) -> Result<(), String> {
        use mimop::bus_component::BusSignal::{Sdin, Sdout};
        if !self.id.i2s()
            || route
                .iter()
                .filter(|(s, _)| matches!(s, Sdin | Sdout))
                .count()
                != 1
        {
            return Err("this I2S controller requires exactly one SD direction".into());
        }
        self.attach_audio_port(route)
    }

    fn attach_audio_port(
        &mut self,
        route: Vec<(mimop::bus_component::BusSignal, u16)>,
    ) -> Result<(), String> {
        let mut p = AudioPort::default();
        p.set_route(route);
        match &mut self.active {
            Shift::Idle if self.cr1 & CR1_SPE == 0 => self.active = Shift::Attached(Box::new(p)),
            Shift::Audio(a) if a.port.is_none() => a.port = Some(p),
            _ => return Err("audio controller is occupied".into()),
        }
        Ok(())
    }
    /// A peripheral reset clears shift state while the board owns the sample queues.
    pub(super) fn detached_audio(&mut self) -> Shift {
        match std::mem::take(&mut self.active) {
            Shift::Attached(p) => Shift::Attached(p),
            Shift::Audio(mut a) => a
                .port
                .take()
                .filter(|p| !p.route().is_empty())
                .map_or(Shift::Idle, |p| Shift::Attached(Box::new(p))),
            _ => Shift::Idle,
        }
    }
    pub fn inherit_audio(&mut self, old: &mut Self) {
        if old.attached_audio().is_some() {
            self.active = old.detached_audio();
        }
    }
    pub fn audio_port(&mut self) -> Option<&mut AudioPort> {
        match &mut self.active {
            Shift::Audio(a) => Some(a.port.get_or_insert_with(Default::default)),
            Shift::Attached(p) => Some(p),
            _ => None,
        }
    }
    pub fn i2s_pins(&self) -> Option<I2sPins> {
        if let Shift::Audio(a) = &self.active {
            Some(a.pins)
        } else {
            None
        }
    }
    pub fn i2s_kernel(&mut self, ratio: Option<(u64, u64)>, now: Tick) {
        let (num, den) = ratio.unwrap_or_default();
        self.set_i2s_clock(num, den, now);
        if ratio.is_some()
            && let Shift::Audio(a) = &mut self.active
        {
            a.external = None;
        }
        if ratio.is_none()
            && let Shift::Audio(a) = &mut self.active
        {
            a.external.get_or_insert(0);
        }
    }

    /// Count two half-periods per kernel cycle, retaining odd-divider phase.
    pub fn i2s_ckin(&mut self, now: Tick, extension: Option<&mut Spi>) -> bool {
        let cfg = self.i2scfgr;
        let pr = self.i2spr;
        if !self.clock_enabled
            || cfg & MASTER == 0
            || !Audio::enabled(cfg)
            || self.audio_error().is_some()
        {
            return false;
        }
        let Shift::Audio(a) = &mut self.active else {
            return false;
        };
        let Some(phase) = &mut a.external else {
            return false;
        };
        if !a.running && (cfg & RX != 0 || a.buffer.is_some()) {
            a.running = true;
        }
        if !a.running && pr & MCK == 0 && a.pins.ck == (cfg & 8 != 0) {
            return false;
        }
        let divisor = (2 * (pr & 255) + ((pr >> 8) & 1)) as u16;
        *phase += 2;
        if *phase < divisor {
            return false;
        }
        *phase -= divisor;
        a.edge(cfg, pr, now, &mut self.errors, extension);
        true
    }
    pub fn set_i2s_clock(&mut self, num: u64, den: u64, now: Tick) {
        if let Shift::Audio(a) = &mut self.active {
            if (a.num, a.den) != (num, den) {
                a.due = None;
                a.external = None;
                a.num = num;
                a.den = den;
                a.phase = 0;
            }
            a.schedule(self.i2scfgr, self.i2spr, self.clock_enabled, now);
        }
    }
    pub(super) fn audio_error(&self) -> Option<&'static str> {
        let cfg = self.i2scfgr;
        if !Audio::enabled(cfg) {
            return None;
        }
        if Audio::width(cfg) > Audio::slot(cfg) {
            Some("I2S data length")
        } else if cfg & MASTER != 0 && self.i2spr & 255 < 2 {
            Some("I2S reserved prescaler")
        } else {
            None
        }
    }
    pub(super) fn select_audio(&mut self, cfg: u32) {
        let preload = self.i2scfgr & (ENABLE | RX) == 0 && cfg & (ENABLE | RX) == ENABLE;
        self.i2scfgr = cfg;
        self.errors &= !SR_UDR;
        if self.i2s_selected() {
            if !matches!(self.active, Shift::Audio(_)) {
                let mut a = Box::<Audio>::default();
                if let Shift::Attached(p) = std::mem::take(&mut self.active) {
                    a.port = Some(*p);
                }
                self.active = Shift::Audio(a);
            }
            if let Shift::Audio(a) = &mut self.active {
                **a = Audio {
                    buffer: if preload { a.buffer } else { None },
                    num: a.num,
                    den: a.den,
                    port: a.port.take(),
                    pins: I2sPins {
                        ck: cfg & 8 != 0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
            }
        } else if matches!(self.active, Shift::Audio(_)) {
            self.active = self.detached_audio();
        }
    }
}

impl Spi {
    /// Commit both routes together so a busy extension cannot leave half a link.
    pub fn attach_duplex(
        &mut self,
        ext: &mut Spi,
        route: Vec<(mimop::bus_component::BusSignal, u16)>,
    ) -> Result<(), String> {
        let mut secondary = ext.clone();
        secondary.attach_audio_port(route.clone())?;
        self.attach_audio_port(route)?;
        *ext = secondary;
        Ok(())
    }

    pub fn i2s_shared_clock(&mut self, ck: bool, ws: bool, now: Tick) {
        if let Shift::Audio(a) = &self.active {
            let sd = a.sd_input;
            self.i2s_input(ck, ws, sd, now);
        }
    }

    pub fn sync_extension(&mut self, now: Tick, extension: &mut Spi) {
        if let Shift::Audio(a) = &mut self.active {
            a.sync(
                self.i2scfgr,
                self.i2spr,
                now,
                &mut self.errors,
                Some(extension),
            );
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum AudioSignal {
    Clock,
    Word,
    Data,
    MasterClock,
}

impl<I: Generation> Controller<I> {
    pub fn release_i2s<P: crate::ip::gpio::GpioPortInstance>(
        &mut self,
        gpio: &mut [crate::ip::gpio::GpioPort<P>],
    ) {
        if let Shift::Audio(a) = &mut self.active {
            for (key, _) in a.outputs.drain(..) {
                if let Some(p) = gpio.get_mut(usize::from(key / 16)) {
                    p.set_af_output(usize::from(key % 16), None);
                }
            }
        }
    }

    /// Cache routes at configuration time so each clock edge only touches connected pins.
    pub fn route_i2s<P: crate::ip::gpio::GpioPortInstance>(
        &mut self,
        i: usize,
        gpio: &mut [crate::ip::gpio::GpioPort<P>],
        table: &crate::pin_functions::Signals,
    ) {
        self.route_audio(i, gpio, table, false);
    }

    pub fn refresh_sd<P: crate::ip::gpio::GpioPortInstance>(
        &mut self,
        i: usize,
        gpio: &[crate::ip::gpio::GpioPort<P>],
        table: &crate::pin_functions::Signals,
        key: usize,
        extension: bool,
    ) {
        use crate::ip::gpio::reg::{AFRH, AFRL, MODER};
        let Shift::Audio(a) = &mut self.active else {
            return;
        };
        if self.i2scfgr & (RX | ENABLE) != RX | ENABLE {
            return;
        }
        let port = &gpio[key / 16];
        let n = key % 16;
        if port.config(MODER) >> (2 * n) & 3 != 2 {
            return;
        }
        let af = port.config(if n < 8 { AFRL } else { AFRH }) >> (4 * (n % 8)) & 15;
        let lookup = if extension {
            crate::pin_functions::i2s_ext_af
        } else {
            crate::pin_functions::i2s_af
        };
        if lookup(
            table,
            key as u16,
            mimop::bus_component::BusSignal::Sdin,
            i as u8 + 1,
        ) == Some(af)
        {
            a.sd_input = port.pad_levels() & (1 << n) != 0;
        }
    }

    pub fn route_extension<P: crate::ip::gpio::GpioPortInstance>(
        &mut self,
        i: usize,
        gpio: &mut [crate::ip::gpio::GpioPort<P>],
        table: &crate::pin_functions::Signals,
    ) {
        self.route_audio(i, gpio, table, true);
    }

    fn route_audio<P: crate::ip::gpio::GpioPortInstance>(
        &mut self,
        i: usize,
        gpio: &mut [crate::ip::gpio::GpioPort<P>],
        table: &crate::pin_functions::Signals,
        extension: bool,
    ) {
        use crate::ip::gpio::reg::{AFRH, AFRL, MODER};
        self.release_i2s(gpio);
        let Shift::Audio(a) = &mut self.active else {
            return;
        };
        if let Some(p) = &mut a.port {
            p.refresh(|signal, key| {
                let Some(port) = gpio.get(usize::from(key / 16)) else {
                    return false;
                };
                let n = usize::from(key % 16);
                let af = port.config(if n < 8 { AFRL } else { AFRH }) >> (4 * (n % 8)) & 15;
                use mimop::bus_component::BusSignal::{Sdin, Sdout};
                let extra = crate::pin_functions::i2s_ext_af(table, key, signal, i as u8 + 1);
                if matches!(signal, Sdout | Sdin)
                    && extension == extra.is_some()
                    && (signal == Sdin) != (self.i2scfgr & RX != 0)
                {
                    return false;
                }
                port.config(MODER) >> (2 * n) & 3 == 2
                    && extra
                        .or_else(|| crate::pin_functions::i2s_af(table, key, signal, i as u8 + 1))
                        == Some(af)
            });
        }
        if self.i2scfgr & ENABLE == 0 {
            return;
        }
        a.sd_input = false;
        for &(key, af, names) in table {
            let Some(port) = gpio.get(usize::from(key / 16)) else {
                continue;
            };
            let n = usize::from(key % 16);
            if port.config(MODER) >> (2 * n) & 3 != 2
                || port.config(if n < 8 { AFRL } else { AFRH }) >> (4 * (n % 8)) & 15
                    != u32::from(af)
            {
                continue;
            }
            for name in names {
                let Some([id, b'_', suffix @ ..]) = name.strip_prefix("I2S").map(str::as_bytes)
                else {
                    continue;
                };
                if usize::from(*id) != usize::from(b'1') + i {
                    continue;
                }
                // Only SD is independent on a slave sharing its parent's clocks.
                let suffix = match suffix {
                    b"ext_SD" if extension => b"SD".as_slice(),
                    _ if extension => continue,
                    b"SD" => suffix,
                    _ if self.i2scfgr & MASTER == 0 => continue,
                    _ => suffix,
                };
                let signal = match suffix {
                    b"CK" => AudioSignal::Clock,
                    b"WS" => AudioSignal::Word,
                    b"MCK" if self.i2spr & MCK != 0 => AudioSignal::MasterClock,
                    b"SD" if self.i2scfgr & RX == 0 => AudioSignal::Data,
                    b"SD" => {
                        a.sd_input = port.pad_levels() & (1 << n) != 0;
                        continue;
                    }
                    _ => continue,
                };
                a.outputs.push((key, signal));
            }
        }
        self.drive_i2s(gpio);
    }

    pub fn drive_i2s<P: crate::ip::gpio::GpioPortInstance>(
        &self,
        gpio: &mut [crate::ip::gpio::GpioPort<P>],
    ) {
        if let Shift::Audio(a) = &self.active {
            for &(key, s) in &a.outputs {
                let level = match s {
                    AudioSignal::Clock => a.pins.ck,
                    AudioSignal::Word => a.pins.ws,
                    AudioSignal::Data => a.pins.sd,
                    AudioSignal::MasterClock => a.pins.mck,
                };
                if let Some(p) = gpio.get_mut(usize::from(key / 16)) {
                    p.set_af_output(usize::from(key % 16), self.clock_enabled.then_some(level));
                }
            }
        }
    }
}
