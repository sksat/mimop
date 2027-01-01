mod opa;
mod pd;
mod pioc;
mod usbfs;
use mimop::usb::link::{Controller, Link};
mod watch;
use watch::*;
mod adc;
mod flash;
use adc::*;
mod buses;
pub(crate) use buses::remap;
use buses::*;
mod dma;
mod exti;
mod gpio;
pub(crate) mod pin_functions;
mod power;
mod rcc_afio;
mod usart;
use gpio::Port;
use rcc_afio::*;
const FLASH_ACTLR: u32 = 0x40022000;
const LATENCY_MAX: u32 = 2;
use crate::pads::*;
use crate::{
    elf::{SRAM, flash_offset},
    timer::{self, Timer},
};
use mimop_riscv::qingke_v4::{self, Bus, Pfic, SysTick};
const TIM2_UP: u8 = 38;
const TIM2_CC: u8 = 51;
const TIM2EN: u32 = 1;
const RCC: u32 = 0x40021000;
const GPIOA: u32 = 0x40010800;
const GPIO_END: u32 = 0x40011400;
const TIM1EN: u32 = 2048;
const TIM3EN: u32 = 2;
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Fabric {
    pub usb: Box<Link<usbfs::Device>>,
    usb_reset: bool,
    pd: pd::Pd,
    pioc: pioc::Pioc,
    amplifiers: opa::Analog,
    #[serde(skip)]
    usb_due: u64,
    pub g8u6: bool,
    pub buses: Buses,
    pub touch: Vec<(u8, u64, u64, u32)>,
    pub analog: [Option<u32>; 14],
    pub(crate) adc: Adc,
    #[serde(skip)]
    pub(crate) cache: Cache,
    pub fallback: crate::mmio::Fallback,
    pub flash: Vec<u8>,
    pub ram: Vec<u8>,
    pub sdi: [u32; 2],
    /// Virtual time in 48 MHz ticks.
    pub now: u64,
    pub cycles: u64,
    last: u64,
    sync_tick: u64,
    pub due: u64,
    pub dirty: bool,
    pub edges: Vec<PadEdge>,
    pub pads: [[Pad; 24]; 3],
    pub external: [[Drive; 24]; 3],
    gpio: [Port; 3],
    exti: exti::Exti,
    serial: [usart::Usart; 4],
    dma: [dma::Channel; 8],
    dma_ready: u64,
    pcfr: u32,
    afio_ctl: u32,
    apb1: u32,
    apb2: u32,
    ahb: u32,
    rst1: u32,
    rst2: u32,
    cfgr: u32,
    actlr: u32,
    program: flash::Flash,
    power: power::Power,
    watch: Watch,
    tim: [Timer; 3],
    stk: SysTick,
}

impl Default for Fabric {
    fn default() -> Self {
        Self {
            cache: Default::default(),
            usb: Box::new(Link::new(Default::default(), false)),
            usb_reset: false,
            pd: Default::default(),
            pioc: Default::default(),
            amplifiers: Default::default(),
            usb_due: u64::MAX,
            g8u6: false,
            buses: Default::default(),
            touch: Vec::new(),
            analog: Default::default(),
            adc: Default::default(),
            fallback: Default::default(),
            flash: vec![255; 62 * 1024],
            ram: vec![0; 20 * 1024],
            sdi: [0; 2],
            now: 0,
            cycles: 0,
            last: 0,
            sync_tick: 0,
            due: u64::MAX,
            dirty: false,
            edges: vec![],
            pads: Default::default(),
            external: Default::default(),
            gpio: Default::default(),
            exti: Default::default(),
            serial: Default::default(),
            dma: Default::default(),
            dma_ready: 0,
            pcfr: 0,
            afio_ctl: AFIO_RESET,
            apb1: 0,
            apb2: 0,
            ahb: AHB_RESET,
            rst1: 0,
            rst2: 0,
            cfgr: CFGR_RESET,
            actlr: 0,
            program: Default::default(),
            power: Default::default(),
            watch: Default::default(),
            tim: [Timer::default(), Timer::default(), Timer::general()],
            stk: SysTick::default(),
        }
    }
}

