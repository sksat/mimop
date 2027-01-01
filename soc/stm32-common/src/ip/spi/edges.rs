//! A wired transfer uses the same CRC and FIFO completion as a frame exchange.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Master {
    pub(super) frame: Frame,
    pub(super) due: Tick,
    half: u64,
    edge: u8,
    prefix: u8,
    dummy: u8,
    chained: bool,
    received: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Slave {
    clock: bool,
    sync: bool,
    bits: u8,
    data: u16,
    sent: u16,
    drive: bool,
    count: u8,
}
impl<I: Generation> Controller<I> {
    /// Arm edge deadlines only for a transfer with a connected observer.
    pub fn observe_frame(&mut self) {
        if !matches!(self.active, Shift::Spi(_)) {
            return;
        }
        let Shift::Spi(frame) = std::mem::take(&mut self.active) else {
            return;
        };
        let half = u64::from(self.apb) << ((self.cr1 & CR1_BR_MASK) >> CR1_BR_SHIFT);
        let ti = self.cr2 & CR2_FRF != 0;
        let prefix = 2 * u8::from(ti);
        let dummy = 2 * u8::from(ti && frame.bits <= 5 && !self.receiving_only());
        let remaining = 2 * frame.bits + prefix + dummy - 1;
        let due = Tick(frame.end.0.saturating_sub(u64::from(remaining) * half));
        self.active = Shift::Master(Box::new(Master {
            frame,
            half,
            due,
            edge: 0,
            prefix,
            dummy,
            chained: false,
            received: 0,
        }));
    }
    pub fn slave_pads(&mut self, nss: bool, clock: bool, data: bool) -> Option<bool> {
        if self.i2s_selected() || !self.clock_enabled || self.cr1 & CR1_SPE == 0 {
            return None;
        }
        let ti = self.cr2 & CR2_FRF != 0;
        if self.cr1 & CR1_MSTR != 0 {
            if !ti && !nss && self.cr1 & CR1_SSM == 0 && self.cr2 & CR2_SSOE == 0 {
                self.errors |= SR_MODF;
                self.cr1 &= !(CR1_MSTR | CR1_SPE);
                self.active = Shift::Idle;
            }
            return None;
        }
        let released = if self.cr1 & CR1_SSM == 0 {
            nss
        } else {
            self.cr1 & CR1_SSI != 0
        };
        if !ti && released {
            // A partial word cannot update the receive register or CRC.
            self.active = Shift::Idle;
            return None;
        }
        let idle = !ti && self.cr1 & CR1_CPOL != 0;
        let phase = ti || self.cr1 & CR1_CPHA != 0;
        let lsb = self.cr1 & CR1_LSBFIRST != 0;
        if let Shift::TiHold { until, level, .. } = self.active {
            if ti && !(nss && clock) {
                return until.map(|_| level);
            }
            self.active = Shift::Idle;
        }
        if matches!(self.active, Shift::Idle) {
            if ti && !(nss && clock) {
                return None;
            }
            let bits = self.bits();
            let drive = !self.receiving_only()
                && (!self.tx.is_empty() || self.crc_phase.remaining().is_some());
            // Present CPHA=0 data without consuming a word on an unclocked NSS pulse.
            if !ti && clock == idle {
                if phase || !drive {
                    return None;
                }
                let word = if self.crc_phase.remaining().is_some() {
                    self.outgoing(bits)
                } else {
                    self.tx.clone().pop_word(Self::width(bits)) as u16
                };
                let bit = if lsb { 0 } else { bits - 1 };
                return Some(word & (1 << bit) != 0);
            }
            let sent = self.outgoing(bits);
            self.active = Shift::Slave(Slave {
                clock: idle,
                sync: ti,
                bits,
                data: 0,
                sent,
                drive,
                count: 0,
            });
        }
        let Shift::Slave(s) = &mut self.active else {
            return None;
        };
        let transition = s.clock != clock;
        s.clock = clock;
        if s.sync {
            if transition && !clock {
                s.sync = false;
            }
            return None;
        }
        if ti && transition && !clock && nss && s.count + 1 < s.bits {
            self.errors |= SR_FRE;
            self.active = Shift::Idle;
            return None;
        }
        let sample = (clock == idle) == phase;
        let index = if sample && !transition {
            s.count.saturating_sub(1)
        } else {
            s.count
        };
        let bit = if lsb {
            index
        } else {
            s.bits.saturating_sub(index + 1)
        };
        let output = (s.drive && bit < 16).then(|| s.sent & (1 << bit) != 0);
        if transition && sample && s.count < s.bits {
            let shift = if lsb { s.count } else { s.bits - 1 - s.count };
            s.data |= u16::from(data) << shift;
            s.count += 1;
        }
        if clock == idle && s.count == s.bits {
            let Shift::Slave(done) = std::mem::take(&mut self.active) else {
                return None;
            };
            self.finish(done.sent, done.data, done.bits);
            if ti && nss && done.bits > 5 {
                let drive = !self.receiving_only()
                    && (!self.tx.is_empty() || self.crc_phase.remaining().is_some());
                let sent = self.outgoing(done.bits);
                self.active = Shift::Slave(Slave {
                    clock: false,
                    sync: false,
                    bits: done.bits,
                    data: 0,
                    sent,
                    drive,
                    count: 0,
                });
            }
        }
        output
    }
    // A late refill inherits the unfinished NSS interval without repeating an edge.
    pub(super) fn resume_pulse(&mut self, edge: u8, due: Tick, now: Tick) {
        self.observe_frame();
        if let Shift::Master(m) = &mut self.active {
            m.prefix = 4;
            m.edge = edge;
            m.due = due;
            m.frame.end.0 = due.0.saturating_add(
                u64::from(3 - edge) * m.half + 2 * u64::from(m.frame.bits) * m.half,
            );
            if edge == 2 && due == now {
                m.edge = 3;
                m.due.0 = m.due.0.saturating_add(m.half);
            }
        }
    }
    pub(super) fn sync_edges(
        &mut self,
        now: Tick,
        mut peer: Option<&mut Self>,
        mut device: Option<&mut impl SpiBus>,
    ) {
        while let Shift::Master(m) = &mut self.active {
            if m.due > now {
                return;
            }
            let ti = self.cr2 & CR2_FRF != 0;
            let idle = !ti && self.cr1 & CR1_CPOL != 0;
            let phase = ti || self.cr1 & CR1_CPHA != 0;
            if !ti && m.edge < m.prefix {
                // RM0444 Fig. 369. NSS rises half a cycle after the trailing edge.
                if let Some(s) = peer.as_mut() {
                    s.slave_pads(m.edge < 2, idle, false);
                }
                m.edge += 1;
                m.due.0 = m.due.0.saturating_add(m.half);
                continue;
            }
            let end_edge = m.prefix + 2 * m.frame.bits + m.dummy;
            if ti && m.edge == end_edge - 2 {
                m.chained = !self.tx.is_empty() || self.cr1 & CR1_CRCNEXT != 0;
            }
            let nss = if ti {
                m.edge < m.prefix || m.chained
            } else {
                self.cr2 & CR2_SSOE == 0 || self.cr1 & CR1_SSM != 0
            };
            let leading = m.edge.is_multiple_of(2);
            let payload = (m.prefix..end_edge - m.dummy).contains(&m.edge);
            let i = (m.edge.saturating_sub(m.prefix) / 2).min(m.frame.bits - 1);
            let bit = if m.frame.lsb { i } else { m.frame.bits - 1 - i };
            let data = payload && m.frame.word & (1 << bit) != 0;
            if m.edge == 0
                && let Some(s) = peer.as_mut()
            {
                s.slave_pads(nss, idle, data);
            }
            let input = peer
                .as_mut()
                .and_then(|s| s.slave_pads(nss, idle ^ leading, data));
            if payload
                && leading != phase
                && input.unwrap_or_else(|| self.pads.as_ref().is_none_or(|p| p.input))
            {
                m.received |= 1 << bit;
            }
            m.edge += 1;
            if m.edge < end_edge {
                m.due = Tick(m.due.0.saturating_add(m.half));
                continue;
            }
            let Shift::Master(done) = std::mem::take(&mut self.active) else {
                return;
            };
            let end = done.frame.end;
            let frame = done.frame;
            if let Some(port) = device.as_mut().filter(|p| p.has_frame_device()) {
                let reply = engine::exchange(*port, frame.word, frame.bits, frame.lsb);
                self.finish(frame.word, reply, frame.bits);
                if ti || I::pulse(self.cr1, self.cr2) {
                    port.pulse();
                }
            } else {
                self.finish(frame.word, done.received, frame.bits);
            }
            if end.0 == u64::MAX {
                return;
            }
            if !ti && I::pulse(self.cr1, self.cr2) {
                self.active = Shift::NssRelease(Tick(end.0.saturating_add(done.half)));
            }
            self.start(end);
            if peer.is_some() {
                self.observe_frame();
            }
            if done.chained
                && let Shift::Master(next) = &mut self.active
            {
                next.frame.end = Tick(
                    next.frame
                        .end
                        .0
                        .saturating_sub(u64::from(next.prefix) * next.half),
                );
                next.prefix = 0;
            }
        }
        if let Shift::NssRelease(t) = self.active
            && t <= now
        {
            if let Some(s) = peer {
                s.slave_pads(true, self.cr1 & CR1_CPOL != 0, false);
            }
            let half = u64::from(self.apb) << ((self.cr1 & CR1_BR_MASK) >> CR1_BR_SHIFT);
            self.active = Shift::NssHigh(Tick(t.0.saturating_add(2 * half)));
        }
    }
    pub(super) fn edges_valid(&self) -> bool {
        match &self.active {
            Shift::NssRelease(_) | Shift::NssHigh(_) => {
                self.master_enabled() && self.cr2 & CR2_FRF == 0 && I::pulse(self.cr1, self.cr2)
            }
            Shift::TiHold { pin, .. } => {
                *pin < 64 && self.cr2 & CR2_FRF != 0 && self.cr1 & (CR1_SPE | CR1_MSTR) == CR1_SPE
            }
            Shift::Slave(s) => {
                s.bits == self.bits()
                    && s.count <= s.bits
                    && (s.count < s.bits
                        || self.cr1 & CR1_CPHA == 0 && s.clock != (self.cr1 & CR1_CPOL != 0))
            }
            Shift::Master(m) => {
                m.half > 0
                    && (matches!(m.prefix, 0 | 2) || m.prefix == 4 && I::pulse(self.cr1, self.cr2))
                    && matches!(m.dummy, 0 | 2)
                    && u16::from(m.edge)
                        < 2 * u16::from(m.frame.bits) + u16::from(m.prefix + m.dummy)
                    && m.due <= m.frame.end
            }
            _ => true,
        }
    }
}

