//! RM0433 §4. Mutations take effect at acceptance. Every CPU read, including
//! instruction fetch without a modeled I-cache, waits for the bank to drain.
//! DMA cannot observe the intermediate state. Reset retains accepted changes.
//! RM0433 Rev 9 §4.9.4 p.202. CR1 resets locked with PSIZE=11.
use mimop_stm32_common::ip::merge;

/// RM0433 Rev 9 §4.3.8 Table 17 p.160. LATENCY=2 spans two ranges because WRHIGHFREQ is readback-only.
pub fn limit_hz(vos: usize, latency: usize) -> u32 {
    const LIMITS: [&[u32]; 4] = [
        &[70, 140, 210, 225, 240],
        &[70, 140, 210],
        &[55, 110, 165, 225],
        &[45, 90, 135, 180, 225],
    ];
    let row = LIMITS[vos];
    row[latency.min(row.len() - 1)] * 1_000_000
}

mod bank;
mod crc;
use bank::Bank;
use mimop::time::Tick;
use serde::{Deserialize, Serialize};

// RM0433 §4.9. Offsets within each bank.
const BANK_STRIDE: u32 = 0x100;
const ACR: u32 = 0x00;
const KEYR: u32 = 0x04;
const OPTKEYR: u32 = 0x08;
const CR: u32 = 0x0c;
const SR: u32 = 0x10;
const CCR: u32 = 0x14;
const OPTCR: u32 = 0x18;
const IWDG_FZ: u32 = 3 << 17;
const OPTSR_CUR: u32 = 0x1c;
const OPTSR_PRG: u32 = 0x20;
const OPTCCR: u32 = 0x24;
const PRAR_CUR: u32 = 0x28;
const PRAR_PRG: u32 = 0x2c;
const SCAR_CUR: u32 = 0x30;
const SCAR_PRG: u32 = 0x34;
const WPSN_CUR: u32 = 0x38;
const WPSN_PRG: u32 = 0x3c;
const BOOT_CUR: u32 = 0x40;
const BOOT_PRG: u32 = 0x44;
const CRCCR: u32 = 0x50;
const CRCDATAR: u32 = 0x5c;
const ECC_FAR: u32 = 0x60;

const LOCK: u32 = 1;
const PG: u32 = 1 << 1;
const SER: u32 = 1 << 2;
const BER: u32 = 1 << 3;
const PSIZE: u32 = 3 << 4;
const FW: u32 = 1 << 6;
const START: u32 = 1 << 7;
const SNB: u32 = 7 << 8;
const CRC_EN: u32 = 1 << 15;
const IRQ_FLAGS: u32 = 0x1fff_0000;
const INTERRUPTS: u32 = 0x1fef_0000;
const CR_WRITABLE: u32 = LOCK | PG | SER | BER | PSIZE | FW | START | SNB | CRC_EN | INTERRUPTS;

const OPTLOCK: u32 = 1;
const OPTSTART: u32 = 1 << 1;
const MER: u32 = 1 << 4;
const SWAP_BANK: u32 = 1 << 31;

const BSY: u32 = 1;
const WBNE: u32 = 1 << 1;
const QW: u32 = 1 << 2;
const OPT_BUSY: u32 = 1;
const OPT_CHANGE_ERROR: u32 = 1 << 30;
const LATENCY: u32 = 0xf;
const WRHIGHFREQ: u32 = 3 << 4;

const SIZE: usize = 1 << 20;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Locked,
    First,
    Unlocked,
    Blocked,
}
impl Key {
    fn write(&mut self, key: bool, v: u32, lanes: u32, keys: [u32; 2]) -> Result<(), Error> {
        if !key && *self != Self::First {
            return Ok(());
        }
        *self = match (*self, key && lanes == u32::MAX) {
            (Self::Locked, true) if v == keys[0] => Self::First,
            (Self::First, true) if v == keys[1] => Self::Unlocked,
            _ => Self::Blocked,
        };
        if *self == Self::Blocked {
            Err(Error::Key)
        } else {
            Ok(())
        }
    }
}