impl Fabric {
    pub(crate) fn protected(&self) -> bool {
        self.program.obr & 2 != 0
    }
    pub(crate) fn reset_pad(&self) -> bool {
        !self.g8u6 && self.program.obr & 0x60 == 0
    }
    pub(crate) fn pin_reset(&mut self) -> Result<(), String> {
        self.watch.cause |= 1 << 26;
        self.reset()
    }
    pub fn reset(&mut self) -> Result<(), String> {
        let mut fresh = Self {
            pioc: self.pioc.clone(),
            ..Self::default()
        };
        fresh.pioc.system_reset();
        fresh.program.reload(&self.program);
        if !matches!(fresh.program.obr & 0x60, 0 | 0x60) {
            return Err("reserved FLASH RST_MODE".into());
        }
        fresh.now = self.now;
        fresh.sync_tick = self.now;
        if fresh.program.obr & 4 == 0 {
            fresh.watchdog(0x40003000, Some(0xcccc))?;
            fresh.due = fresh.deadline();
        }
        std::mem::swap(&mut fresh.flash, &mut self.flash);
        std::mem::swap(&mut fresh.ram, &mut self.ram);
        fresh.usb.device.inherit_peer(&mut self.usb.device);
        fresh.usb.inherit(&mut self.usb);
        fresh.g8u6 = self.g8u6;
        fresh.watch.cause = self.watch.cause;
        fresh.analog = self.analog;
        fresh.touch = std::mem::take(&mut self.touch);
        fresh.amplifiers.band = self.amplifiers.band;
        fresh.amplifiers.extra = self.amplifiers.extra;
        fresh.pd.mv = self.pd.mv;
        fresh.power.mv = self.power.mv;
        fresh.update_pvd();
        fresh.buses = std::mem::take(&mut self.buses);
        fresh.buses.reset_spi();
        fresh.buses.reset_i2c();
        fresh.edges = std::mem::take(&mut self.edges);
        fresh.external = self.external;
        fresh.pads = self.pads;
        fresh.resolve()?;
        fresh.fallback = std::mem::take(&mut self.fallback);
        fresh.fallback.store.clear_values();
        *self = fresh;
        self.cache.disturbed = true;
        Ok(())
    }

    fn running(&self, i: usize) -> bool {
        if i == 0 {
            self.apb2 & !self.rst2 & TIM1EN != 0
        } else {
            self.apb1 & !self.rst1 & (1 << (i - 1)) != 0
        }
    }

    pub fn sync(&mut self) {
        let delta = self.cycles - self.last;
        self.last = self.cycles;
        self.sync_tick = self.now;
        self.stk.advance(delta);
        for i in 0..3 {
            if self.running(i) {
                self.tim[i].advance(delta, i == 2)
            }
        }
    }

    pub(crate) fn peripheral_events(&mut self) -> Result<bool, String> {
        if self.opa_due() <= self.cycles && self.opa_event()? {
            return Ok(true);
        }
        if self.pd.due() <= self.cycles {
            self.cache.disturbed = true;
            if self.pd.sample_cc(self.cycles) {
                self.exti.pd_resume();
            }
            if self
                .pd
                .event(self.cycles, &mut self.ram[..self.pioc.host_limit()])
            {
                self.watch.cause |= 1 << 28;
                return Ok(true);
            }
        }
        if self.pioc.running() {
            self.pioc_event()?;
        }
        if self.apb2 & ADC != 0 && self.adc_event() {
            return Ok(true);
        }
        let selected = self.host_select();
        let clock = self.buses.pending.is_some() || self.peer_clock().is_some();
        self.buses.events(
            self.cycles,
            self.apb2 & SPI != 0,
            self.apb1 & I2C != 0,
            self.last_i2c_rx(),
        )?;
        if clock || selected.is_some() && self.host_select().is_none() {
            self.resolve()?
        }
        Ok(false)
    }