/// Resolve only an externally changed NSS or clock pad. No instruction-time GPIO polling.
pub fn sample_external<I: Generation, P: crate::ip::gpio::GpioPortInstance>(
    spi: &mut [Controller<I>],
    gpio: &mut [crate::ip::gpio::GpioPort<P>],
    table: &crate::pin_functions::Signals,
    changed: usize,
    now: Tick,
) -> Option<usize> {
    use crate::ip::gpio::reg::{AFRH, AFRL, MODER};
    let active = |key: u8, af: u8| {
        let pin = usize::from(key % 16);
        gpio.get(usize::from(key / 16)).is_some_and(|p| {
            p.config(MODER) >> (2 * pin) & 3 == 2
                && p.config(if pin < 8 { AFRL } else { AFRH }) >> (4 * (pin % 8)) & 15
                    == u32::from(af)
        })
    };
    let start = table.partition_point(|r| usize::from(r.0) < changed);
    let signal = table[start..]
        .iter()
        .take_while(|r| usize::from(r.0) == changed)
        .find(|r| active(r.0, r.1))?
        .2
        .iter()
        .find(|n| {
            n.starts_with("SPI")
                && (n.ends_with("_SCK")
                    || n.ends_with("_NSS")
                    || n.ends_with("_MOSI")
                    || n.ends_with("_MISO"))
        })?;
    let i = usize::from(signal.as_bytes()[3].checked_sub(b'1')?);
    let ctl = spi.get_mut(i)?;
    if !ctl.clock_enabled {
        return None;
    }
    if !signal.ends_with("_NSS") && ctl.begin_pad_observation(now) {
        ctl.route_spi(i, gpio, table, false);
        return Some(i);
    }
    ctl.master_input(
        changed as u8,
        gpio[changed / 16].pad_levels() & (1 << (changed % 16)) != 0,
    );
    if signal.ends_with("_MISO") {
        return None;
    }
    if signal.ends_with("_MOSI") {
        if let Shift::Audio(a) = &mut ctl.active {
            a.sd_input = gpio[changed / 16].pad_levels() & (1 << (changed % 16)) != 0;
        }
        return None;
    }
    let mut pads = [None; 4];
    for &(key, af, names) in table {
        for name in names {
            if !name.starts_with(&signal[..5]) {
                continue;
            }
            let n = match &name[5..] {
                "NSS" => 0,
                "SCK" => 1,
                "MOSI" => 2,
                "MISO" => 3,
                _ => continue,
            };
            if active(key, af) {
                pads[n] = Some((usize::from(key / 16), usize::from(key % 16)));
            }
        }
    }
    let level = |(p, n): (usize, usize)| gpio[p].pad_levels() & (1 << n) != 0;
    let high = pads[0].is_none_or(level);
    let ck = pads[1].is_some_and(level);
    let output = if ctl.i2s_selected() {
        if ctl.i2scfgr & 512 != 0 {
            return None;
        }
        let bit = ctl.i2s_input(ck, high, pads[2].is_some_and(level), now);
        bit.and_then(|v| pads[2].map(|pad| (pad, Some(v))))
    } else {
        if ctl.cr1 & CR1_SPE == 0 {
            return None;
        }
        let master = ctl.cr1 & CR1_MSTR != 0;
        let data = pads[if ctl.cr1 & CR1_BIDIMODE != 0 { 3 } else { 2 }].is_some_and(level);
        let bit = ctl.slave_pads(high, ck, data);
        if ctl.cr2 & CR2_FRF != 0
            && matches!(ctl.active, Shift::Idle)
            && let (Some((p, n)), Some(level)) = (pads[3], bit)
        {
            // TI resynchronization takes strictly more than four and fewer than six PCLKs.
            let br = (ctl.cr1 & CR1_BR_MASK) >> CR1_BR_SHIFT;
            let delay = ((1u64 << br) + 5) * u64::from(ctl.apb);
            ctl.active = Shift::TiHold {
                until: Some(Tick(now.0.saturating_add(delay))),
                pin: (p * 16 + n) as u8,
                level,
            };
        }
        if master {
            None
        } else {
            pads[3].map(|pad| (pad, bit))
        }
    };
    if let Some(((p, n), v)) = output {
        gpio[p].set_af_output(n, v);
    }
    Some(i)
}