pub(crate) enum Error {
    Key,
    Unsupported(&'static str),
}
struct Context<'a> {
    bytes: &'a mut [u8],
    now: Tick,
    hz: u32,
    stall: Tick,
    warning: Option<&'static str>,
}
fn deadline(now: Tick, hz: u32, us: u64) -> Tick {
    Tick(
        now.0
            .saturating_add((u64::from(hz) * us).div_ceil(1000000).max(1)),
    )
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Controller {
    crc: crc::FlashCrc,
    current: [u32; 2],
    swap: usize,
    acr: u32,
    banks: [Bank; 2],
    opt: Key,
    opt_irq: bool,
    pending: Option<(Tick, [u32; 2])>,
    watchdog_options: u32,
    opts: [u32; 2],
    protection: [[u32; 2]; 2],
    #[serde(skip)]
    stall: u64,
}
impl Default for Controller {
    fn default() -> Self {
        Self {
            crc: Default::default(),
            current: [0x6aad0, 0x1ff00800],
            swap: 0,
            acr: 0x37,
            banks: Default::default(),
            opt: Key::Locked,
            opt_irq: false,
            pending: None,
            watchdog_options: IWDG_FZ,
            opts: [0x6aad0, 0x1ff00800],
            protection: [[0xfff; 2]; 2],
            stall: 0,
        }
    }
}
fn area(a: u32, pos: usize, n: usize) -> bool {
    let start = (a & 4095) as usize;
    let end = ((a >> 16) & 4095) as usize;
    start == end || start < end && pos < (end + 1) * 256 && pos + n > start * 256
}
impl Controller {
    fn read(&self, offset: u32) -> Option<u32> {
        let i = ((offset / BANK_STRIDE) as usize) ^ self.swap;
        let b = self.banks.get(i)?;
        Some(match offset % BANK_STRIDE {
            ACR => self.acr,
            KEYR | OPTKEYR | CCR | OPTCCR => 0,
            CR => b.cr,
            SR => {
                b.status()
                    | (u32::from(self.crc.busy(i)) << 3)
                    | if self.pending.is_some() { QW } else { 0 }
            }
            OPTCR => {
                ((self.opt_irq as u32) << 30)
                    | ((self.swap as u32) << 31)
                    | u32::from(self.opt != Key::Unlocked)
            }
            OPTSR_CUR => self.current[0] | if self.pending.is_some() { OPT_BUSY } else { 0 },
            OPTSR_PRG => self.opts[0],
            PRAR_CUR | SCAR_CUR => b.areas[usize::from(offset % BANK_STRIDE == SCAR_CUR)],
            PRAR_PRG => self.protection[i][0],
            SCAR_PRG => self.protection[i][1],
            WPSN_CUR => b.wpsn,
            WPSN_PRG => b.prg,
            BOOT_CUR => self.current[1],
            BOOT_PRG => self.opts[1],
            off @ CRCCR..=CRCDATAR => self.crc.read(i, off),
            ECC_FAR => b.fa as u32,
            _ => return None,
        })
    }
    fn check(&self, vos: usize, hclk: u32) -> Result<(), &'static str> {
        if hclk > limit_hz(vos, (self.acr & LATENCY) as usize) {
            Err("FLASH_ACR latency below HCLK requirement")
        } else {
            Ok(())
        }
    }
    fn summary(&self) -> Summary {
        Summary {
            attention: self.pending.is_some() || self.banks.iter().any(Bank::attention),
            irq: self.opt_irq && self.current[0] & OPT_CHANGE_ERROR != 0
                || self.banks.iter().any(|b| b.flags & b.cr & IRQ_FLAGS != 0),
            next: self
                .banks
                .iter()
                .filter_map(Bank::next)
                .chain(self.pending.map(|p| p.0))
                .chain(self.crc.pending.map(|p| p.0))
                .min(),
        }
    }
    fn end(&self) -> Option<Tick> {
        self.banks
            .iter()
            .filter_map(Bank::end)
            .chain(self.pending.map(|p| p.0))
            .chain(self.crc.pending.map(|p| p.0))
            .max()
    }
    fn partial(&self) -> bool {
        self.banks.iter().any(Bank::partial)
    }
    fn advance(&mut self, t: Tick) {
        if let Some((end, i, crc)) = self.crc.pending
            && end <= t
        {
            self.crc.data = crc;
            self.banks[i].flags |= 1 << 27;
            self.crc.pending = None;
        }
        for b in &mut self.banks {
            b.advance(t);
        }
        if let Some((end, w)) = self.pending
            && end <= t
        {
            for (b, v) in self.banks.iter_mut().zip(w) {
                b.wpsn = v;
            }
            self.current = self.opts;
            for (bank, areas) in self.banks.iter_mut().zip(self.protection) {
                bank.areas = areas;
            }
            if self.current[0] & 0xff00 == 0xcc00 {
                self.opt = Key::Locked;
            }
            self.watchdog_options = self.opts[0] & IWDG_FZ;
            self.pending = None;
        }
    }
    fn valid(&self, t: Tick) -> bool {
        self.crc.pending.is_none_or(|(end, i, _)| end > t && i < 2)
            && self.swap < 2
            && self.banks.iter().all(|b| b.valid(t))
            && self
                .pending
                .is_none_or(|(end, w)| end > t && w.iter().all(|v| *v <= 255))
    }
    fn reset(&mut self) {
        self.current[0] &= !OPT_CHANGE_ERROR;
        for b in &mut self.banks {
            b.reset();
        }
        *self = Self {
            watchdog_options: self.watchdog_options,
            opts: self.current,
            current: self.current,
            swap: (self.current[0] >> 31) as usize,
            protection: self.banks.each_ref().map(|b| b.areas),
            banks: std::mem::take(&mut self.banks),
            ..Self::default()
        };
    }
    fn repair(&mut self, pos: usize, len: usize) {
        for (i, b) in self.banks.iter_mut().enumerate() {
            let i = i ^ self.swap;
            let start = pos.saturating_sub(i * SIZE);
            let end = (pos + len).saturating_sub(i * SIZE).min(SIZE);
            if end > start {
                b.repair(start, end - start);
            }
        }
    }
    fn readable(&self, mut pos: usize, mut n: usize, fetch: bool) -> bool {
        while n > 0 {
            let b = &self.banks[(pos / SIZE) ^ self.swap];
            let offset = pos % SIZE;
            let len = n.min(SIZE - offset);
            if self.pending.is_some()
                || b.busy()
                || b.areas
                    .iter()
                    .skip(usize::from(fetch))
                    .any(|&a| area(a, offset, len))
                || !b.clean(offset, len)
            {
                return false;
            }
            n -= len;
            pos += len;
        }
        true
    }
    fn register(
        &mut self,
        ctx: &mut Context,
        i: usize,
        off: u32,
        v: u32,
        lanes: u32,
    ) -> Result<(), Error> {
        let b = &mut self.banks[i];
        if let Err(e) = b.key.write(off == KEYR, v, lanes, [0x45670123, 0xcdef89ab]) {
            b.lock();
            return Err(e);
        }
        self.opt
            .write(off == OPTKEYR, v, lanes, [0x08192a3b, 0x4c5d6e7f])?;
        match off {
            ACR => {
                let a = merge(self.acr, v, lanes, LATENCY | WRHIGHFREQ);
                if self.summary().next.is_some() && (a ^ self.acr) & WRHIGHFREQ != 0 {
                    ctx.warning = Some("FLASH_ACR WRHIGHFREQ changed while busy");
                }
                self.acr = a;
            }
            KEYR => b.cr &= !LOCK,
            CR => {
                let old = b.cr;
                // RM0433 §4.3.10. BER can commit protection removal without OPTSTART.
                let cr = merge(old, v, lanes, CR_WRITABLE);
                if cr & (BER | START) == BER | START
                    && b.key == Key::Unlocked
                    && self.opt == Key::Unlocked
                    && self.current[0] & 0xff00 != 0xcc00
                    && b.prg == 255
                    && b.areas.iter().zip(self.protection[i]).all(|(&old, new)| {
                        !area(new, 0, SIZE) && (!area(old, 0, SIZE) || new >> 31 != 0)
                    })
                {
                    b.areas = self.protection[i];
                    b.wpsn = b.prg;
                }
                b.control(ctx, v, lanes)?;
                if old & CRC_EN != 0 && b.cr & CRC_EN == 0 {
                    self.crc.disable(i);
                }
            }
            CCR => b.clear(v & lanes),
            OPTCCR => self.current[0] &= !(v & lanes & OPT_CHANGE_ERROR),
            CRCCR..=CRCDATAR => self.crc.write(ctx, i, b, off, v, lanes)?,
            _ if self.opt != Key::Unlocked => {}
            OPTCR => {
                if v & OPTLOCK != 0 {
                    self.opt = Key::Locked;
                }
                if v & OPTSTART != 0 && self.crc.pending.is_some() {
                    return Err(Error::Unsupported("FLASH option change during CRC"));
                }
                if v & OPTSTART != 0 {
                    if self.current == self.opts
                        && self.banks.each_ref().map(|b| b.areas) == self.protection
                        && self.banks.iter().all(|b| b.prg == b.wpsn)
                    {
                        return Ok(());
                    }
                    if self.opts[0] & (1 << 21) != 0 {
                        ctx.warning = Some("FLASH SECURITY secure boot library unavailable");
                    } else if (self.current[0] ^ self.opts[0]) & 0x2018_000c != 0 {
                        ctx.warning =
                            Some("FLASH IO_HSLV, ST_RAM_SIZE and BOR effects unavailable");
                    }
                    // RM0433 §4.4 supplies no duration. Assume 100 ms for option programming.
                    self.pending = Some((
                        deadline(ctx.now, ctx.hz, 100000),
                        self.banks.each_ref().map(|b| b.prg),
                    ));
                }
            }
            OPTSR_PRG if self.current[0] & 0xff00 == 0xcc00 => {
                self.opts[0] = merge(self.opts[0], v, lanes, SWAP_BANK)
            }
            _ if self.current[0] & 0xff00 == 0xcc00 => {}
            OPTSR_PRG => self.opts[0] = merge(self.opts[0], v, lanes, 0x203effdc | SWAP_BANK),
            PRAR_PRG | SCAR_PRG => {
                let p = &mut self.protection[i][usize::from(off == SCAR_PRG)];
                *p = merge(*p, v, lanes, 0x8fff0fff);
            }
            WPSN_PRG => b.prg = merge(b.prg, v, lanes, 255),
            BOOT_PRG => self.opts[1] = merge(self.opts[1], v, lanes, !0),
            _ => {}
        }
        Ok(())
    }
}