    pub fn schedule(&mut self, p: &mut Pfic) -> Result<(), String> {
        p.line(45, self.usb_irq());
        self.opa_lines(p);
        p.line(47, self.pioc.irq());
        p.line(49, self.ahb & pd::GATE != 0 && self.pd.irq());
        p.line(16, self.watch_irq());
        p.line(18, self.program.wake_irq());
        if self.exti.pulses != 0 {
            p.signal_event()
        }
        self.adc_triggers();
        self.dma_schedule(p)?;
        p.line(29, self.apb2 & ADC != 0 && self.adc.irq());
        self.bus_lines(p);
        self.exti.lines(p);
        self.timer_lines(p);
        p.line(12, self.stk.irq());
        p.line(14, self.stk.software());
        self.serial_schedule(p);
        self.due = self.deadline();
        self.dirty = self.usb_due <= self.cycles;
        Ok(())
    }

    fn timer_lines(&self, p: &mut Pfic) {
        if self.apb2 & TIM1EN == 0 && self.apb1 & 3 == 0 {
            p.release_lines((0x1f << 34) | (0xf << 51));
            return;
        }
        for (i, (up, cc)) in [(35, 37), (TIM2_UP, TIM2_CC), (54, 54)]
            .into_iter()
            .enumerate()
        {
            let (u, c) = self.tim[i].irqs();
            let trigger = self.tim[i].trigger_irq();
            p.line(up, self.running(i) && (u || i == 2 && (c || trigger)));
            if i != 2 {
                p.line(cc, self.running(i) && c);
                p.line([34, 53][i], self.running(i) && self.tim[i].brake_irq());
                p.line([36, 52][i], self.running(i) && trigger);
            }
        }
    }

    fn deadline(&self) -> u64 {
        let mut timer = if self.pioc.running() { 1 } else { u64::MAX };
        for i in 0..3 {
            if self.running(i) {
                timer = timer.min(self.tim[i].next());
            }
        }
        let serial = if self.serial_clocked() {
            self.serial
                .iter()
                .map(usart::Usart::due)
                .min()
                .unwrap_or(u64::MAX)
        } else {
            u64::MAX
        };
        self.last
            .saturating_add(timer.min(self.stk.next()))
            .min(self.spi_edge_due())
            .min(self.usb_due)
            .min(self.opa_due())
            .min(self.pd.due())
            .min(serial)
            .min(self.dma_due())
            .min(self.buses.due(self.apb2 & SPI != 0, self.apb1 & I2C != 0))
            .min(if self.apb2 & ADC != 0 {
                self.adc.due()
            } else {
                u64::MAX
            })
            .min(self.flash_due())
            .min(self.awu_due())
            .min(self.watchdog_due())
    }

