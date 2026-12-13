//! RM0351 Rev 9 §2 bus fabric. All SRAM paths use the same physical offset.
mod serial;
mod transfers;
use crate::{
    exti::{Exti, Syscfg},
    gpio::{GpioPort, PortId},
    memory_map as m,
    nvic::Nvic,
    pwr::Pwr,
    rcc::{Rcc, reg::*},
    usart::{TxFrame, Usart, UsartId},
};
use essiun_core::{
    state::{RestoreState, StateError},
    time::Tick,
};
use std::cell::Cell;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Stm32l476Bus {
    pub(crate) flash: Vec<u8>,
    pub(crate) sram: Vec<u8>,
    now: Tick,
    rcc: Rcc,
    pub(crate) pwr: Pwr,
    pub(crate) acr: u32,
    gpio: [GpioPort; 8],
    pub(crate) ascr: [u16; 8],
    pub(crate) syscfg: Syscfg,
    exti: Exti,
    usart: [Usart; 4],
    pin_tx: [[Vec<TxFrame>; 16]; 8],
    unsupported: Option<String>,
    #[serde(skip)]
    deadline: Cell<Option<Option<Tick>>>,
}
/// Each host mutation is a sampling boundary, even between CPU instructions.
pub struct GpioMut<'a> {
    bus: &'a mut Stm32l476Bus,
    index: usize,
}
impl std::ops::Deref for GpioMut<'_> {
    type Target = GpioPort;
    fn deref(&self) -> &GpioPort {
        &self.bus.gpio[self.index]
    }
}
impl std::ops::DerefMut for GpioMut<'_> {
    fn deref_mut(&mut self) -> &mut GpioPort {
        &mut self.bus.gpio[self.index]
    }
}
impl Drop for GpioMut<'_> {
    fn drop(&mut self) {
        self.bus.sample_exti(false);
    }
}
impl Stm32l476Bus {
    pub fn new(lse_present: bool) -> Self {
        let mut bus = Self {
            flash: vec![255; m::FLASH_SIZE as usize],
            sram: vec![0; m::SRAM_SIZE as usize],
            now: Tick(0),
            rcc: Rcc::new(lse_present),
            pwr: Pwr::default(),
            acr: 0x600,
            gpio: PortId::ALL.map(GpioPort::new),
            ascr: [0; 8],
            syscfg: Syscfg::default(),
            exti: Exti::default(),
            usart: UsartId::ALL.map(Usart::new),
            pin_tx: Default::default(),
            unsupported: None,
            deadline: Cell::new(None),
        };
        bus.refresh_serial();
        bus.sample_exti(true);
        bus
    }
    pub(crate) fn rebuilt_for_reset(&mut self, lse_present: bool, now: Tick) -> Self {
        let mut bus = Self::new(lse_present);
        bus.flash = std::mem::take(&mut self.flash);
        bus.sram = std::mem::take(&mut self.sram);
        bus.pin_tx = std::mem::take(&mut self.pin_tx);
        for (g, old) in bus.gpio.iter_mut().zip(&self.gpio) {
            for (pin, level) in old.external_inputs().into_iter().enumerate() {
                g.set_external(pin, level);
            }
        }
        bus.sample_exti(true);
        bus.sync(now);
        for (u, old) in bus.usart.iter_mut().zip(&mut self.usart) {
            u.inherit_wire_input(old);
        }
        bus
    }
    pub fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.flash[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
    pub fn load_sram(&mut self, offset: usize, bytes: &[u8]) {
        self.sram[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
    pub fn rcc(&self) -> &Rcc {
        &self.rcc
    }
    pub fn gpio(&self, id: PortId) -> &GpioPort {
        &self.gpio[id.index()]
    }
    pub fn gpio_mut(&mut self, id: PortId) -> GpioMut<'_> {
        GpioMut {
            bus: self,
            index: id.index(),
        }
    }
    pub fn set_external(&mut self, id: PortId, pin: usize, level: Option<bool>) {
        self.gpio_mut(id).set_external(pin, level);
    }
    pub fn exti(&self) -> &Exti {
        &self.exti
    }
    pub fn exti_irq(&self, irq: usize) -> bool {
        self.exti.irq_level(irq)
    }
    pub fn take_exti_event(&mut self) -> bool {
        self.exti.take_event()
    }
    pub fn usart(&self, id: UsartId) -> &Usart {
        &self.usart[id.index()]
    }
    pub fn usart_mut(&mut self, id: UsartId) -> &mut Usart {
        self.deadline.set(None);
        let u = &mut self.usart[id.index()];
        u.sync(self.now);
        u
    }
    pub fn take_unsupported(&mut self) -> Option<String> {
        self.unsupported.take()
    }
    pub fn now(&self) -> Tick {
        self.now
    }
    pub fn next_event(&self) -> Option<Tick> {
        if let Some(deadline) = self.deadline.get() {
            return deadline;
        }
        let deadline = self
            .rcc
            .next_event()
            .into_iter()
            .chain(self.pwr.next_event())
            .chain(self.usart.iter().filter_map(Usart::next_event))
            .min();
        self.deadline.set(Some(deadline));
        deadline
    }
    pub fn set_now(&mut self, now: Tick) {
        self.advance_to(now);
    }
    pub(crate) fn advance_to(&mut self, now: Tick) -> bool {
        if now < self.now {
            return false;
        }
        let mut serviced = false;
        while let Some(t) = self.next_event().filter(|&t| t <= now) {
            serviced = true;
            self.now = t;
            self.deadline.set(None);
            let clocks = self.clocks();
            let clock_event = self.rcc.next_event() == Some(t);
            self.rcc.sync(t);
            self.pwr.sync(t);
            for u in &mut self.usart {
                u.sync(t);
            }
            self.route_tx();
            if clock_event {
                self.refresh_serial();
                if self.clocks() != clocks {
                    self.check_limits();
                }
            }
        }
        self.now = now;
        serviced
    }
    pub fn sync(&mut self, now: Tick) {
        self.set_now(now);
        self.rcc.sync(self.now);
        for u in &mut self.usart {
            u.sync(self.now);
        }
        self.route_tx();
        self.deadline.set(None);
    }
    fn sample_exti(&mut self, rebase: bool) {
        self.exti.sample(
            self.syscfg
                .levels(self.gpio.each_ref().map(GpioPort::pad_levels)),
            rebase,
        );
    }
    pub(crate) fn sample_io_lines(&self, nvic: &mut Nvic) {
        for irq in [6, 7, 8, 9, 10, 23, 40] {
            nvic.set_line(irq, self.exti_irq(irq));
        }
        for (u, irq) in self.usart.iter().zip([37, 38, 39, 70]) {
            nvic.set_line(irq, u.irq_line());
        }
        nvic.set_line(5, self.rcc.read(CIER) & self.rcc.read(CIFR) != 0);
    }
    fn refresh_serial(&mut self) {
        for u in &mut self.usart {
            let id = u.id();
            let (en, bit) = id.gate();
            let kernel = self.rcc.kernel_hz(id);
            u.set_kernel_ratio(self.rcc.hclk_hz(), kernel);
            u.set_clock_enabled(self.rcc.gate(en, bit) && kernel != 0, self.now);
        }
    }
    fn clocks(&self) -> (u32, u32) {
        (self.rcc.sysclk_hz(), self.rcc.hclk_hz())
    }
    fn check_limits(&mut self) {
        let (sys, hclk) = self.clocks();
        if let Some(reason) = self.pwr.check(sys, hclk, self.acr) {
            self.unsupported.get_or_insert_with(|| reason.into());
        }
    }
    fn write_rcc(&mut self, off: u32, v: u32, lanes: u32) {
        self.rcc.sync(self.now);
        let clocks = self.clocks();
        self.rcc.write(off, v, lanes);
        if let Some(reason) = self.rcc.take_error() {
            self.unsupported = Some(reason.into());
            return;
        }
        let reset = self.rcc.read(off);
        match off {
            AHB2RSTR => {
                for id in PortId::ALL {
                    if reset & (1 << id.index()) != 0 {
                        self.gpio[id.index()].reset_registers(id);
                        self.ascr[id.index()] = 0;
                    }
                }
                self.sample_exti(false);
            }
            APB1RSTR1 if reset & (1 << 28) != 0 => {
                self.pwr = Pwr::default();
                self.check_limits();
            }
            APB2RSTR if reset & 1 != 0 => {
                self.syscfg = Syscfg::default();
                self.sample_exti(true);
            }
            _ => {}
        }
        for u in &mut self.usart {
            let (en, bit) = u.id().gate();
            if off + 0x20 == en && reset & (1 << bit) != 0 {
                u.reset();
            }
        }
        self.refresh_serial();
        if self.clocks() != clocks {
            self.check_limits();
        }
    }
}
impl RestoreState for Stm32l476Bus {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.flash.len() != m::FLASH_SIZE as usize
            || self.sram.len() != m::SRAM_SIZE as usize
            || !self.rcc.valid(self.now)
            || self.acr & !0x6707 != 0
            || !self.pwr.valid(self.now)
            || !self.exti.valid(
                self.syscfg
                    .levels(self.gpio.each_ref().map(GpioPort::pad_levels)),
            )
            || !self.syscfg.valid()
            || self
                .gpio
                .iter()
                .zip(PortId::ALL)
                .any(|(g, id)| !g.valid_saved_state(id))
            || self.usart.iter().zip(UsartId::ALL).any(|(u, id)| {
                let (en, bit) = id.gate();
                let enabled = self.rcc.gate(en, bit) && self.rcc.kernel_hz(id) != 0;
                u.id() != id || !u.valid_kernel_state(self.now, enabled)
            })
        {
            return Err(StateError::InvalidState("STM32L476 bus state".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        self.deadline.set(None);
        for u in &mut self.usart {
            u.set_kernel_ratio(self.rcc.hclk_hz(), self.rcc.kernel_hz(u.id()));
        }
    }
}
