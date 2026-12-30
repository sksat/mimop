use crate::{
    elf::{SRAM, flash_offset},
    timer::Timer,
};
use mimop_qingke_v4::{Bus, Pfic, SysTick};
const DMA1EN: u32 = 1;
const AHB_RESET: u32 = 0x21004;
const GPIO_GATES: u32 = 0b11100;
const PB12: u32 = 1 << 12;
const TIM2_UP: u8 = 38;
const TIM2_CC: u8 = 51;
const TIM2EN: u32 = 1;
const USART4EN: u32 = 1 << 19;
const AFIOEN: u32 = 1;
const IOPCEN: u32 = 16;
const RCC: u32 = 0x40021000;
const GPIOA: u32 = 0x40010800;
const TIM2: u32 = 0x40000000;
#[derive(Clone, Debug, PartialEq, Eq)]
struct Port {
    cfg: [u32; 3],
    out: u32,
}
impl Default for Port {
    fn default() -> Self {
        Self {
            cfg: [0x44444444; 3],
            out: 0,
        }
    }
}
impl Port {
    fn mode(&self, i: usize) -> u32 {
        (self.cfg[i / 8] >> (4 * (i % 8))) & 15
    }
    fn pads(&self) -> u32 {
        let mut pins = 0;
        for i in 0..24 {
            let mode = self.mode(i);
            if mode & 3 != 0 && mode & 8 == 0 || mode == 8 {
                pins |= self.out & (1 << i)
            }
        }
        pins
    }
    fn access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        match a {
            0 | 4 | 28 => {
                let i = if a == 28 { 2 } else { a as usize / 4 };
                if w.is_some() {
                    self.cfg[i] = v
                }
                Ok(self.cfg[i])
            }
            8 if w.is_none() => Ok(self.pads()),
            12 => {
                if w.is_some() {
                    self.out = v & 0xffffff
                }
                Ok(self.out)
            }
            16 | 32 if w.is_some() => {
                let shift = if a == 32 { 16 } else { 0 };
                self.out = ((self.out & !((v >> 16) << shift)) | ((v & 65535) << shift)) & 0xffffff;
                Ok(0)
            }
            20 if w.is_some() => {
                self.out &= !v;
                Ok(0)
            }
            _ => Err(format!("unsupported GPIO +{a:#x}")),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fabric {
    pub fallback: crate::mmio::Fallback,
    pub flash: Vec<u8>,
    pub ram: Vec<u8>,
    sdi: [u32; 2],
    pub now: u64,
    pub cycles: u64,
    last: u64,
    pub due: u64,
    pub dirty: bool,
    pub edges: Vec<(u64, bool)>,
    gpio: [Port; 3],
    pcfr: u32,
    afio_ctl: u32,
    apb1: u32,
    apb2: u32,
    ahb: u32,
    rst1: u32,
    rst2: u32,
    cfgr: u32,
    actlr: u32,
    tim: Timer,
    stk: SysTick,
}
impl Default for Fabric {
    fn default() -> Self {
        Self {
            fallback: Default::default(),
            flash: vec![255; 62 * 1024],
            ram: vec![0; 20 * 1024],
            sdi: [0; 2],
            now: 0,
            cycles: 0,
            last: 0,
            due: u64::MAX,
            dirty: false,
            edges: vec![],
            gpio: Default::default(),
            pcfr: 0,
            afio_ctl: 0x45,
            apb1: 0,
            apb2: 0,
            ahb: AHB_RESET,
            rst1: 0,
            rst2: 0,
            cfgr: 0x50,
            actlr: 0,
            tim: Timer::default(),
            stk: SysTick::default(),
        }
    }
}
impl Fabric {
    pub fn reset(&mut self) {
        let mut fresh = Self::default();
        std::mem::swap(&mut fresh.flash, &mut self.flash);
        std::mem::swap(&mut fresh.ram, &mut self.ram);
        fresh.now = self.now;
        fresh.edges = std::mem::take(&mut self.edges);
        if fresh.edges.last().is_some_and(|e| e.1) {
            fresh.edges.push((self.now, false))
        }
        fresh.fallback = std::mem::take(&mut self.fallback);
        fresh.fallback.store.clear_values();
        *self = fresh;
    }

    pub fn div(&self) -> u64 {
        let h = self.cfgr >> 4;
        if h < 8 { h as u64 + 1 } else { 2 << (h - 8) }
    }
    fn running(&self) -> bool {
        self.apb1 & !self.rst1 & TIM2EN != 0
    }
    pub fn sync(&mut self) {
        let delta = self.cycles - self.last;
        self.last = self.cycles;
        self.stk.advance(delta);
        if self.running() {
            self.tim.advance(delta)
        }
    }
    pub fn schedule(&mut self, p: &mut Pfic) {
        let running = self.running();
        let (update, cc) = self.tim.irqs();
        p.line(TIM2_UP, running && update);
        p.line(TIM2_CC, running && cc);
        p.line(12, self.stk.irq());
        p.line(14, self.stk.software());
        let next = if running { self.tim.next() } else { u64::MAX };
        self.due = self.cycles.saturating_add(next.min(self.stk.next()));
        self.dirty = false;
    }
    pub fn uart4_route(&self) -> (bool, bool) {
        let enabled = self.apb1 & !self.rst1 & USART4EN != 0
            && self.apb2 & !self.rst2 & (IOPCEN | AFIOEN) == IOPCEN | AFIOEN
            && (self.pcfr >> 12) & 5 == 5;
        let c = &self.gpio[2];
        (
            enabled && c.mode(17) & 8 != 0 && c.mode(17) & 3 != 0,
            enabled && matches!(c.mode(16), 4 | 8),
        )
    }
    fn rcc(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        let reg = match a {
            0 if w.is_none() || v == 0x83 => return Ok(0x83),
            4 if v & !0xf0 == 0 => &mut self.cfgr,
            12 if v & !(GPIO_GATES | AFIOEN) == 0 => {
                if v & 1 != 0 {
                    self.pcfr = 0;
                    self.afio_ctl = 0x45
                }
                for (i, port) in self.gpio.iter_mut().enumerate() {
                    if v & (4 << i) != 0 {
                        *port = Port::default()
                    }
                }
                &mut self.rst2
            }
            16 if v & !(TIM2EN | USART4EN) == 0 => {
                if v & TIM2EN != 0 {
                    self.tim = Timer::default()
                }
                &mut self.rst1
            }
            20 if v & !(AHB_RESET | DMA1EN) == 0 => &mut self.ahb,
            24 if v & !(GPIO_GATES | AFIOEN) == 0 => &mut self.apb2,
            28 if v & !(TIM2EN | USART4EN) == 0 => &mut self.apb1,
            _ => return Err(format!("unsupported RCC +{a:#x} bits {v:#x}")),
        };
        if w.is_some() {
            *reg = v
        }
        Ok(*reg)
    }
    fn mmio(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        if w.is_none() {
            let identity = match a {
                0x1ffff7e0 if n == 2 => Some(62),
                0x1ffff7e8..=0x1ffff7f3 => {
                    let i = (a - 0x1ffff7e8) as usize;
                    let mut data = [0; 4];
                    data[..n].copy_from_slice(b"mimop-x03501".get(i..i + n).ok_or("UID boundary")?);
                    Some(u32::from_le_bytes(data))
                }
                0x1ffff800..=0x1ffff803 => Some(0x00ff5aa5 >> ((a & 3) * 8)),
                _ => None,
            };
            if let Some(val) = identity {
                return Ok(val);
            }
        }
        let reg = match a {
            0xe0000380 | 0xe0000384 => &mut self.sdi[((a >> 2) & 1) as usize],
            0xe000f000..=0xe000f014 if n == 4 => return self.stk.access(a & 255, w),
            0x40021000..=0x400210ff if n == 4 => return self.rcc(a - RCC, w),
            0x40022000 if v <= 2 => &mut self.actlr,
            0x40000000..=0x400000ff
                if self.running() && (n == 2 || n == 4 && (0x34..=0x40).contains(&(a - TIM2))) =>
            {
                return self.tim.access(a - TIM2, w);
            }
            0x40010800..=0x400113ff => {
                let i = ((a - GPIOA) / 1024) as usize;
                if n != 4 {
                    return Err(format!("unsupported GPIO width {n}"));
                }
                if self.apb2 & !self.rst2 & (4 << i) == 0 {
                    return Err(format!("GPIO clock/reset {a:#x}"));
                }
                return self.gpio[i].access(a & 1023, w);
            }
            0x40010004 if self.apb2 & !self.rst2 & AFIOEN != 0 && v & !0x7000 == 0 => {
                &mut self.pcfr
            }
            0x40010018 if self.apb2 & !self.rst2 & AFIOEN != 0 && w.is_none() => &mut self.afio_ctl,
            _ => return Err(format!("unsupported MMIO {a:#x}/{n} {w:x?}")),
        };
        if w.is_some() {
            *reg = v
        }
        Ok(*reg)
    }
}
impl Bus for Fabric {
    fn access(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        let mask = u32::MAX >> (32 - n * 8);
        let w = w.map(|v| v & mask);
        let bytes = if let Some(i) = flash_offset(a) {
            if w.is_some() {
                return Err(format!("unsupported Flash programming {a:#x}"));
            }
            self.flash.get(i..i + n)
        } else if (SRAM..SRAM + 20480).contains(&a) {
            let i = (a - SRAM) as usize;
            if let Some(v) = w {
                self.ram
                    .get_mut(i..i + n)
                    .ok_or("SRAM overflow")?
                    .copy_from_slice(&v.to_le_bytes()[..n]);
            }
            self.ram.get(i..i + n)
        } else {
            self.sync();
            self.dirty = true;
            let ret = self
                .mmio(a, n, w)
                .or_else(|e| self.fallback.access(a, n, w, self.now, e))?;
            if w.is_some() {
                let high = self.gpio[1].pads() & PB12 != 0;
                if high != self.edges.last().is_some_and(|e| e.1) {
                    self.edges.push((self.now, high))
                }
            }
            return Ok(ret & mask);
        };
        let mut data = [0; 4];
        data[..n].copy_from_slice(bytes.ok_or("memory boundary")?);
        Ok(u32::from_le_bytes(data))
    }
}