pub(crate) enum Write<'a> {
    Register(u32, u32, u32),
    Memory(usize, &'a [u8]),
}
impl Controller {
    fn write(
        &mut self,
        flash: &mut [u8],
        now: Tick,
        hz: u32,
        write: Write,
    ) -> Result<Option<&'static str>, Error> {
        if self.pending.is_some() && matches!(write, Write::Register(..)) {
            return Ok(Some("FLASH register write ignored while OPT_BUSY"));
        }
        let mass = matches!(write, Write::Register(off, v, _)
            if off % BANK_STRIDE == OPTCR && v & MER != 0)
            && self.opt == Key::Unlocked
            && self.banks.iter().all(|b| b.key == Key::Unlocked);
        let regression = matches!(write,Write::Register(off,v,_) if off%BANK_STRIDE==OPTCR && v&OPTSTART!=0)
            && self.opt == Key::Unlocked
            && self.current[0] & 0xff00 != 0xaa00
            && self.opts[0] & 0xff00 == 0xaa00;
        if let Write::Register(off, v, lanes) = write
            && off % BANK_STRIDE == OPTCR
            && self.opt == Key::Unlocked
        {
            if lanes & OPT_CHANGE_ERROR != 0 {
                self.opt_irq = v & OPT_CHANGE_ERROR != 0;
            }
            if v & lanes & OPTSTART != 0 {
                for (b, next) in self.banks.iter().zip(self.protection) {
                    for (index, (old, new)) in b.areas.into_iter().zip(next).enumerate() {
                        let (a, z) = (old & 4095, (old >> 16) & 4095);
                        let (x, y) = (new & 4095, (new >> 16) & 4095);
                        let shrink = a <= z && x != y && (a == z || x > a || y < z);
                        let secure_change = index == 1 && (a, z) != (x, y);
                        let disable_security =
                            self.current[0] & !self.opts[0] & (1 << 21) != 0 && a <= z;
                        if secure_change && x <= y
                            || (secure_change
                                || disable_security
                                || shrink
                                || old >> 31 > new >> 31)
                                && !(regression && (old | new) >> 31 != 0)
                        {
                            self.current[0] |= OPT_CHANGE_ERROR;
                            return Ok(None);
                        }
                    }
                }
            }
        }
        let mut warning = None;
        for (i, bytes) in flash.as_chunks_mut::<SIZE>().0.iter_mut().enumerate() {
            let i = i ^ self.swap;
            let mut ctx = Context {
                bytes,
                now,
                hz,
                stall: Tick(self.stall),
                warning: None,
            };
            match write {
                Write::Register(off, v, lanes)
                    if ((off / BANK_STRIDE) as usize) ^ self.swap == i =>
                {
                    self.register(&mut ctx, i, off % BANK_STRIDE, v, lanes)?
                }
                Write::Memory(pos, data) if (pos / SIZE) ^ self.swap == i => {
                    self.banks[i].store(&mut ctx, pos % SIZE, data)
                }
                _ => {}
            }
            if regression {
                let bank = &mut self.banks[i];
                for (sector, data) in ctx.bytes.chunks_mut(SIZE / 8).enumerate() {
                    let pos = sector * (SIZE / 8);
                    if !(0..2).any(|k| {
                        (bank.areas[k] | self.protection[i][k]) >> 31 == 0
                            && area(bank.areas[k], pos, data.len())
                    }) {
                        data.fill(255);
                        bank.repair(pos, data.len());
                    }
                }
            }
            if mass {
                self.banks[i].erase(&mut ctx, true);
            }
            self.stall = ctx.stall.0;
            warning = warning.or(ctx.warning);
        }
        Ok(warning)
    }
}
#[derive(Debug, Clone, Default)]
struct Summary {
    attention: bool,
    irq: bool,
    next: Option<Tick>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(transparent)]