    fn mmio(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        if a & !1023 == 0x40023400 {
            return self.usb_access(a, n, w);
        }
        if (0x1ffff800..0x1ffff810).contains(&a) {
            let i = (a & 15) as usize;
            if let Some(value) = w {
                self.stage(flash::OPTIONS + i, n, value)?;
                return Ok(0);
            }
            let mut data = [0; 4];
            data[..n].copy_from_slice(
                self.program
                    .options
                    .get(i..i + n)
                    .ok_or("option boundary")?,
            );
            return Ok(u32::from_le_bytes(data));
        }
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

                _ => None,
            };
            if let Some(val) = identity {
                return Ok(val);
            }
        }
        if let Some(i) = usart::BASE
            .iter()
            .position(|base| a.wrapping_sub(*base) < 0x400)
        {
            if !self.clocked(i) || !(matches!(n, 2 | 4) || n == 1 && a - usart::BASE[i] == 4) {
                return Err(format!("USART{} clock or width {n}", i + 1));
            }
            let value = self.serial[i].access(self.cycles, a - usart::BASE[i], w)?;
            if w.is_none() && a == usart::BASE[i] + 4 && self.serial[i].rts() {
                self.resolve()?;
            }
            return Ok(value);
        }
        let reg = match a {
            0x40007000 | 0x40007004 | 0x40026400 | 0x40026404 | 0x40026408
                if matches!(n, 2 | 4) =>
            {
                return self.power_access(a, w);
            }
            0x40002c00..=0x400033ff if matches!(n, 2 | 4) => return self.watchdog(a, w),
            0x40012400..=0x400127ff if n == 4 && self.apb2 & !self.rst2 & ADC != 0 => {
                return self.adc_access(a & 1023, w);
            }
            0x40013000..=0x400133ff | 0x40005400..=0x400057ff => return self.bus_access(a, n, w),
            0xe0000380 | 0xe0000384 => &mut self.sdi[((a >> 2) & 1) as usize],
            0xe000f000..=0xe000f014 if n == 4 => return self.stk.access(a & 255, w),
            0x40020000..=0x400203ff if n == 4 && self.ahb & DMA1EN != 0 => {
                return self.dma_access(a - 0x40020000, w);
            }
            0x40026000 | 0x40026002 if n == 2 => return self.analog_access(a & 1023, w),
            0x40026004..=0x40026014 if n == 4 => return self.analog_access(a & 1023, w),
            0x40026c00..=0x40026c3f => return self.pioc_access(a as u8, n, w),
            0x40027000..=0x40027013 if self.ahb & pd::GATE != 0 && !self.pd.reset => {
                return self.pd.access(
                    a & 1023,
                    n,
                    w,
                    self.cycles,
                    &self.ram[..self.pioc.host_limit()],
                );
            }
            0x40021000..=0x400210ff if n == 4 => return self.rcc(a - RCC, w),
            FLASH_ACTLR if v <= LATENCY_MAX => &mut self.actlr,
            0x40022004..=0x400220ff if n == 4 => return self.flash_access(a & 255, w),
            0x40000000..=0x400007ff | 0x40012c00..=0x40012fff => {
                let i = if a >= 0x40012c00 {
                    0
                } else if a < 0x40000400 {
                    1
                } else {
                    2
                };
                let off = a & 1023;
                if !self.running(i) || !(n == 2 || n == 4 && (52..=64).contains(&off)) {
                    return Err(format!("TIM{} clock/reset or width {n}", i + 1));
                }
                return self.tim[i].access(i, off, w);
            }
            0x40010800..=0x400113ff => {
                let i = ((a - GPIOA) / 1024) as usize;
                if n != 4 {
                    return Err(format!("unsupported GPIO width {n}"));
                }
                if self.apb2 & !self.rst2 & (IOPAEN << i) == 0 {
                    return Err(format!("GPIO clock/reset {a:#x}"));
                }
                return self.gpio[i].access(a & 1023, w, &self.pads[i]);
            }
            0x40010400..=0x40010414 if n == 4 => return self.exti.access(a - 0x40010400, w),
            PCFR1 | EXTICR1 | EXTICR2 | AFIO_CTLR => return self.afio(a, n, w),
            _ => return Err(format!("unsupported MMIO {a:#x}/{n} {w:x?}")),
        };
        if w.is_some() {
            *reg = v
        }
        Ok(*reg)
    }
}

/// Host-side data that never contributes to machine identity.
#[derive(Default)]
pub(crate) struct Cache {
    decode: Box<mimop_riscv::DecodeCache>,
    /// An instruction changed memory or accessed a peripheral, so repeating the
    /// instructions around it can have a new effect.
    pub(crate) disturbed: bool,
    /// Take the full path for every access, as a reference for [`Fabric::unscheduled_mmio`].
    #[cfg(test)]
    pub(crate) always_schedule: bool,
}

impl Clone for Cache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for Cache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl Eq for Cache {}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DecodeCache")
    }
}

impl Fabric {
    // Keep the SRAM ownership check off the register-only instruction path.
    #[inline(never)]
    fn quiet_memory(&mut self, a: u32, n: usize, w: Option<u32>) -> Option<u32> {
        let i = a.wrapping_sub(SRAM) as usize;
        let mut data = [0; 4];
        if let Some(bytes) = self.ram.get_mut(i..i.checked_add(n)?) {
            if i + n > self.pioc.host_limit() {
                return None;
            }
            if let Some(v) = w {
                let new = &v.to_le_bytes()[..n];
                self.cache.disturbed |= bytes != new;
                bytes.copy_from_slice(new);
            }
            data[..n].copy_from_slice(bytes);
        } else if w.is_none() {
            let i = flash_offset(a)?;
            data[..n].copy_from_slice(self.flash.get(i..i + n)?);
        } else {
            return None;
        }
        Some(u32::from_le_bytes(data))
    }

