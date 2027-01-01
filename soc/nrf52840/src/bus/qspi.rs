use super::{Bus, Signal, V7mBus, register};
use crate::bus::Dma;
use mimop::{
    components::spi_nor::{LineLevels, SpiNor},
    state::RestoreState,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Flash {
    chip: SpiNor,
    storage: Vec<u8>,
    program_ticks: u64,
    erase_ticks: [u64; 3],
    pending: Option<(u64, u32, u32, bool)>,
}
impl Flash {
    fn shift(&mut self, b: u8) -> u8 {
        self.chip
            .shift(b.into(), 8, 1, LineLevels::default(), &mut self.storage) as u8
    }
    fn select(&mut self, on: bool) {
        self.chip.set_selected(on, &mut self.storage);
    }
    fn begin(&mut self, cmd: u8) {
        if self.storage.is_empty() && matches!(cmd, 2 | 0x12 | 0x32 | 0x38 | 0xa2) {
            self.storage.resize(self.chip.capacity, 255)
        }
        self.select(true);
        self.shift(cmd);
    }
    fn command(&mut self, cmd: u8) {
        self.begin(cmd);
        self.select(false)
    }
    fn address(&mut self, a: u32, wide: bool) {
        for b in &a.to_be_bytes()[usize::from(!wide)..] {
            self.shift(*b);
        }
    }
    fn erase(&mut self, addr: u32, kind: u32, wide: bool) {
        self.command(6);
        self.begin(
            if wide {
                [0x21, 0xdc, 0xc7]
            } else {
                [0x20, 0xd8, 0xc7]
            }[kind as usize],
        );
        if kind != 2 {
            self.address(addr, wide)
        }
        self.select(false)
    }
    fn read(&self, i: usize) -> u8 {
        self.storage.get(i).copied().unwrap_or(255)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Qspi {
    pub signal: Signal,
    flash: Option<Flash>,
    enabled: u32,
    active: bool,
    job: u32,
    read: [u32; 3],
    write: [u32; 3],
    erase: [u32; 2],
    pins: [u32; 7],
    offset: u32,
    config: u32,
    clock: u32,
    dpm: u32,
    addr: u32,
    instr: u32,
    data: [u32; 2],
    long: bool,
    timing: u32,
    wire: Wire,
    pub edge: Option<u64>,
    pub xip_due: Option<u64>,
    fetched: Option<u32>,
}
impl Default for Qspi {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            flash: None,
            enabled: 0,
            active: false,
            job: 0,
            read: [0; 3],
            write: [0; 3],
            erase: [0; 2],
            pins: [!0; 7],
            offset: 0,
            config: 0,
            clock: 0x40480,
            dpm: !0,
            addr: 0xb7,
            instr: 0x2000,
            data: [0; 2],
            long: false,
            timing: 0x200,
            wire: Default::default(),
            edge: None,
            xip_due: None,
            fetched: None,
        }
    }
}
impl Bus {
    pub(crate) fn attach_qspi(&mut self, id: [u8; 3]) {
        let mut chip = SpiNor::default();
        chip.jedec_id = id;
        chip.capacity = 1 << id[2];
        self.qspi.flash = Some(Flash {
            chip,
            storage: vec![],
            program_ticks: 0,
            erase_ticks: [0; 3],
            pending: None,
        });
    }
    /// External flash busy times in CPU ticks per program page and per sector, block and chip erase.
    pub fn set_nor_timings(&mut self, program: u64, erase: [u64; 3]) {
        let f = self.qspi.flash.as_mut().expect("no QSPI flash attached");
        f.program_ticks = program;
        f.erase_ticks = erase;
    }
    pub(super) fn finish_erase(&mut self) {
        let f = self.qspi.flash.as_mut().unwrap();
        let (_, addr, kind, wide) = f.pending.take().unwrap();
        f.erase(addr, kind, wide);
        self.irq_dirty |= 1 << 15;
        self.schedule();
    }
    pub(crate) fn nor_id(&self) -> Option<[u8; 3]> {
        self.qspi.flash.as_ref().map(|f| f.chip.jedec_id)
    }
    pub(crate) fn keep_nor(&mut self, old: &mut Self) {
        self.qspi.flash = old.qspi.flash.take();
        if let Some(f) = &mut self.qspi.flash {
            f.select(false);
            self.schedule();
        }
    }
}
impl Qspi {
    pub(super) fn pins(&self) -> u64 {
        if self.enabled == 0 {
            return 0;
        }
        super::pin_functions::pin_mask(self.pins)
    }
    pub(crate) fn erase_due(&self) -> Option<u64> {
        Some(self.flash.as_ref()?.pending?.0)
    }
    pub fn valid(&self) -> bool {
        self.signal.valid(1)
            && self.erase[1] <= 2
            && self.config & 7 <= 4
            && (self.config >> 3) & 7 <= 3
            && self.flash.as_ref().is_none_or(|f| {
                f.pending
                    .is_none_or(|(_, a, k, _)| k <= 2 && (a as usize) < f.chip.capacity)
                    && f.chip.validate_restored().is_ok()
                    && matches!(f.chip.jedec_id[2], 21 | 23 | 25)
                    && f.chip.capacity == 1 << f.chip.jedec_id[2]
                    && (f.storage.is_empty() || f.storage.len() == f.chip.capacity)
            })
    }
    pub fn peek(&self, a: u32, width: usize) -> Option<u32> {
        let f = self.flash.as_ref()?;
        let i = self.offset.checked_add(a)? as usize;
        if !self.active
            || f.chip.powered_down()
            || i + width > f.chip.capacity
            || width > 4
            || self.config & 7 >= 3 && !f.chip.quad_enabled()
        {
            return None;
        }
        Some((0..width).fold(0, |v, j| v | (u32::from(f.read(i + j)) << (8 * j))))
    }
    fn start(&mut self, now: u64, job: u32) -> Option<()> {
        let f = self.flash.as_ref()?;
        if self.enabled != 1
            || job != 0 && !self.active
            || self.long && job != 0x634
            || f.chip.powered_down() && matches!(job, 4 | 8 | 12)
        {
            return None;
        }
        let wide = self.config & 64 != 0;
        let overhead = if wide { 48 } else { 40 };
        let mut extra = 0;
        if let Some((due, ..)) = f.pending {
            if job != 0x634 || self.instr & 0x4000 != 0 {
                extra = due.saturating_sub(now)
            } else if self.instr as u8 != 5 {
                return None;
            }
        }
        let clocks = match job {
            0 if wide => match self.addr >> 24 {
                0 => 16,
                1 if self.addr as u8 == 0xb7 => 24,
                _ => return None,
            },
            0 => 16,
            4 | 8 => {
                let [a, b, n] = if job == 4 { self.read } else { self.write };
                if (a | b | n) & 3 != 0 || n == 0 || a.checked_add(n)? as usize > f.chip.capacity {
                    return None;
                }
                Bus::sram_offset(b, n)?;
                let lanes = if job == 4 {
                    [1, 2, 2, 4, 4][(self.config & 7) as usize]
                } else {
                    [1, 2, 4, 4][(self.config >> 3 & 7) as usize]
                };
                if lanes == 4 && !f.chip.quad_enabled() {
                    return None;
                }
                let frames = if job == 4 {
                    1
                } else {
                    ((a & 255) + n).div_ceil(256)
                };
                if job == 8 {
                    if wide && lanes != 1 {
                        return None;
                    }
                    extra = extra.checked_add(f.program_ticks.checked_mul(frames.into())?)?;
                }
                self.clocks(job, 0) * frames + 8 * n / lanes + 8 * frames * u32::from(job == 8)
            }
            12 if self.erase[0] & 3 == 0 && (self.erase[0] as usize) < f.chip.capacity => {
                if self.erase[1] == 2 { 16 } else { overhead }
            }
            16 => 1,
            0x600 => {
                extra = 1024
                    * u64::from(if self.clock & (1 << 24) != 0 {
                        self.dpm & 65535
                    } else {
                        self.dpm >> 16
                    });
                8
            }
            0x634 => {
                let n = self.instr >> 8 & 15;
                if !(1..=9).contains(&n) || self.long && self.instr & 0x10000 == 0 {
                    return None;
                }
                8 * (n - u32::from(self.long) + u32::from(self.instr & 0x8000 != 0))
            }
            _ => return None,
        };
        let (addr, count) = match job {
            4 => (self.read[0], self.read[2]),
            8 => (self.write[0], self.write[2]),
            12 => (self.erase[0], 0),
            _ => (0, 0),
        };
        if job != 16 {
            self.launch(now + self.delay(), job, addr, count, clocks);
            if self.edge == Some(now) {
                self.advance_edge(now);
            }
        }
        if job == 4 {
            extra += u64::from(self.timing >> 8 & 7);
        }
        self.job = job;
        self.signal.due = Some(now.checked_add(extra)?.checked_add(u64::from(
            (self.clock & 255) * 4 + clocks.max(1) * 2 * ((self.clock >> 28) + 1),
        ))?);
        Some(())
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        if self.signal.due.is_some() && w.is_some() {
            return None;
        }
        match (o, w) {
            (0..=16, None | Some(0)) => {}
            (0..=16, Some(1)) => self.start(now, o)?,
            (0x500, Some(0)) => {
                self.enabled = 0;
                self.active = false
            }
            (0x500, _) => return register(&mut self.enabled, w, 1),
            (0x504..=0x50c, _) => {
                return register(&mut self.read[((o - 0x504) / 4) as usize], w, !0);
            }
            (0x510..=0x518, _) => {
                return register(&mut self.write[((o - 0x510) / 4) as usize], w, !0);
            }
            (0x51c, _) => return register(&mut self.erase[0], w, !0),
            (0x520, _) => return register(&mut self.erase[1], w, 2),
            (0x524 | 0x528 | 0x530..=0x53c, _) => {
                return register(&mut self.pins[((o - 0x524) / 4) as usize], w, !0);
            }
            (0x540, Some(v)) if v & 3 != 0 => return None,
            (0x540, _) => return register(&mut self.offset, w, !0),
            (0x544, Some(v)) if v & !0xff != 0 || v & 7 > 4 || v >> 3 & 7 > 3 => return None,
            (0x544, _) => return register(&mut self.config, w, !0),
            (0x600, Some(v)) => {
                let changed = (v ^ self.clock) & (1 << 24) != 0;
                if changed && self.config & 128 == 0 {
                    return None;
                }
                self.clock = v;
                if changed {
                    self.start(now, o)?
                }
            }
            (0x600, None) => return Some(self.clock),
            (0x604, None) => {
                let f = self.flash.as_ref()?;
                return Some(
                    (u32::from(f.chip.status(1)) << 24)
                        | (u32::from(self.active && self.signal.due.is_none()) << 3)
                        | (u32::from(f.chip.powered_down()) << 2),
                );
            }
            (0x614, _) => return register(&mut self.dpm, w, !0),
            (0x624, _) => return register(&mut self.addr, w, !0),
            (0x634, Some(v)) if v < 1 << 18 => {
                self.instr = v;
                self.start(now, o)?
            }
            (0x634, None) => return Some(self.instr),
            (0x638 | 0x63c, _) => {
                return register(&mut self.data[((o - 0x638) / 4) as usize], w, !0);
            }
            (0x640, _) => return register(&mut self.timing, w, !0),
            _ => return None,
        }
        Some(0)
    }
    pub fn finish(&mut self, ram: &mut Dma<'_>) -> Option<()> {
        let now = self.signal.due.take()?;
        // The board NOR only needs three address bytes after the controller has checked the full address.
        let wide = self.config & 64 != 0 && self.flash.as_ref()?.chip.capacity > 1 << 24;
        let f = self.flash.as_mut()?;
        let unsupported = f.chip.unsupported_count;
        match self.job {
            0 => self.active = true,
            16 => self.active = false,
            4 | 8 => {
                let [mut a, b, n] = if self.job == 4 { self.read } else { self.write };
                let i = Bus::sram_offset(b, n)?;
                let data = ram.get_mut(i..i + n as usize)?;
                if self.job == 4 {
                    for (j, x) in data.iter_mut().enumerate() {
                        *x = f.read(a as usize + j)
                    }
                } else {
                    let mut remaining = &data[..];
                    while !remaining.is_empty() {
                        let (page, tail) =
                            remaining.split_at(remaining.len().min(256 - (a as usize & 255)));
                        f.command(6);
                        f.begin(if wide {
                            0x12
                        } else {
                            [2, 0xa2, 0x32, 0x38][(self.config >> 3 & 7) as usize]
                        });
                        f.address(a, wide);
                        for &v in page {
                            f.shift(v);
                        }
                        f.select(false);
                        a += page.len() as u32;
                        remaining = tail;
                    }
                }
            }
            12 => {
                let [a, k] = self.erase;
                let ticks = f.erase_ticks[k as usize];
                if ticks == 0 {
                    f.erase(a, k, wide)
                } else {
                    f.pending = Some((now.checked_add(ticks)?, a, k, wide))
                }
            }
            0x600 => f.command(if self.clock & (1 << 24) != 0 {
                0xb9
            } else {
                0xab
            }),
            0x634 => {
                if !self.long {
                    if self.instr & 0x8000 != 0 {
                        f.command(6)
                    }
                    f.begin(self.instr as u8)
                }
                let n = (self.instr >> 8 & 15).checked_sub(1)? as usize;
                let mut bytes = [self.data[0].to_le_bytes(), self.data[1].to_le_bytes()];
                for v in bytes.as_flattened_mut().get_mut(..n)? {
                    *v = f.shift(*v);
                    if self.instr as u8 == 5 && f.pending.is_some() {
                        *v |= 1
                    }
                }
                self.data = bytes.map(u32::from_le_bytes);
                self.long = self.instr & 0x30000 == 0x10000;
                if !self.long {
                    f.select(false)
                }
            }
            _ => return None,
        }
        if f.chip.unsupported_count != unsupported {
            return None;
        }
        self.signal.raise(1);
        Some(())
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Wire {
    start: u64,
    end: u64,
    job: u32,
    addr: u32,
    count: u32,
}
impl Qspi {
    fn half(&self) -> u64 {
        u64::from(1 + (self.clock >> 28))
    }
    fn delay(&self) -> u64 {
        u64::from(self.clock & 255) * 4
    }
    fn lanes(&self, job: u32) -> (u32, u32) {
        match job {
            4 => [(1, 1), (1, 2), (2, 2), (1, 4), (4, 4)][(self.config & 7) as usize],
            8 => [(1, 1), (1, 2), (1, 4), (4, 4)][(self.config >> 3 & 3) as usize],
            _ => (1, 1),
        }
    }
    fn clocks(&self, job: u32, n: u32) -> u32 {
        let (addr, data) = self.lanes(job);
        8 + (if self.config & 64 == 0 { 24 } else { 32 }) / addr
            + 8 * u32::from(job == 4)
            + 8 * n / data
    }
    fn launch(&mut self, start: u64, job: u32, addr: u32, count: u32, clocks: u32) {
        let end = start + u64::from(clocks) * 2 * self.half();
        self.wire = Wire {
            start,
            end,
            job,
            addr,
            count,
        };
        self.edge = (self.pins() != 0).then_some(start);
    }
    pub(super) fn advance_edge(&mut self, now: u64) {
        self.edge = (now < self.wire.end).then(|| now + self.half());
    }
    fn pins_at(&self, now: u64, bus: &Bus) -> (u64, u64, u64, u64) {
        let mut dir = 0;
        let mut level = 0;
        let mut input = 0;
        let mut value = 0;
        let pin = |i: usize| {
            if self.pins[i] < 48 {
                1u64 << self.pins[i]
            } else {
                0
            }
        };
        let w = &self.wire;
        let active = (w.start..w.end).contains(&now);
        let half = now.saturating_sub(w.start) / self.half();
        let mode = self.clock >> 25 & 1;
        dir |= pin(0) | pin(1);
        if (half & 1) * u64::from(active) != u64::from(mode) {
            level |= pin(0);
        }
        if !active {
            if !self.long {
                level |= pin(1);
            }
            return (dir, level, 0, 0);
        }
        let mut cycle = (half / 2) as u32;
        let mut cmd = match w.job {
            0 => 5,
            4 => [11, 59, 187, 107, 235][(self.config & 7) as usize],
            8 => [2, 162, 50, 56][(self.config >> 3 & 3) as usize],
            12 => [32, 216, 199][self.erase[1] as usize],
            0x600 => {
                if self.clock & (1 << 24) != 0 {
                    0xb9
                } else {
                    0xab
                }
            }
            _ => self.instr as u8,
        };
        if matches!(w.job, 8 | 12) || w.job == 0x634 && self.instr & 0x8000 != 0 {
            if cycle < 8 {
                cmd = 6
            } else {
                cycle -= 8;
            }
        }
        let (al, dl) = self.lanes(w.job);
        let addr_bits = if self.config & 64 != 0 { 32 } else { 24 };
        let addr_clocks = if matches!(w.job, 4 | 8 | 12) {
            addr_bits / al
        } else {
            0
        };
        let (bits, lanes, rx) = if cycle < 8 && !(w.job == 0x634 && self.long) {
            (cmd >> (7 - cycle), 1, false)
        } else {
            cycle = cycle.saturating_sub(8 * u32::from(!(w.job == 0x634 && self.long)));
            if cycle < addr_clocks {
                ((w.addr >> (addr_bits - (cycle + 1) * al)) as u8, al, false)
            } else {
                cycle -= addr_clocks;
                if w.job == 4 && cycle < 8 {
                    return (dir, level, 0, 0);
                }
                if w.job == 4 {
                    cycle -= 8;
                }
                let n = (cycle * dl / 8) as usize;
                let shift = 8 - dl - cycle * dl % 8;
                let byte = match w.job {
                    4 if n < w.count as usize => {
                        self.flash.as_ref().unwrap().read(w.addr as usize + n)
                    }
                    8 if n < w.count as usize => bus
                        .ram
                        .get(self.write[1].wrapping_sub(super::RAM) as usize + n)
                        .filter(|_| {
                            bus.power
                                .accessible(self.write[1].wrapping_sub(super::RAM) as usize + n, 1)
                        })
                        .copied()
                        .unwrap_or(0),
                    0x634 if n < 8 => self.data[n / 4].to_le_bytes()[n % 4],
                    _ => 0,
                };
                (byte >> shift, dl, w.job == 4)
            }
        };
        for j in 0..lanes {
            let p = pin(3 + j as usize + usize::from(rx && lanes == 1));
            if rx {
                input |= p;
                if bits & (1 << j) != 0 {
                    value |= p
                }
            } else {
                dir |= p;
                if bits & (1 << j) != 0 {
                    level |= p
                }
            }
        }
        (dir, level, input, value)
    }
}
impl Bus {
    pub(super) fn qspi_levels(&self) -> (u64, u64, u64, u64) {
        if self.qspi.enabled == 0 {
            return (0, 0, 0, 0);
        }
        self.qspi.pins_at(self.now, self)
    }
    pub(crate) fn xip_wait(&mut self, pc: u32, now: u64) -> Option<u64> {
        let q = &mut self.qspi;
        if let Some(end) = q.xip_due {
            if end > now {
                return Some(end);
            }
            q.xip_due = None;
            if q.fetched == Some(pc) {
                q.fetched = None;
                return None;
            }
        }
        if !(0x12000000..0x1a000000).contains(&pc) {
            return None;
        }
        if let Some(end) = q.signal.due.or(q.erase_due()) {
            return Some(end);
        }
        q.peek(pc - 0x12000000, 2)?;
        q.fetched = Some(pc);
        self.xip_read(pc, 4, now)
    }
    pub(super) fn xip_read(&mut self, a: u32, n: u32, now: u64) -> Option<u64> {
        let q = &mut self.qspi;
        let start = now + q.delay();
        q.launch(start, 4, q.offset + (a - 0x12000000), n, q.clocks(4, n));
        let due = q.wire.end + u64::from(q.timing >> 8 & 7);
        q.xip_due = Some(due);
        if q.edge == Some(now) {
            q.advance_edge(now)
        }
        self.schedule();
        Some(due)
    }
}