pub struct FlashInterface {
    state: Controller,
    #[serde(skip)]
    summary: Summary,
    #[serde(skip)]
    line_dirty: bool,
    #[serde(skip)]
    pub(crate) imprecise: bool,
}

impl FlashInterface {
    // Errors can still lock a bank or change flags.
    fn mutate<T>(&mut self, change: impl FnOnce(&mut Controller) -> T) -> T {
        let result = change(&mut self.state);
        let summary = self.state.summary();
        self.line_dirty |= self.summary.irq != summary.irq;
        self.summary = summary;
        result
    }
    pub(crate) fn rebuild_caches(&mut self) {
        self.summary = self.state.summary();
        self.line_dirty = true;
    }
    pub(crate) fn take_line_change(&mut self) -> bool {
        std::mem::take(&mut self.line_dirty)
    }
    pub(crate) fn attention(&self) -> bool {
        self.summary.attention
    }
    pub(crate) fn next(&self) -> Option<Tick> {
        self.summary.next
    }
    pub(crate) fn double_ecc(&self) -> bool {
        self.state.banks.iter().any(|b| b.flags & (1 << 26) != 0)
    }
    pub(crate) fn irq(&self) -> bool {
        self.summary.irq
    }
    pub(crate) fn end(&self) -> Option<Tick> {
        self.state.end()
    }
    pub(crate) fn partial(&self) -> bool {
        self.state.partial()
    }
    pub(crate) fn valid(&self, t: Tick) -> bool {
        self.state.valid(t)
    }
    pub(crate) fn check(&self, vos: usize, hclk: u32) -> Result<(), &'static str> {
        self.state.check(vos, hclk)
    }
    pub(crate) fn provision_secure_area(&mut self, bank: usize, scar: u32) -> bool {
        if bank >= 2
            || scar & !0x8fff0fff != 0
            || !area(scar, 0, SIZE)
            || self.end().is_some()
            || self.state.current[0] & 0xff00 == 0xcc00
            || area(self.state.banks[bank].areas[1], 0, SIZE)
        {
            return false;
        }
        self.mutate(|s| {
            s.current[0] |= 1 << 21;
            s.opts[0] |= 1 << 21;
            s.protection[bank][1] = scar;
            s.banks[bank].areas[1] = scar;
        });
        true
    }
    pub(crate) fn code_only(&self, i: usize) -> bool {
        self.state.banks[(i / SIZE) ^ self.state.swap]
            .areas
            .iter()
            .any(|&a| area(a, i % SIZE, 1))
    }
    pub(crate) fn swapped(&self) -> bool {
        self.state.swap != 0
    }
    pub(crate) fn options(&self) -> u32 {
        self.state.current[0]
    }
    pub(crate) fn boot(&self) -> u32 {
        self.state.current[1] << 16
    }
    pub(crate) fn watchdog_options(&self) -> u32 {
        self.state.watchdog_options
    }
    pub fn read(&self, offset: u32) -> Option<u32> {
        self.state.read(offset)
    }
    pub(crate) fn bank_busy(&self, pos: usize) -> bool {
        self.attention()
            && (self.state.pending.is_some()
                || self.state.banks[(pos / SIZE) ^ self.state.swap].busy())
    }
    pub(crate) fn readable(&self, pos: usize, n: usize) -> bool {
        !self.attention() || self.state.readable(pos, n, false)
    }
    pub(crate) fn executable(&self, pos: usize, n: usize) -> bool {
        !self.attention() || self.state.readable(pos, n, true)
    }
    pub(crate) fn access(&mut self, pos: usize) -> bool {
        if !self.attention() {
            return true;
        }
        let bank = (pos / SIZE) ^ self.state.swap;
        let b = &self.state.banks[bank];
        if let Some(k) = b.areas.iter().position(|&a| area(a, pos % SIZE, 1)) {
            self.mutate(|s| s.banks[bank].flags |= 1 << (23 + k));
            return false;
        }
        if let Some(t) = b.end().max(self.state.pending.map(|p| p.0)) {
            self.state.stall = self.state.stall.max(t.0);
        }
        b.clean(pos % SIZE, 1) || self.mutate(|s| s.banks[bank].read(pos % SIZE))
    }
    pub(crate) fn advance(&mut self, t: Tick) {
        self.mutate(|s| s.advance(t));
    }
    pub(crate) fn reset(&mut self) {
        self.imprecise = false;
        self.mutate(Controller::reset);
    }
    pub(crate) fn repair(&mut self, pos: usize, len: usize) {
        self.mutate(|s| s.repair(pos, len));
    }
    // Only a guest instruction can owe retirement time. Untimed accesses
    // keep the scheduled operations but leave any enclosing stall intact.
    pub(crate) fn replace_stall(&mut self, stall: u64) -> u64 {
        std::mem::replace(&mut self.state.stall, stall)
    }
    pub(crate) fn retire(&mut self, t: Tick) -> Tick {
        if self.state.stall == 0 {
            return t;
        }
        let end = std::mem::take(&mut self.state.stall);
        Tick(t.0.max(end.saturating_add(1)))
    }
    pub(crate) fn write(
        &mut self,
        flash: &mut [u8],
        now: Tick,
        hz: u32,
        write: Write,
    ) -> Result<Option<&'static str>, Error> {
        self.mutate(|s| s.write(flash, now, hz, write))
    }
}