    /// Accesses that cannot change a pad, a deadline or an interrupt line, so
    /// polling loops do not schedule every peripheral again.
    fn unscheduled_mmio(
        &mut self,
        a: u32,
        n: usize,
        w: Option<u32>,
    ) -> Option<Result<u32, String>> {
        #[cfg(test)]
        if self.cache.always_schedule {
            return None;
        }
        const COUNTER_REGISTERS: [u32; 2] = [timer::INTFR, timer::CNT];
        match (a, w) {
            (GPIOA..GPIO_END, _) if n == 4 => {
                let i = ((a - GPIOA) / 1024) as usize;
                if self.apb2 & !self.rst2 & (IOPAEN << i) == 0 {
                    return None;
                }
                let mut port = self.gpio[i].clone();
                let value = port.access(a & 1023, w, &self.pads[i]);
                (value.is_ok() && port == self.gpio[i]).then_some(value)
            }
            (0x40000000..=0x400007ff | 0x40012c00..=0x40012fff, None)
                if n == 2 && COUNTER_REGISTERS.contains(&(a & 1023)) =>
            {
                self.sync();
                Some(self.mmio(a, n, w)).filter(Result::is_ok)
            }
            (0xe000f000..=0xe000f014, None) if n == 4 => {
                self.sync();
                Some(self.stk.access(a & 255, w)).filter(Result::is_ok)
            }
            _ => None,
        }
    }
}

impl Bus for Fabric {
    #[inline]
    fn fetch_halfword(&mut self, pc: u32) -> Result<u32, String> {
        let i = (pc & !0x08000000) as usize;
        if let Some(bytes) = self.flash.get(i..i.saturating_add(2)) {
            return Ok(u16::from_le_bytes([bytes[0], bytes[1]]) as u32);
        }
        self.access(pc, 2, None)
    }

    #[inline]
    fn fetch(&mut self, pc: u32) -> Result<u32, String> {
        let i = (pc & !0x08000000) as usize;
        if let Some(bytes) = self.flash.get(i..i.saturating_add(4)) {
            let raw = u32::from_le_bytes(bytes.try_into().unwrap());
            return Ok(if raw & 3 == 3 { raw } else { raw & 0xffff });
        }
        let low = self.fetch_halfword(pc)?;
        if low & 3 != 3 {
            return Ok(low);
        }
        Ok(low | self.fetch_halfword(pc.wrapping_add(2))? << 16)
    }

    #[inline]
    fn decode_instruction(&mut self, pc: u32, raw: u32) -> mimop_riscv::Decoded {
        self.cache.decode.get_with(pc, raw, qingke_v4::decode)
    }

    #[inline]
    fn quiet_fetch(&mut self, pc: u32) -> Option<u32> {
        let i = (pc & !0x08000000) as usize;
        let bytes = self.flash.get(i..i.checked_add(4)?)?;
        let raw = u32::from_le_bytes(bytes.try_into().unwrap());
        Some(if raw & 3 == 3 { raw } else { raw & 0xffff })
    }

    #[inline]
    fn quiet_access(&mut self, a: u32, n: usize, w: Option<u32>) -> Option<u32> {
        if a >= SRAM + 20480 {
            return None;
        }
        self.quiet_memory(a, n, w)
    }

