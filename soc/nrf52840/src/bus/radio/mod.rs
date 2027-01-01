use super::crypto::Accelerator;
use super::{Bus, Signal, V7mBus, register};
use crate::bus::Dma;
use mimop::air::{Medium, Packet};
use serde::{Deserialize, Serialize};

mod coded;
mod packet;
pub(super) const MASK: u32 = 0x8fff4ff;

impl Bus {
    /// Select how to interpret the first four MAC octets. The PS omits both conventions.
    pub fn configure_mhr_match(&mut self, compare_ones: bool, little_endian: bool) {
        self.radio.mhr_format = Some((compare_ones, little_endian));
    }
    /// Route a batch before the corresponding preambles reach this receiver.
    pub fn inject_air(&mut self, air: Medium) {
        self.radio.input.packets.extend(air.packets);
        if let Some(&(end, _)) = self.radio.pending.iter().find(|e| e.1 == 17) {
            let deadline = self.radio.cca_deadline(self.now, end);
            if deadline < end {
                self.radio.cancel(17);
                self.radio.queue(deadline, 17);
                self.schedule();
            }
        }
        if self.radio.state == 3 && self.radio.waiting && !self.radio.receiving(self.now) {
            self.radio.listen(self.now);
            self.schedule();
        }
    }
    /// Supply a measured correlator peak at the current receiver tick.
    pub fn cca_peak(&mut self, level: u8) {
        let r = &mut self.radio;
        if !r.pending.iter().any(|e| e.1 == 17)
            || r.cca & 3 == 0
            || r.cca >> 24 == 0
            || u32::from(level) <= r.cca >> 16 & 255
        {
            return;
        }
        r.peaks = r.peaks.saturating_add(1);
        if r.peaks >= r.cca >> 24 && r.cca & 3 != 2 {
            r.cancel(17);
            r.scan_done(self.now, 17);
            self.finish_device(28, 0x40001000);
            self.propagate();
        }
    }
    pub fn take_transmissions(&mut self) -> Medium {
        let r = &mut self.radio;
        let mut air = std::mem::take(&mut r.output);
        // Early export predicts the unsampled tail. A peer owns its copy from here on.
        if let Some(tx) = &mut r.tx
            && !tx.exported
        {
            if !self.power.accessible(tx.next, tx.end - tx.next) {
                self.failure = Some("RADIO EasyDMA preview in unpowered RAM".into());
                return air;
            }
            tx.exported = true;
            let mut bytes = tx.bytes.clone();
            bytes.extend_from_slice(&self.ram[tx.next..tx.end]);
            let start = tx.start;
            if let Some(packet) = r.transmit(start, &bytes) {
                air.packets.push(packet)
            } else {
                self.failure = Some("invalid RADIO TX frame".into())
            }
        }
        air
    }
}

