use super::*;
use mimop::bus_component::BusSignal;
use mimop::components::audio::{AudioPort, AudioSample};

impl Bus {
    pub(crate) fn attached_audio(&self) -> Option<&AudioPort> {
        self.i2s.audio.as_deref()
    }
    pub(crate) fn audio_linked(&self, signal: BusSignal, pin: u16) -> bool {
        self.i2s.linked(signal, pin)
    }
    pub(crate) fn refresh_audio(&mut self) {
        self.i2s.refresh();
    }
    /// An instance input supplies samples when no SDIN pin is selected.
    pub fn audio_port(&mut self) -> &mut AudioPort {
        self.i2s.audio.get_or_insert_with(Default::default)
    }
}

const RATIOS: [u32; 9] = [32, 48, 64, 96, 128, 192, 256, 384, 512];
fn divider(freq: u32) -> Option<u32> {
    Some(match freq {
        0x20000000 => 8,
        0x18000000 => 10,
        0x16000000 => 11,
        0x11000000 => 15,
        0x10000000 => 16,
        0x0c000000 => 21,
        0x0b000000 => 23,
        0x08800000 => 30,
        0x08400000 => 31,
        0x08000000 => 32,
        0x06000000 => 42,
        0x04100000 => 63,
        0x020c0000 => 125,
        _ => return None,
    })
}
#[derive(Default, Serialize, Deserialize)]
struct Stream {
    active: [usize; 2],
    offset: usize,
    sck: bool,
    lr: bool,
    mck: bool,
    sd: bool,
    right: bool,
    bits: u32,
    rx: u32,
    tx: u32,
    mck_due: Option<u64>,
    sck_due: Option<u64>,
    synced: bool,
}
#[derive(Serialize, Deserialize)]
pub(super) struct I2s {
    pub signal: Signal,
    enable: u32,
    slave: u32,
    rxen: bool,
    txen: bool,
    mcken: bool,
    freq: u32,
    ratio: u32,
    width: u32,
    align: u32,
    format: u32,
    channels: u32,
    pins: [u32; 5],
    ptr: [u32; 2],
    count: u32,
    run: Option<Stream>,
    pub(super) audio: Option<Box<AudioPort>>,
}
impl Default for I2s {
    fn default() -> Self {
        Self {
            signal: Signal::default(),
            enable: 0,
            slave: 0,
            rxen: false,
            txen: true,
            mcken: true,
            freq: 0x20000000,
            ratio: 6,
            width: 1,
            align: 0,
            format: 0,
            channels: 0,
            pins: [!0; 5],
            ptr: [0; 2],
            count: 0,
            run: None,
            audio: None,
        }
    }
}
fn enable_bit(bit: &mut bool, write: Option<u32>) -> Option<u32> {
    let mut value = u32::from(*bit);
    register(&mut value, write, 1)?;
    *bit = value != 0;
    Some(value)
}

