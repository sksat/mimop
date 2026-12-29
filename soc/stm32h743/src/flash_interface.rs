//! RM0433 §4. Mutations take effect at acceptance. Every CPU read, including
//! instruction fetch without a modeled I-cache, waits for the bank to drain.
//! DMA cannot observe the intermediate state. Reset retains accepted changes.
//! RM0433 Rev 9 §4.9.4 p.202. CR1 resets locked with PSIZE=11.
use mimop_st_ip::merge;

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
use bank::Bank;
use mimop_core::time::Tick;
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
pub struct FlashInterface {
    acr: u32,
    banks: [Bank; 2],
    opt: Key,
    pending: Option<(Tick, [u32; 2])>,
    opts: [u32; 2],
    protection: [[u32; 2]; 2],
    #[serde(skip)]
    stall: u64,
    #[serde(skip)]
    pub(crate) imprecise: bool,
}
impl Default for FlashInterface {
    fn default() -> Self {
        Self {
            acr: 0x37,
            banks: Default::default(),
            opt: Key::Locked,
            pending: None,
            opts: [0x6aad0, 0x1ff00800],
            protection: [[0xfff; 2]; 2],
            stall: 0,
            imprecise: false,
        }
    }
}
impl FlashInterface {
    pub fn read(&self, offset: u32) -> Option<u32> {
        let i = (offset / BANK_STRIDE) as usize;
        let b = self.banks.get(i)?;
        Some(match offset % BANK_STRIDE {
            ACR => self.acr,
            KEYR | OPTKEYR | CCR | OPTCCR => 0,
            CR => b.cr,
            SR => b.status() | if self.pending.is_some() { QW } else { 0 },
            OPTCR => {
                if self.opt != Key::Unlocked {
                    OPTLOCK
                } else {
                    0
                }
            }
            OPTSR_CUR => 0x6aad0 | if self.pending.is_some() { OPT_BUSY } else { 0 },
            OPTSR_PRG => self.opts[0],
            PRAR_CUR | SCAR_CUR => 0xfff,
            PRAR_PRG => self.protection[i][0],
            SCAR_PRG => self.protection[i][1],
            WPSN_CUR => b.wpsn,
            WPSN_PRG => b.prg,
            BOOT_CUR => 0x1ff00800,
            BOOT_PRG => self.opts[1],
            CRCCR..=CRCDATAR => 0,
            ECC_FAR => b.fa as u32,
            _ => return None,
        })
    }
    pub(crate) fn check(&self, vos: usize, hclk: u32) -> Result<(), &'static str> {
        if hclk > limit_hz(vos, (self.acr & LATENCY) as usize) {
            Err("FLASH_ACR latency below HCLK requirement")
        } else {
            Ok(())
        }
    }
    pub(crate) fn attention(&self) -> bool {
        self.pending.is_some() || self.banks.iter().any(Bank::attention)
    }
    pub(crate) fn irq(&self) -> bool {
        self.banks.iter().any(|b| b.flags & b.cr & IRQ_FLAGS != 0)
    }
    pub(crate) fn next(&self) -> Option<Tick> {
        self.banks
            .iter()
            .filter_map(Bank::next)
            .chain(self.pending.map(|p| p.0))
            .min()
    }
    pub(crate) fn end(&self) -> Option<Tick> {
        self.banks
            .iter()
            .filter_map(Bank::end)
            .chain(self.pending.map(|p| p.0))
            .max()
    }
    pub(crate) fn partial(&self) -> bool {
        self.banks.iter().any(Bank::partial)
    }
    pub(crate) fn advance(&mut self, t: Tick) {
        for b in &mut self.banks {
            b.advance(t);
        }
        if let Some((end, w)) = self.pending
            && end <= t
        {
            for (b, v) in self.banks.iter_mut().zip(w) {
                b.wpsn = v;
            }
            self.pending = None;
        }
    }
    pub(crate) fn valid(&self, t: Tick) -> bool {
        self.banks.iter().all(|b| b.valid(t))
            && self
                .pending
                .is_none_or(|(end, w)| end > t && w.iter().all(|v| *v <= 255))
    }
    pub(crate) fn reset(&mut self) {
        if let Some((_, wpsn)) = self.pending {
            for (b, v) in self.banks.iter_mut().zip(wpsn) {
                b.wpsn = v;
            }
        }
        for b in &mut self.banks {
            b.reset();
        }
        *self = Self {
            banks: std::mem::take(&mut self.banks),
            ..Self::default()
        };
    }
    pub(crate) fn repair(&mut self, pos: usize, len: usize) {
        for (i, b) in self.banks.iter_mut().enumerate() {
            let start = pos.saturating_sub(i * SIZE);
            let end = (pos + len).saturating_sub(i * SIZE).min(SIZE);
            if end > start {
                b.repair(start, end - start);
            }
        }
    }
    pub(crate) fn readable(&self, mut pos: usize, mut n: usize) -> bool {
        while n > 0 {
            let b = &self.banks[pos / SIZE];
            let offset = pos % SIZE;
            let len = n.min(SIZE - offset);
            if self.pending.is_some() || b.busy() || !b.clean(offset, len) {
                return false;
            }
            n -= len;
            pos += len;
        }
        true
    }
    pub(crate) fn access(&mut self, pos: usize) -> bool {
        let b = &mut self.banks[pos / SIZE];
        if let Some(t) = b.end().max(self.pending.map(|p| p.0)) {
            self.stall = self.stall.max(t.0);
        }
        b.read(pos % SIZE)
    }
    pub(crate) fn retire(&mut self, t: Tick) -> Tick {
        match std::mem::take(&mut self.stall) {
            0 => t,
            end => Tick(t.0.max(end.saturating_add(1))),
        }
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
                if self.next().is_some() && (a ^ self.acr) & WRHIGHFREQ != 0 {
                    ctx.warning = Some("FLASH_ACR WRHIGHFREQ changed while busy");
                }
                self.acr = a;
            }
            KEYR => b.cr &= !LOCK,
            CR => b.control(ctx, v, lanes)?,
            CCR => b.clear(v & lanes),
            CRCCR..=CRCDATAR => return Err(Error::Unsupported("FLASH CRC registers")),
            _ if self.opt != Key::Unlocked => {}
            OPTCR => {
                if v & OPTLOCK != 0 {
                    self.opt = Key::Locked;
                }
                if v & SWAP_BANK != 0 {
                    return Err(Error::Unsupported("FLASH_OPTCR SWAP_BANK"));
                }
                if v & OPTSTART != 0 {
                    if self.opts[0] != 0x6aad0 {
                        return Err(Error::Unsupported("FLASH_OPTSR_PRG"));
                    }
                    if self.opts[1] != 0x1ff00800 {
                        return Err(Error::Unsupported("FLASH_BOOT_PRG"));
                    }
                    for [prar, scar] in self.protection {
                        if prar != 0xfff {
                            return Err(Error::Unsupported("FLASH_PRAR_PRG"));
                        }
                        if scar != 0xfff {
                            return Err(Error::Unsupported("FLASH_SCAR_PRG"));
                        }
                    }
                    // RM0433 §4.4 supplies no duration. Assume 100 ms for option programming.
                    self.pending = Some((
                        deadline(ctx.now, ctx.hz, 100000),
                        self.banks.each_ref().map(|b| b.prg),
                    ));
                }
            }
            OPTSR_PRG => self.opts[0] = merge(self.opts[0], v, lanes, !OPT_BUSY),
            PRAR_PRG | SCAR_PRG => {
                let p = &mut self.protection[i][usize::from(off == SCAR_PRG)];
                *p = merge(*p, v, lanes, !0);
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
impl FlashInterface {
    pub(crate) fn write(
        &mut self,
        flash: &mut [u8],
        now: Tick,
        hz: u32,
        write: Write,
    ) -> Result<Option<&'static str>, Error> {
        let mass = matches!(write, Write::Register(off, v, _)
            if off % BANK_STRIDE == OPTCR && v & MER != 0)
            && self.opt == Key::Unlocked
            && self.banks.iter().all(|b| b.key == Key::Unlocked);
        let mut warning = None;
        for (i, bytes) in flash.chunks_exact_mut(SIZE).enumerate() {
            let mut ctx = Context {
                bytes,
                now,
                hz,
                stall: Tick(self.stall),
                warning: None,
            };
            match write {
                Write::Register(off, v, lanes) if (off / BANK_STRIDE) as usize == i => {
                    self.register(&mut ctx, i, off % BANK_STRIDE, v, lanes)?
                }
                Write::Memory(pos, data) if pos / SIZE == i => {
                    self.banks[i].store(&mut ctx, pos % SIZE, data)
                }
                _ => {}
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
            let flash = FlashInterface {
                acr: latency as u32,
                ..Default::default()
            };
            assert_eq!(flash.check(vos, hz), Ok(()), "VOS{vos} WS{latency}");
            assert!(flash.check(vos, hz + 1).is_err(), "VOS{vos} WS{latency}");
        }
    }
}