#[derive(Serialize, Deserialize)]
struct Tx {
    start: u64,
    bytes: Vec<u8>,
    next: usize,
    end: usize,
    exported: bool,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Radio {
    tx: Option<Tx>,
    pub signal: Signal,
    reg: [u32; 25],
    power: u32,
    shorts: u32,
    fast: u32,
    mode: u8,
    state: u32,
    input: Medium,
    output: Medium,
    selected: usize,
    waiting: bool,
    ptr: u32,
    transferred: usize,
    deferred_tx: Option<u64>,
    matched: u32,
    ok: bool,
    rxcrc: u32,
    rssi: u32,
    sfd: u32,
    edcnt: u32,
    ed: u32,
    cca: u32,
    peaks: u32,
    scan_start: u64,
    pub(super) mhr_format: Option<(bool, bool)>,
    mhr_pattern: u32,
    mhr_mask: Option<u32>,
    devices: [u32; 17],
    dai: u32,
    counter: Option<u64>,
    pending: Vec<(u64, u32)>,
}

impl Default for Radio {
    fn default() -> Self {
        let mut reg = [0; 25];
        reg[2] = 2;

        reg[21] = 0x40;
        Self {
            tx: None,
            reg,
            signal: Default::default(),
            power: 1,
            shorts: 0,
            fast: 0,
            mode: 0,
            state: 0,
            input: Medium::default(),
            output: Medium::default(),
            selected: 0,
            waiting: false,
            ptr: 0,
            transferred: 0,
            deferred_tx: None,
            matched: 0,
            ok: false,
            rxcrc: 0,
            rssi: 0,
            sfd: 0xa7,
            edcnt: 0,
            ed: 0,
            cca: 0x052d0000,
            peaks: 0,
            scan_start: 0,
            mhr_format: None,
            mhr_pattern: 0,
            mhr_mask: None,
            devices: [0; 17],
            dai: 0,
            counter: None,
            pending: vec![],
        }
    }
}

impl Radio {
    pub(crate) fn requests_hf(&self) -> bool {
        self.state != 0
    }
    pub fn valid(&self) -> bool {
        self.tx
            .as_ref()
            .is_none_or(|t| t.next <= t.end && t.end <= super::SIZE as usize)
            && self.signal.valid(MASK)
            && self.pending.iter().map(|e| e.0).min() == self.signal.due
            && self.reg[11] < 8
            && self.matched < 8
            && self.reg[6] >> 16 & 7 <= 4
            && self
                .pending
                .iter()
                .all(|e| matches!(e.1, 0 | 1 | 2 | 3 | 4 | 7 | 10 | 15 | 17 | 20 | 31))
    }
    fn scan(&mut self, now: u64, event: u32) -> Option<()> {
        if self.mode != 15
            || !matches!(self.state, 2 | 3)
            || self.pending.iter().any(|e| e.1 == event)
        {
            return None;
        }
        let mut end = now + 8192;
        if event == 15 {
            end += 8192 * self.edcnt as u64;
        } else {
            self.peaks = 0;
            self.scan_start = now;
            end = self.cca_deadline(now, end);
        }
        self.queue(end, event);
        Some(())
    }
    fn cca_deadline(&self, now: u64, mut end: u64) -> u64 {
        for p in &self.input.packets {
            if p.frequency != self.frequency() || p.start.saturating_add(p.duration) <= now {
                continue;
            }
            if self.cca & 7 == 4
                && (i32::from(p.level) + 92).max(0) as u32 / 4 > self.cca >> 8 & 255
            {
                end = end.min(p.start.max(now) + 1);
            }
            if matches!(self.cca & 7, 1 | 3) && p.mode == 15 && p.bytes.starts_with(&self.prefix(0))
            {
                end = end.min(p.start.saturating_add(10240).max(now + 1));
            }
        }
        end
    }
    fn scan_done(&mut self, now: u64, event: u32) {
        let start = if event == 15 {
            now.saturating_sub(8192 * (1 + self.edcnt as u64))
        } else {
            self.scan_start
        };
        let mut carrier = self.cca >> 24 != 0 && self.peaks >= self.cca >> 24;
        let mut peak = 0;
        for p in &self.input.packets {
            if p.frequency == self.frequency()
                && p.start < now
                && p.start.saturating_add(p.duration) > start
            {
                peak = peak.max((i32::from(p.level) + 92).max(0) as u32 / 4);
                carrier |= p.mode == 15
                    && p.bytes.starts_with(&self.prefix(0))
                    && p.start.saturating_add(10240) <= now;
            }
        }
        if event == 15 {
            self.ed = peak;
            if self.shorts & 0x10000 != 0 {
                self.disable(now, false)
            }
            return;
        }
        let energy = peak >= (self.cca >> 8 & 255);
        let busy = match self.cca & 7 {
            4 => peak > (self.cca >> 8 & 255),
            0 => energy,
            1 => carrier,
            2 => carrier && energy,
            _ => carrier || energy,
        };
        self.signal.raise(if busy { 1 << 18 } else { 1 << 17 });
        if busy && self.shorts & 0x2000 != 0 {
            self.disable(now, false)
        }
        if !busy && self.shorts & 0x21000 != 0 {
            self.tx = None;
            self.pending.clear();
            self.schedule();
            self.state = 2;
            if self.shorts & 4096 != 0 {
                self.enable(now, true, Some(2560))
            }
        }
    }
    pub(super) fn payload_due(&self, ptr: u32) -> Option<u64> {
        if self.state != 3 || self.ptr != ptr || self.waiting {
            return None;
        }
        self.pending.iter().find(|e| e.1 == 2).map(|e| e.0)
    }
    fn schedule(&mut self) {
        self.signal.due = self.pending.iter().map(|e| e.0).min()
    }
    fn queue(&mut self, t: u64, event: u32) {
        self.pending.push((t, event));
        self.schedule()
    }
    fn cancel(&mut self, event: u32) {
        self.pending.retain(|e| e.1 != event);
        self.schedule()
    }
    fn enable(&mut self, now: u64, tx: bool, delay: Option<u64>) {
        self.mode = self.reg[4] as u8;
        self.state = if tx { 9 } else { 1 };
        self.queue(
            now + delay.unwrap_or(if self.fast & 1 != 0 {
                2560
            } else if self.mode == 15 {
                8320
            } else {
                8960
            }),
            0,
        );
    }
    fn disabled(&mut self, now: u64, delay: Option<u64>) {
        self.state = 0;
        self.signal.raise(16);
        if self.shorts & 12 != 0 {
            self.enable(now, self.shorts & 4 != 0, delay)
        }
    }
    fn disable(&mut self, now: u64, end: bool) {
        self.counter = None;
        self.tx = None;
        self.pending.clear();
        self.schedule();
        self.waiting = false;
        let ticks = if self.state == 3 && self.mode == 15 {
            32
        } else if self.state == 11 {
            if self.mode == 15 {
                1344
            } else if self.bit() == 32 {
                256
            } else {
                384
            }
        } else {
            0
        };
        let tifs = (end && self.fast & 1 == 0 && self.reg[17] != 0 && self.shorts & 12 != 0)
            .then_some(self.reg[17] as u64 * 64);
        if ticks == 0 {
            self.disabled(now, tifs)
        } else {
            self.state = if self.state == 3 { 4 } else { 12 };
            self.queue(now + ticks, 4);
            if let Some(t) = tifs {
                self.queue(now + t.max(ticks + 1), 0)
            }
        }
    }
    fn frame(&mut self, start: u64, duration: u64, prefix: usize) {
        if matches!(self.mode, 5 | 6) {
            self.queue(start + 336 * 64, 1);
            if self.mode == 6 && self.state == 3 {
                self.queue(start + 352 * 64, 20)
            }
            self.queue(start + duration - 27 * self.bit(), 2);
            self.queue(start + duration, 3);
            return;
        }
        self.queue(start + prefix as u64 * 8 * self.bit(), 1);
        self.queue(
            start + duration - 8 * self.bit() * u64::from(self.reg[13] & 3),
            2,
        );
        self.queue(start + duration, 3);
    }
    fn receiving(&self, now: u64) -> bool {
        self.pending.iter().any(|e| e.1 == 1)
            && self
                .input
                .packets
                .get(self.selected)
                .is_some_and(|p| p.start < now)
    }
    fn listen(&mut self, now: u64) {
        self.cancel(1);
        self.cancel(2);
        self.cancel(3);
        self.cancel(20);
        self.cancel(31);
        self.waiting = true;
        let mut best = None;
        for (i, p) in self.input.packets.iter().enumerate() {
            if p.frequency != self.frequency()
                || (p.mode != self.mode && !(matches!(self.mode, 5 | 6) && matches!(p.mode, 5 | 6)))
                || p.start < now
                || p.start.checked_add(p.duration).is_none()
                || (!matches!(p.mode, 5 | 6)
                    && p.duration
                        != (p.bytes.len() as u64 * 8).saturating_sub(self.padding()) * self.bit())
            {
                continue;
            }
            for index in 0..8 {
                if self.mode != 15 && self.reg[12] & (1 << index) == 0 {
                    continue;
                }
                let mut prefix = self.prefix(index);
                if matches!(p.mode, 5 | 6) {
                    prefix = coded::prefix(&prefix[10..], p.mode);
                    let s = coded::spread(p.mode);
                    if p.duration % 64 != 0
                        || p.duration < 64 * (376 + 27 * s as u64)
                        || p.duration.div_ceil(512) != p.bytes.len() as u64
                        || !(p.duration / 64 - 376 - 3 * s as u64).is_multiple_of(8 * s as u64)
                    {
                        continue;
                    }
                }
                if p.bytes.starts_with(&prefix)
                    && p.bytes.len() >= prefix.len() + (self.reg[13] & 3) as usize
                    // IEEE 802.15.4 frames of length zero are discarded without FRAMESTART.
                    && (self.mode != 15 || p.bytes.get(prefix.len()).is_none_or(|n| n & 127 != 0))
                {
                    let entry = (p.start, i, index, prefix.len(), p.duration);
                    best = Some(best.map_or(entry, |old| entry.min(old)));
                }
            }
        }
        if let Some((start, i, index, n, duration)) = best {
            self.selected = i;
            self.mode = self.input.packets[i].mode;
            self.matched = index as u32;
            self.transferred = 0;
            self.frame(start, duration, n);
            let lead = if matches!(self.mode, 5 | 6) {
                376 * 64
            } else {
                n as u64 * 8 * self.bit()
            };
            self.next_byte(start + lead - self.padding() * self.bit());
        }
    }
    fn next_byte(&mut self, now: u64) {
        if let Some(t) = now.checked_add(8 * self.bit())
            && self.pending.iter().any(|&(end, e)| e == 2 && t < end)
        {
            self.queue(t, 31)
        }
    }
    fn start(&mut self, now: u64, ram: &Dma<'_>, crypto: &Accelerator) -> Option<()> {
        self.config()?;
        self.ptr = self.reg[1];
        match self.state {
            2 => {
                self.state = 3;
                self.listen(now)
            }
            10 => {
                let i = Bus::sram_offset(self.ptr, 1)?;
                self.deferred_tx = None;
                // READY can start key generation through PPI after START.
                if matches!(self.mode, 3..=6) && crypto.feeds_tx(self.ptr) {
                    self.state = 11;
                    self.deferred_tx = Some(now);
                    let lead = if matches!(self.mode, 5 | 6) {
                        336 * 64
                    } else {
                        self.prefix(self.reg[11] as usize).len() as u64 * 8 * self.bit()
                    };
                    self.queue(now + lead, 1);
                    return Some(());
                }
                self.state = 11;
                self.begin_dma(now, ram, i)?;
            }
            _ => return None,
        }
        Some(())
    }
    fn count(&mut self, now: u64) {
        self.cancel(10);
        if self.reg[24] != 0 {
            let t = self.counter.unwrap_or(now) + self.reg[24] as u64 * self.bit();
            if t > now {
                self.queue(t, 10)
            }
        }
    }
    pub fn advance(&mut self, now: u64, ram: &mut Dma<'_>, crypto: &Accelerator) -> Option<()> {
        while let Some(i) = self.pending.iter().position(|e| e.0 == now) {
            let (_, event) = self.pending.remove(i);
            self.schedule();
            if event == 31 && self.state == 11 {
                let tx = self.tx.as_mut()?;
                tx.bytes.push(ram.byte(tx.next)?);
                tx.next += 1;
                if tx.next < tx.end {
                    self.queue(now + 8 * self.bit(), 31);
                    continue;
                }
                let tx = self.tx.take()?;
                if !tx.exported {
                    self.output
                        .packets
                        .push(self.transmit(tx.start, &tx.bytes)?);
                }
                continue;
            }
            if event == 31 {
                self.receive(ram, self.prefix(self.matched as usize).len(), Some(now))?;
                self.next_byte(now);
                continue;
            }
            if event != 17 && (event != 1 || self.mode != 15) {
                self.signal.raise(1 << event);
            }
            match event {
                0 => {
                    let tx = self.state == 9;
                    self.state = if tx { 10 } else { 2 };
                    self.signal.raise(if tx { 1 << 21 } else { 1 << 22 });
                    if !tx && self.shorts & 0x800 != 0 {
                        self.scan(now, 17)?
                    }
                    if !tx && self.shorts & 0x8000 != 0 {
                        self.scan(now, 15)?
                    }
                    if self.shorts & (1 | if tx { 1 << 18 } else { 1 << 19 }) != 0 {
                        self.start(now, ram, crypto)?
                    }
                }
                15 | 17 => self.scan_done(now, event),
                1 if self.mode == 15 => {
                    self.waiting = false;
                    self.signal.raise(1 << 14);
                    if self.shorts & 0x4000 != 0 {
                        self.counter = Some(now);
                        self.count(now)
                    }
                }
                1 => {
                    if self.state == 11
                        && let Some(start) = self.deferred_tx.take()
                    {
                        if crypto.encrypting() && crypto.feeds_tx(self.ptr) {
                            let p = self.transmit(start, &crypto.tx_packet(ram, self.ptr)?)?;
                            self.frame(start, p.duration, self.prefix(self.reg[11] as usize).len());
                            self.output.packets.push(p)
                        } else {
                            self.begin_dma(start, ram, Bus::sram_offset(self.ptr, 1)?)?;
                        }
                        self.cancel(1);
                    }
                    self.waiting = false;
                    if self.shorts & 16 != 0 {
                        self.queue(now + 16, 7)
                    }
                    if self.shorts & 64 != 0 {
                        self.counter = Some(now);
                        self.count(now)
                    }
                }
                2 if self.state == 3 => {
                    self.receive(ram, self.prefix(self.matched as usize).len(), None)?
                }
                10 if self.payload_due(self.ptr).is_some() => {
                    self.receive(ram, self.prefix(self.matched as usize).len(), Some(now))?
                }
                3 => {
                    let rx = self.state == 3;
                    if rx {
                        self.signal.raise(if self.ok { 4096 } else { 8192 })
                    }
                    if matches!(self.mode, 5 | 6 | 15) {
                        self.signal.raise(1 << 27)
                    }
                    let shorts = self.shorts
                        | if matches!(self.mode, 5 | 6 | 15) {
                            (self.shorts >> 19) & 6
                        } else {
                            0
                        };
                    if shorts & 2 != 0 {
                        self.disable(now, true)
                    } else {
                        self.state = if rx { 2 } else { 10 };
                        if self.shorts & 32 != 0
                            || matches!(self.mode, 5 | 6 | 15) && self.shorts & (1 << 21) != 0
                        {
                            self.start(now, ram, crypto)?
                        }
                    }
                }
                4 => {
                    if self.pending.iter().any(|e| e.1 == 0) {
                        self.state = if self.shorts & 4 != 0 { 9 } else { 1 }
                    } else {
                        self.disabled(now, None)
                    }
                }
                7 => {
                    self.rssi = self
                        .input
                        .packets
                        .iter()
                        .filter(|p| {
                            p.frequency == self.frequency()
                                && p.start <= now
                                && now < p.start.saturating_add(p.duration)
                        })
                        .map(|p| p.level.saturating_neg().max(0) as u32)
                        .min()
                        .unwrap_or(127)
                }
                _ => {}
            }
        }
        Some(())
    }
    pub fn access(
        &mut self,
        now: u64,
        ram: &Dma<'_>,
        crypto: &Accelerator,
        o: u32,
        w: Option<u32>,
    ) -> Option<u32> {
        match (o, w) {
            (0xffc, Some(0)) => {
                let input = std::mem::take(&mut self.input);
                let output = std::mem::take(&mut self.output);
                *self = Self {
                    power: 0,
                    mhr_format: self.mhr_format,
                    input,
                    output,
                    ..Default::default()
                }
            }
            (0xffc, _) => return register(&mut self.power, w, 1),
            (_, Some(_)) if self.power == 0 => return None,
            (0..=48, None | Some(0)) => {}
            (0 | 4, Some(1)) if self.state == 0 => self.enable(now, o == 0, None),
            (8, Some(1)) => self.start(now, ram, crypto)?,
            (12, Some(1)) if matches!(self.state, 3 | 11) => {
                self.state -= 1;
                self.counter = None;
                self.tx = None;
                self.pending.clear();
                self.waiting = false;
                self.schedule()
            }
            (16, Some(1)) => self.disable(now, false),
            (20, Some(1)) => self.queue(now + 16, 7),
            (24, Some(1)) => self.cancel(7),
            (28, Some(1)) => {
                self.counter = Some(now);
                self.count(now)
            }
            (32, Some(1)) => {
                self.counter = None;
                self.cancel(10)
            }
            (36, Some(1)) => self.scan(now, 15)?,
            (44, Some(1)) => self.scan(now, 17)?,
            (40 | 48, Some(1)) => {
                let e = if o == 40 { 15 } else { 17 };
                self.cancel(e);
                self.signal.raise(1 << if e == 15 { 16 } else { 19 })
            }
            (0x660, _) => return register(&mut self.sfd, w, 255),
            (0x664, _) => return register(&mut self.edcnt, w, 0x1fffff),
            (0x668, None) => return Some(self.ed),
            (0x66c, Some(v)) if v & 0xf8 != 0 || v & 7 > 4 => return None,
            (0x66c, _) if w.is_none_or(|v| v & 7 <= 4) => {
                return register(&mut self.cca, w, 0xffffff07);
            }
            (0x410, None) => return Some(self.dai),
            (0x600..=0x640, _) => {
                return register(
                    &mut self.devices[((o - 0x600) / 4) as usize],
                    w,
                    if o < 0x620 { !0 } else { 65535 },
                );
            }
            (0x560, Some(v)) if v <= 0xffffff => {
                self.reg[24] = v;
                if self.counter.is_some() {
                    self.count(now)
                }
            }
            (0x554, Some(v)) if v <= 127 && !matches!(self.state, 3 | 11) => self.reg[21] = v | 64,
            (0x200, Some(v)) if v & !0x3ff97f != 0 || v & 12 == 12 || v & 34 == 34 => return None,
            (0x200, _) => return register(&mut self.shorts, w, !0),
            (0x400, None) => return Some(self.ok as u32),
            (0x408, None) => return Some(self.matched),
            (0x40c, None) => return Some(self.rxcrc),
            (0x548, None) => return Some(self.rssi),
            (0x550, None) => return Some(self.state),
            (0x644, None) => return Some(self.mhr_pattern),
            (0x648, None) => return Some(self.mhr_mask.unwrap_or_default()),
            (0x644, Some(v)) if self.mhr_format.is_some() => self.mhr_pattern = v,
            (0x648, Some(v)) if self.mhr_format.is_some() => self.mhr_mask = Some(v),
            (0x650, _) => return register(&mut self.fast, w, 1),
            (0x504..=0x53c | 0x544 | 0x554 | 0x560, _) => {
                let mask = match o {
                    0x508 => 0x17f,
                    0x50c | 0x530 => 255,
                    0x544 => 1023,
                    0x510 if w.is_some_and(|v| !matches!(v, 0 | 1 | 3 | 4 | 5 | 6 | 15)) => {
                        return None;
                    }
                    0x514 => 0x67df010f,
                    0x518 => 0x307ffff,
                    0x52c => 7,
                    0x534 => 0x303,
                    0x538 => 0x1ffffff,
                    0x53c | 0x560 => 0xffffff,
                    0x554 => 127,
                    _ => !0,
                };
                if w.is_some_and(|v| v & !mask != 0)
                    || w.is_some()
                        && matches!(self.state, 3 | 11)
                        && !matches!(o, 0x504 | 0x510 | 0x544 | 0x560)
                {
                    return None;
                }
                return register(&mut self.reg[((o - 0x500) / 4) as usize], w, mask);
            }
            _ => return None,
        }
        Some(0)
    }
}