impl I2s {
    fn linked(&self, signal: BusSignal, pin: u16) -> bool {
        use BusSignal::*;
        let index = match signal {
            Mck if self.mcken => 0,
            Ck => 1,
            Ws => 2,
            Sdin if self.rxen => 3,
            Sdout if self.txen => 4,
            _ => return false,
        };
        self.enable != 0 && self.pins[index] == u32::from(pin)
    }
    fn refresh(&mut self) {
        if let Some(mut port) = self.audio.take() {
            port.refresh(|s, p| self.linked(s, p));
            self.audio = Some(port);
        }
    }
    pub(crate) fn requests_hf(&self) -> bool {
        self.run.is_some()
    }
    pub fn pins(&self) -> u64 {
        if self.enable == 0 {
            return 0;
        }
        pin_functions::pin_mask(self.pins)
    }
    fn width(&self) -> u32 {
        8 * (self.width + 1)
    }
    fn period(&self) -> u64 {
        u64::from(divider(self.freq).unwrap() * RATIOS[self.ratio as usize] / (2 * self.width()))
    }
    fn pin(&self, i: usize) -> u64 {
        if self.pins[i] < 48 {
            1 << self.pins[i]
        } else {
            0
        }
    }
    pub fn outputs(&self, mut dir: u64, mut out: u64) -> (u64, u64) {
        if self.enable == 0 {
            return (dir, out);
        }
        let s = self.run.as_ref();
        let mut output = |mask: u64, level: bool| {
            dir |= mask;
            out = (out & !mask) | if level { mask } else { 0 }
        };
        if self.mcken {
            output(self.pin(0), s.is_some_and(|r| r.mck))
        }
        if self.txen {
            output(self.pin(4), s.is_some_and(|r| r.sd))
        }
        if self.slave == 0 {
            output(self.pin(1), s.is_some_and(|r| r.sck));
            output(self.pin(2), s.is_some_and(|r| r.lr));
        } else {
            dir &= !(self.pin(1) | self.pin(2))
        }
        if self.rxen {
            dir &= !self.pin(3)
        }
        (dir, out)
    }
    fn latch(&mut self, s: &mut Stream) -> Option<()> {
        for (i, en) in [self.rxen, self.txen].into_iter().enumerate() {
            if en {
                s.active[i] = Bus::sram_offset(self.ptr[i], 4 * self.count)?;
                self.signal.raise([2, 32][i])
            }
        }
        s.offset = 0;
        Some(())
    }
    fn load(&self, s: &mut Stream, ram: &Dma<'_>) -> Option<()> {
        if self.txen {
            let i = s.active[1] + s.offset;
            let mut data = [0; 4];
            let n = 1 << self.width;
            data[..n].copy_from_slice(ram.get(i..i + n)?);
            s.tx = u32::from_le_bytes(data) << (32 - self.width());
        }
        Some(())
    }
    fn finish_slot(&mut self, now: u64, s: &mut Stream, ram: &mut Dma<'_>) -> Option<()> {
        let n = 1 << self.width;
        let width = self.width();
        let channel = u8::from(s.right);
        let tick = Tick(now);
        let disconnected = self.pin(3) == 0;
        if let Some(port) = self.audio.as_mut() {
            if self.txen {
                port.capture(AudioSample {
                    tick,
                    channel,
                    value: (s.tx as i32) >> (32 - width),
                });
            }
            if self.rxen
                && (disconnected || !port.route().is_empty())
                && let Some(value) = port.try_input(tick, channel)
            {
                s.rx = value as u32;
            }
        }
        if self.rxen && (self.channels == 0 || self.channels == 1 + u32::from(s.right)) {
            let width = if self.align == 0 {
                self.width()
            } else {
                self.width().min(s.bits)
            };
            let value = ((s.rx << (32 - width)) as i32) >> (32 - width);
            let i = s.active[0] + s.offset;
            ram.get_mut(i..i + n)?
                .copy_from_slice(&value.to_le_bytes()[..n]);
        }
        if s.right || self.channels == 0 {
            s.offset += n;
            if s.offset == 4 * self.count as usize {
                self.latch(s)?
            }
            self.load(s, ram)?;
        }
        s.right = !s.right;
        s.bits = 0;
        s.rx = 0;
        Some(())
    }
    fn sample(&self, s: &mut Stream, pads: u64) {
        let bit = u32::from(pads & self.pin(3) != 0);
        if self.align != 0 {
            s.rx = s.rx << 1 | bit
        } else if s.bits < self.width() {
            s.rx |= bit << (self.width() - 1 - s.bits)
        }
        s.bits = s.bits.saturating_add(1);
    }
    fn send(&self, s: &mut Stream) {
        s.sd = s.bits < self.width() && (s.tx << s.bits) >> 31 != 0;
        if self.slave == 0 {
            s.lr = if self.format == 0 {
                s.right ^ (s.bits + 1 == self.width())
            } else {
                !s.right
            };
        }
    }
    fn schedule(&mut self, s: Stream) {
        self.signal.due = s.sck_due.into_iter().chain(s.mck_due).min();
        self.run = Some(s)
    }
    pub fn advance(&mut self, now: u64, pads: u64, ram: &mut Dma<'_>) -> Option<()> {
        let mut s = self.run.take()?;
        if s.mck_due == Some(now) {
            s.mck = !s.mck;
            s.mck_due = Some(now + u64::from(divider(self.freq)?))
        }
        if s.sck_due == Some(now) {
            s.sck = !s.sck;
            if s.sck {
                self.sample(&mut s, pads);
                if s.bits == self.width() {
                    self.finish_slot(now, &mut s, ram)?
                }
            } else {
                self.send(&mut s)
            }
            s.sck_due = Some(now + self.period());
        }
        self.schedule(s);
        Some(())
    }
    pub(super) fn slave_running(&self) -> bool {
        self.slave != 0 && self.run.is_some()
    }
    pub fn slave_edge(&mut self, now: u64, pads: u64, ram: &mut Dma<'_>) -> Option<bool> {
        let clk = pads & self.pin(1) != 0;
        let mut s = self.run.take()?;
        if clk == s.sck {
            self.run = Some(s);
            return Some(false);
        }
        s.sck = clk;
        let lr = pads & self.pin(2) != 0;
        if self.format != 0 && lr {
            s.synced = true;
        }
        if !clk {
            if self.format != 0 && s.synced && lr != s.lr && s.bits != 0 {
                self.finish_slot(now, &mut s, ram)?
            }
            if s.synced {
                self.send(&mut s)
            }
        } else {
            if s.synced {
                self.sample(&mut s, pads)
            }
            if self.format == 0 && lr != s.lr {
                if s.synced {
                    self.finish_slot(now, &mut s, ram)?
                } else if !lr {
                    s.synced = true
                }
            }
            s.lr = lr;
        }
        self.run = Some(s);
        Some(true)
    }
    pub fn access(&mut self, now: u64, ram: &Dma<'_>, o: u32, w: Option<u32>) -> Option<u32> {
        if self.run.is_some() && w.is_some() && !matches!(o, 4 | 0x538 | 0x540) {
            return None;
        }
        let result = match o {
            0 | 4 if w.unwrap_or(0) <= 1 => {
                if w == Some(1) {
                    if self.enable == 0 {
                        return None;
                    }
                    if o == 4 {
                        self.run = None;
                        self.signal.due = None;
                        self.signal.raise(4)
                    } else {
                        if self.count == 0 || !(self.rxen || self.txen) {
                            return None;
                        }
                        let mut s = Stream::default();
                        if self.slave == 0 {
                            if !self.mcken
                                || !RATIOS[self.ratio as usize].is_multiple_of(2 * self.width())
                            {
                                return None;
                            }
                            s.sck_due = Some(now + self.period());
                        }
                        if self.mcken && self.pin(0) != 0 {
                            s.mck_due = Some(now + u64::from(divider(self.freq)?))
                        }
                        self.latch(&mut s)?;
                        self.load(&mut s, ram)?;
                        if self.slave == 0 {
                            self.send(&mut s)
                        }
                        self.schedule(s)
                    }
                }
                Some(0)
            }
            0x500 => register(&mut self.enable, w, 1),
            0x504 => register(&mut self.slave, w, 1),
            0x508 => enable_bit(&mut self.rxen, w),
            0x50c => enable_bit(&mut self.txen, w),
            0x510 => enable_bit(&mut self.mcken, w),
            0x514 => {
                if let Some(v) = w {
                    divider(v)?;
                }
                register(&mut self.freq, w, !0)
            }
            0x518 => register(&mut self.ratio, w, 8),
            0x51c => register(&mut self.width, w, 2),
            0x520 => register(&mut self.align, w, 1),
            0x524 => register(&mut self.format, w, 1),
            0x528 => register(&mut self.channels, w, 2),
            0x538 | 0x540 => register(&mut self.ptr[usize::from(o == 0x540)], w, !0),
            0x550 => register(&mut self.count, w, 0x3fff),
            0x560..=0x570 => {
                if w.is_some_and(|p| (48..0x80000000).contains(&p)) {
                    return None;
                }
                register(&mut self.pins[((o - 0x560) / 4) as usize], w, !0)
            }
            _ => None,
        };
        if w.is_some() && matches!(o,0x500..=0x510|0x560..=0x570) {
            self.refresh();
        }
        result
    }
    pub fn valid(&self) -> bool {
        self.signal.valid(38)
            && self.audio.as_deref().is_none_or(AudioPort::valid)
            && self.width <= 2
            && self.ratio <= 8
            && divider(self.freq).is_some()
            && self.count <= 0x3fff
            && self.run.as_ref().map_or(self.signal.due.is_none(), |s| {
                let size = self.count as usize * 4;
                s.offset < size
                    && s.offset.is_multiple_of(1 << self.width)
                    && s.active
                        .iter()
                        .all(|i| i.checked_add(size).is_some_and(|end| end <= 0x40000))
                    && self.signal.due == s.sck_due.into_iter().chain(s.mck_due).min()
            })
    }
}