/// Derived from the GPIO mux and external drives. Shift phase belongs to Master.
#[derive(Clone, Debug)]
pub(super) struct Pads {
    clock: u8,
    data: Option<u8>,
    select: Option<u8>,
    sample: Option<u8>,
    input: bool,
}

impl<I: Generation> Controller<I> {
    /// Settle earlier edges with the undriven input before accepting a new pad level.
    pub fn begin_pad_observation(&mut self, now: Tick) -> bool {
        if self.pads.is_some() || !self.master_enabled() || !self.clock_enabled {
            return false;
        }
        if matches!(self.active, Shift::Spi(_)) {
            self.observe_frame();
            self.sync_edges(now, None, None::<&mut Disconnected>);
        }
        true
    }
    pub fn master_input(&mut self, key: u8, high: bool) {
        if let Some(p) = &mut self.pads
            && p.sample == Some(key)
        {
            p.input = high;
        }
    }
    pub fn master_enabled(&self) -> bool {
        !self.i2s_selected() && self.cr1 & (CR1_MSTR | CR1_SPE) == CR1_MSTR | CR1_SPE
    }
    pub fn bind_master(
        &mut self,
        [nss, clock, mosi, miso]: [Option<u8>; 4],
        wired: bool,
        external: impl Fn(u8) -> Option<bool>,
    ) {
        self.pads = None;
        let Some(clock) = clock else { return };
        if !self.master_enabled() {
            return;
        }
        if self.cr1 & CR1_SSM == 0
            && self.cr2 & (CR2_FRF | CR2_SSOE) == 0
            && nss.and_then(&external) == Some(false)
        {
            self.slave_pads(false, false, false);
            return;
        }
        let sample = if self.cr1 & CR1_BIDIMODE != 0 {
            mosi
        } else {
            miso
        };
        let input = sample.and_then(&external);
        if !wired
            && !matches!(self.active, Shift::Master(_))
            && input.is_none()
            && external(clock).is_none()
            && mosi.and_then(&external).is_none()
        {
            return;
        }
        let select = nss.filter(|_| {
            self.cr2 & CR2_FRF != 0 || self.cr2 & CR2_SSOE != 0 && self.cr1 & CR1_SSM == 0
        });
        self.pads = Some(Pads {
            clock,
            data: mosi,
            select,
            sample,
            input: input.unwrap_or(true),
        });
        self.observe_frame();
    }
    pub fn publish_master(&self, mut set: impl FnMut(u8, Option<bool>)) {
        let Some(p) = &self.pads else { return };
        let enabled = self.clock_enabled && self.master_enabled();
        let ti = self.cr2 & CR2_FRF != 0;
        let idle = !ti && self.cr1 & CR1_CPOL != 0;
        let (clock, data) = if let Shift::Master(m) = &self.active {
            let i = (m
                .edge
                .saturating_sub(m.prefix + u8::from(ti || self.cr1 & CR1_CPHA != 0))
                / 2)
            .min(m.frame.bits - 1);
            let bit = if m.frame.lsb { i } else { m.frame.bits - 1 - i };
            (
                idle ^ (m.edge >= m.prefix && m.edge % 2 != 0 || ti && m.edge == 1),
                m.frame.word & (1 << bit) != 0,
            )
        } else {
            (idle, false)
        };
        set(p.clock, enabled.then_some(clock));
        if let Some(k) = p.select {
            let pulse = match &self.active {
                Shift::NssHigh(_) => true,
                Shift::Master(m) if ti => (m.edge > 0 && m.edge <= m.prefix) || m.chained,
                Shift::Master(m) => m.prefix == 4 && matches!(m.edge, 1 | 2),
                _ => false,
            };
            set(k, enabled.then_some(pulse));
        }
        // CPHA=1 samples the final bit on the edge that ends the frame.
        if let Some(k) = p.data {
            if !enabled || self.receiving_only() {
                set(k, None);
            } else if matches!(self.active, Shift::Master(_)) {
                set(k, Some(data));
            }
        }
    }
    pub fn drive_spi<P: crate::ip::gpio::GpioPortInstance>(
        &mut self,
        gpio: &mut [crate::ip::gpio::GpioPort<P>],
    ) {
        if let Shift::TiHold { pin, until, .. } = self.active
            && (until.is_none()
                || self.cr2 & CR2_FRF == 0
                || self.cr1 & (CR1_MSTR | CR1_SPE) != CR1_SPE)
        {
            if let Some(port) = gpio.get_mut(usize::from(pin / 16)) {
                port.set_af_output(usize::from(pin % 16), None);
            }
            self.active = Shift::Idle;
        }
        self.publish_master(|k, v| gpio[usize::from(k / 16)].set_af_output(usize::from(k % 16), v));
    }
    pub fn route_spi<P: crate::ip::gpio::GpioPortInstance>(
        &mut self,
        i: usize,
        gpio: &mut [crate::ip::gpio::GpioPort<P>],
        table: &crate::pin_functions::Signals,
        wired: bool,
    ) {
        use crate::ip::gpio::reg::{AFRH, AFRL, MODER};
        if let Some(p) = self.pads.take() {
            for k in [Some(p.clock), p.data, p.select].into_iter().flatten() {
                gpio[usize::from(k / 16)].set_af_output(usize::from(k % 16), None);
            }
        }
        if !self.master_enabled() {
            self.pads = None;
            return;
        }
        let mut keys = [None; 4];
        for &(key, af, names) in table {
            for name in names {
                let Some([id, b'_', suffix @ ..]) = name.strip_prefix("SPI").map(str::as_bytes)
                else {
                    continue;
                };
                if usize::from(*id) != usize::from(b'1') + i {
                    continue;
                }
                let j = match suffix {
                    b"NSS" => 0,
                    b"SCK" => 1,
                    b"MOSI" => 2,
                    b"MISO" => 3,
                    _ => continue,
                };
                let Some(p) = gpio.get(usize::from(key / 16)) else {
                    continue;
                };
                let n = usize::from(key % 16);
                if p.config(MODER) >> (2 * n) & 3 == 2
                    && p.config(if n < 8 { AFRL } else { AFRH }) >> (4 * (n % 8)) & 15
                        == u32::from(af)
                {
                    keys[j] = Some(key);
                }
            }
        }
        self.bind_master(keys, wired, |k| {
            gpio[usize::from(k / 16)].external_inputs()[usize::from(k % 16)]
        });
        self.drive_spi(gpio);
    }
}