#[test]
fn inclusive_latency_limits() {
    // Some flash limits exceed the independent VOS clock ceiling.
    for (vos, row) in [
        &[70, 140, 210, 225, 240][..],
        &[70, 140, 210],
        &[55, 110, 165, 225],
        &[45, 90, 135, 180, 225],
    ]
    .iter()
    .enumerate()
    {
        for latency in 0..16 {
            let hz = row[latency.min(row.len() - 1)] * 1_000_000;
            let flash = Controller {
                acr: latency as u32,
                ..Default::default()
            };
            assert_eq!(flash.check(vos, hz), Ok(()), "VOS{vos} WS{latency}");
            assert!(flash.check(vos, hz + 1).is_err(), "VOS{vos} WS{latency}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn summaries_follow_controller(
            ops in prop::collection::vec((0..12u8, any::<bool>(), any::<u32>()), 1..100)
        ) {
            let mut f = FlashInterface::default();
            let mut bytes = vec![255; 2 * SIZE];
            let mut now = Tick(0);
            for (op, second, v) in ops {
                let base = u32::from(second) * BANK_STRIDE;
                let pos = usize::from(second) * SIZE;
                let mut write = |w| { let _ = f.write(&mut bytes, now, 1_000_000, w); };
                match op {
                    0 => f.reset(),
                    1 => {
                        now.0 += u64::from(v % 2_000_000);
                        f.advance(now);
                    }
                    2 => f.repair(pos, 32),
                    3 => { f.access(pos); }
                    4 => {
                        for key in [0x08192a3b, 0x4c5d6e7f] {
                            write(Write::Register(OPTKEYR, key, !0));
                        }
                        write(Write::Register(base + WPSN_PRG, v, !0));
                        write(Write::Register(OPTCR, OPTSTART, !0));
                    }
                    5..=7 => {
                        for key in [0x45670123, 0xcdef89ab] {
                            write(Write::Register(base + KEYR, key, !0));
                        }
                        let mode = if op == 5 { SER | START } else { PG };
                        write(Write::Register(base + CR, mode | INTERRUPTS, !0));
                    }
                    8 => write(Write::Register(base + CR, v, !0)),
                    9 => write(Write::Register(base + CCR, v, !0)),
                    _ => {
                        for offset in (0..32).step_by(4) {
                            let _ = f.write(&mut bytes, now, 1_000_000,
                                Write::Memory(pos + offset, &v.to_le_bytes()));
                        }
                    }
                }
                let expected = f.state.summary();
                prop_assert_eq!(f.attention(), expected.attention);
                prop_assert_eq!(f.next(), expected.next);
                prop_assert_eq!(f.irq(), expected.irq);
            }
        }
    }
}