    fn access(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        let mask = u32::MAX >> (32 - n * 8);
        let w = w.map(|v| v & mask);
        let bytes = if let Some(i) = flash_offset(a) {
            if let Some(value) = w {
                self.cache.disturbed = true;
                self.stage(i, n, value)?;
                return Ok(0);
            }
            self.flash.get(i..i + n)
        } else if (SRAM..SRAM + 20480).contains(&a) {
            let i = (a - SRAM) as usize;
            if i + n > self.pioc.host_limit() {
                return Err("SRAM assigned to PIOC program ROM".into());
            }
            if let Some(v) = w {
                let old = self.ram.get_mut(i..i + n).ok_or("SRAM overflow")?;
                let new = &v.to_le_bytes()[..n];
                self.cache.disturbed |= old != new;
                old.copy_from_slice(new);
            }
            self.ram.get(i..i + n)
        } else {
            self.cache.disturbed = true;
            if let Some(value) = self.unscheduled_mmio(a, n, w) {
                return value;
            }
            // Reading USART status only arms flag clearing. Due events run before fetch.
            if w.is_some() || !usart::BASE.contains(&a) {
                self.sync();
                self.dirty = true;
            }
            let ret = self
                .mmio(a, n, w)
                .or_else(|e| self.fallback.access(a, n, w, self.now, e))?;
            if w.is_some()
                && matches!(a, 0x40023400|0x40023401|0x40013000|0x40013004|0x4001300c|0x40000000..=0x400007ff|0x40012c00..=0x40012fff|0x40010004 | 0x40010800..=0x400113ff | 0x4002100c..=0x4002101c | 0x40004400..=0x40004c18 | 0x40013800..=0x40013818)
            {
                self.resolve()?;
            }
            if w.is_some()
                && matches!(
                    a,
                    0x40023400
                        ..=0x400237ff
                            | AFIO_CTLR
                            | 0x4001100c
                            | 0x4001101c
                            | 0x40011020
                            | 0x40021004
                            | 0x4002100c
                            | 0x40021014
                            | 0x40021028
                )
            {
                self.usb_config()?;
            }
            return Ok(ret & mask);
        };
        let mut data = [0; 4];
        data[..n].copy_from_slice(bytes.ok_or("memory boundary")?);
        Ok(u32::from_le_bytes(data))
    }
}

impl Fabric {
    pub(crate) fn valid_state(&mut self, now: u64) -> bool {
        use mimop::state::RestoreState;
        if self.usb.host.validate_restored().is_err()
            || !self.usb.device.valid()
            || (!self.usb.wired && self.usb.cable)
        {
            return false;
        }
        let due = self.due;
        self.schedule_usb();
        let count = self.edges.len();
        let original = self.serial.clone();
        self.flash.len() == 62 * 1024
            && self.ram.len() == 20 * 1024
            && self.last <= self.cycles
            && self.cycles <= now
            && self.now <= now
            && self.due >= self.cycles
            && self.valid_clocks()
            && self.sync_tick <= self.now
            && self.adc.valid()
            && self.pd.valid()
            && self.buses.valid()
            && self.watch.valid()
            && self.power.valid()
            && self.program.valid()
            && self.valid_dma()
            && self.dma_ready <= self.cycles.saturating_add(1)
            && self
                .serial
                .iter()
                .enumerate()
                .all(|(i, u)| u.valid(self.cycles, self.clocked(i)))
            && self.exti.valid()
            && self.actlr <= LATENCY_MAX
            && self.stk.valid_state()
            && self
                .tim
                .iter()
                .enumerate()
                .all(|(i, t)| t.valid_state(i == 2))
            && self.gpio.iter().all(|p| p.out < 1 << 24)
            && self
                .edges
                .iter()
                .all(|e| e.format.valid() && e.pin < 24 && e.tick <= now)
            && self.edges.is_sorted_by_key(|e| e.tick)
            && !self.dirty
            && due == self.deadline()
            && self.resolve().is_ok()
            && original == self.serial
            && self.edges.len() == count
    }
}

// Keep remaining HCLK cycles while an APB gate is closed.
fn gate_deadline<T>(pending: &mut Option<(u64, T)>, cycles: u64, old: u32, new: u32, bit: u32) {
    if (old ^ new) & bit != 0
        && let Some((due, _)) = pending
    {
        *due = if new & bit == 0 {
            due.saturating_sub(cycles)
        } else {
            cycles.saturating_add(*due)
        };
    }
}

impl super::System {
    /// Inject a single CSS break event into TIM1 and TIM2 (RM §12.3.8).
    pub fn clock_failure(&mut self) -> Result<(), String> {
        self.bus.now = self.now;
        self.bus.sync();
        for i in 0..2 {
            if self.bus.running(i) && self.bus.tim[i].braking() {
                self.bus.tim[i].trip();
            }
        }
        self.bus.resolve()?;
        self.bus.external_change(&mut self.hart.pfic);
        Ok(())
    }
}
