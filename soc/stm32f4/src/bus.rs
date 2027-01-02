//! STM32F4 memory and MMIO bus. Unknown peripherals fail visibly; SCS belongs to the CPU.
//! This bus does not decode bit-band aliases at 0x2200_0000 and 0x4200_0000;
//! they belong to Cortex-M4 core integration.
//! USART alternate-function pads are idle-high while enabled; individual data
//! bit transitions are represented by completed frames, not GPIO edges.
use crate::{
    adc::Adc,
    chip::F4Chip,
    dbgmcu::F4Dbgmcu,
    dma::{self, Dma, DmaPort, DmaPortError, bit as dma_bit},
    exti::Exti,
    f411::Stm32f411,
    flash_interface::FlashInterface,
    gpio::{GpioPort, PinDrive, PortId},
    memory_map as m,
    pwr::F4Pwr,
    rcc::{F4Rcc, PeripheralBlock, PeripheralId},
    syscfg::Syscfg,
    tim::{Tim, TimId, signal},
    usart::{Usart, UsartId},
};
use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use mimop::time::Tick;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};

mod can;
mod rtc;
mod spi_i2c;
mod usb;
pub type Stm32f411Bus = Stm32f4Bus<Stm32f411>;

#[derive(Clone, Default)]
struct AuxiliaryEvents {
    watchdog: Option<Tick>,
    clock_initialized: bool,
    next: Option<Tick>,
}

use mimop_stm32_common::boundary::{Deadlines, earliest, sample_lines};

pub(crate) const IRQ_EXTI: u16 = 1 << 0;
pub(crate) const IRQ_ADC: u16 = 1 << 1;
pub(crate) const IRQ_SERIAL: u16 = 1 << 2;
pub(crate) const IRQ_TIM: u16 = 1 << 3;
pub(crate) const IRQ_DMA: u16 = 1 << 4;
pub(crate) const IRQ_PORTS_HELD: u16 = 1 << 6;
pub(crate) const IRQ_PORTS: u16 = 1 << 5;
pub(crate) const IRQ_FLASH: u16 = 1 << 7;
pub(crate) const IRQ_USB: u16 = 1 << 8;
pub(crate) const IRQ_WATCHDOG: u16 = 1 << 9;
pub(crate) const IRQ_CSS: u16 = 1 << 10;
const IRQ_ALL: u16 = IRQ_CSS
    | IRQ_WATCHDOG
    | IRQ_FLASH
    | IRQ_PORTS
    | IRQ_EXTI
    | IRQ_ADC
    | IRQ_SERIAL
    | IRQ_TIM
    | IRQ_DMA;

fn default_events_dirty() -> std::cell::Cell<bool> {
    std::cell::Cell::new(true)
}

mod sorted_reset {
    use super::PeripheralId;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::HashSet;
    pub fn serialize<S: Serializer>(
        set: &HashSet<PeripheralId>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut values: Vec<_> = set.iter().copied().collect();
        values.sort_by_key(|v| *v as u8);
        values.serialize(serializer)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HashSet<PeripheralId>, D::Error> {
        Ok(Vec::<PeripheralId>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

// `Stm32f4Bus<C>` is monomorphised in the crate that names the chip, so these
// non-generic helpers on its hot read/write path need `#[inline]` to be
// inlined across the crate boundary (without it F411 `step_one` paid a call
// and a libc memcpy per access).
#[inline]
fn access_lanes(address: u32, width: AccessWidth) -> (usize, u32) {
    let byte_count = match width {
        AccessWidth::Byte => 1,
        AccessWidth::HalfWord => 2,
        AccessWidth::Word => 4,
    };
    let low_mask = u32::MAX >> (32 - byte_count * 8);
    (byte_count, low_mask << ((address & 3) * 8))
}

#[inline]
fn read_bytes(bytes: &[u8], offset: usize, count: usize) -> u32 {
    let mut word = [0; 4];
    word[..count].copy_from_slice(&bytes[offset..offset + count]);
    u32::from_le_bytes(word)
}

#[derive(Clone, Copy)]
enum Target {
    Flash(usize),
    Sram(usize),
    Rcc(u32),
    FlashIf(u32),
    Gpio(usize, u32),
    Sai(usize, u32),
    Spdif(u32),
    I2sExt(usize, u32),
    Spi(usize, u32),
    I2c(usize, u32),
    Usart(usize, u32),
    Rtc,
    Fmc,
    Crc,
    Iwdg(u32),
    Wwdg(u32),
    Can(u32),
    Usb(u32),
    Dbg(u32),
    Syscfg(u32),
    Exti(u32),
    Pwr(u32),
    Tim(usize, u32),
    Dma(usize, u32),
    Dac(u32),
    Adc(u32),
    FactoryCalibration(usize),
}
use mimop_stm32_common::bus::Register;
impl Target {
    fn register<C: F4Chip>(&self, address: u32) -> Register {
        use Register::*;
        use Target::*;
        let off = address & 0x3fc;
        match self {
            // RM0383 §§9.5, 13.4, 15.4–20.5; RM0390 §§9.5, 20.4–26.7.
            Dma(..) | Crc | Can(_) => WordOnly,
            // RM0383/RM0390 §§3.8.2–3.8.3 restrict both unlock keys.
            FlashIf(_) if matches!(off, 4 | 8) => WordOnly,
            // RM0383 §8.4.5 and RM0390 §7.4.5 restrict IDR reads.
            Gpio(..) if off == crate::gpio::reg::IDR => WordOnly,
            Gpio(..) => Register::gpio(address),
            Spi(..) if off == 12 => Native,
            I2c(..) if off == 16 => Native,
            Usart(..) if off == 4 => Native,
            Usart(..) if C::USART_HALFWORD => ApbHalf,
            Spi(..) | I2c(..) | Iwdg(_) | Wwdg(_) => ApbHalf,
            Tim(..) if !matches!(off, 0x24 | 0x2c | 0x34..=0x40) => ApbHalf,
            Tim(..) | Usart(..) | Rtc | Pwr(_) | Syscfg(_) | Exti(_) | Dac(_) | Adc(_) => Apb,
            _ => Native,
        }
    }
}

#[derive(Clone, Copy)]
enum PollRegister {
    FlashStatus,
    TimSr(usize),
    TimCnt(usize),
    TimCr1(usize),
    Spi(usize),
    Usart(usize),
    Dma,
    AdcSr,
    GpioIdr(usize),
    Static,
}

#[inline]
fn poll_register<C: F4Chip>(
    target: Target,
    address: u32,
    width: AccessWidth,
) -> Option<PollRegister> {
    if width != AccessWidth::Word && target.register::<C>(address) == Register::WordOnly {
        return None;
    }
    match target {
        Target::Adc(o) if o & 0xfc == crate::adc::reg::SR => Some(PollRegister::AdcSr),
        Target::Adc(o)
            if o & !3 != crate::adc::reg::CDR
                && o & 0xfc != crate::adc::reg::DR
                && o & !3 != crate::adc::reg::CSR =>
        {
            Some(PollRegister::Static)
        }
        Target::Tim(i, o) if o & !3 == crate::tim::reg::SR => Some(PollRegister::TimSr(i)),
        Target::Tim(i, o) if o & !3 == crate::tim::reg::CNT => Some(PollRegister::TimCnt(i)),
        Target::Tim(i, o) if o & !3 == crate::tim::reg::CR1 => Some(PollRegister::TimCr1(i)),
        Target::Tim(_, o) if o & !3 <= crate::tim::reg::OR && o & !3 != crate::tim::reg::EGR => {
            Some(PollRegister::Static)
        }
        Target::Spi(i, o) if o & !3 == crate::spi::reg::SR => Some(PollRegister::Spi(i)),
        Target::Usart(i, o)
            if matches!(
                o & !3,
                crate::usart::reg::SR
                    | crate::usart::reg::BRR
                    | crate::usart::reg::CR1
                    | crate::usart::reg::CR2
                    | crate::usart::reg::CR3
            ) =>
        {
            Some(PollRegister::Usart(i))
        }
        Target::Gpio(i, o) if o & !3 == crate::gpio::reg::IDR => Some(PollRegister::GpioIdr(i)),
        Target::Gpio(_, o) if o & !3 == crate::gpio::reg::ODR => Some(PollRegister::Static),
        Target::Rcc(o)
            if matches!(
                o & !3,
                crate::rcc::reg::CR | crate::rcc::reg::CFGR | crate::rcc::reg::PLLCFGR
            ) =>
        {
            Some(PollRegister::Static)
        }
        Target::Pwr(o) if o & !3 == 4 => Some(PollRegister::Static),
        Target::FlashIf(o) if o & !3 == crate::flash_interface::reg::SR => {
            Some(PollRegister::FlashStatus)
        }
        Target::FlashIf(o) if o & !3 == crate::flash_interface::reg::ACR => {
            Some(PollRegister::Static)
        }
        Target::Dma(_, o)
            if matches!(o & !3, crate::dma::reg::LISR | crate::dma::reg::HISR)
                || (crate::dma::reg::STREAM_BASE..=crate::dma::reg::STREAM_LAST).contains(&o)
                    && matches!(
                        ((o - crate::dma::reg::STREAM_BASE) % crate::dma::reg::STREAM_STRIDE) & !3,
                        0 | 4
                    ) =>
        {
            Some(PollRegister::Dma)
        }
        _ => None,
    }
}

/// One observed GPIO pad level transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PadEdge {
    pub tick: Tick,
    pub port: PortId,
    pub pin: u8,
    pub level: bool,
}

/// Owns flash, SRAM, and the modelled STM32F4 peripheral banks.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct Stm32f4Bus<C: F4Chip> {
    #[serde(skip)]
    enabled_mask: u64,
    #[serde(skip)]
    auxiliary: AuxiliaryEvents,
    flash: Vec<u8>,
    sram: Vec<u8>,
    rcc: F4Rcc<C>,
    #[serde(skip)]
    debug_hold: bool,
    #[serde(skip)]
    pub(crate) last_watchdog_reset: Option<(&'static str, Tick)>,
    rtc: Box<mimop_stm32_common::ip::rtc_clock::Domain>,
    fmc: C::Fmc,
    crc: mimop_stm32_common::ip::crc::Crc,
    pub(crate) iwdg: mimop_stm32_common::ip::iwdg::Iwdg,
    #[serde(
        serialize_with = "can::save::<C, _>",
        deserialize_with = "can::load::<C, _>"
    )]
    pub(crate) can: Box<mimop_stm32_common::ip::bxcan::BxCan>,
    usb: Box<usb::Link>,
    pub(crate) wwdg: mimop_stm32_common::ip::wwdg::Wwdg,
    flash_if: FlashInterface,
    gpio: [GpioPort; 6],
    #[serde(skip)]
    timer_routes: [[Option<(usize, usize)>; 16]; 6],
    #[serde(skip)]
    timer_pin_masks: [u16; 6],
    #[serde(skip)]
    timer_channel_masks: [u8; 14],
    #[serde(skip)]
    timer_routed_mask: u16,
    #[serde(skip)]
    capture_pin_masks: [u16; 6],
    usart: [Usart; 6],
    ports: Box<spi_i2c::SerialPorts>,
    pin_tx: [[Vec<crate::usart::TxFrame>; 16]; 6],
    dbg: F4Dbgmcu<C>,
    syscfg: Syscfg,
    exti: Exti,
    pub(crate) stopped: bool,
    pwr: F4Pwr<C>,
    tim: [Tim; 14],
    timer_requests: mimop_stm32_common::ip::tim::TimDmaRequests<14>,
    dma: [Dma; 2],
    dac: mimop_stm32_common::ip::dac::Dac,
    adc: Adc,
    multi: crate::adc::multi::Multi,
    extra_adc: Vec<Adc>,
    #[serde(skip)]
    adc_irq_dirty: bool,
    #[serde(skip)]
    adc_irq_active: bool,
    #[serde(skip)]
    analog_timers: u16,
    #[serde(skip)]
    analog_exti: bool,
    #[serde(skip)]
    next_adc_event: std::cell::Cell<Option<Tick>>,
    #[serde(skip, default = "default_events_dirty")]
    adc_deadline_dirty: std::cell::Cell<bool>,
    #[serde(skip)]
    dma_servicing: bool,
    #[serde(skip)]
    dma_order: [u32; 2],
    #[serde(skip)]
    dma_irq_dirty: u16,
    #[serde(skip)]
    dma_irq_active: u16,
    #[serde(skip)]
    request_event: std::cell::Cell<Option<Tick>>,
    #[serde(skip)]
    tim_events: Deadlines<14>,
    #[serde(skip)]
    next_event: std::cell::Cell<Option<Tick>>,
    #[serde(skip, default = "default_events_dirty")]
    events_dirty: std::cell::Cell<bool>,
    #[serde(skip)] // performance-only boundary cache generation
    boundary_generation: u64,
    #[serde(skip)]
    tim_irq_dirty: u16,
    #[serde(skip)]
    tim_irq_active: u16,
    #[serde(skip)]
    serial_irq_dirty: u8,
    #[serde(skip)]
    serial_irq_active: u8,
    #[serde(skip)]
    exti_sample_dirty: bool,
    #[serde(skip)]
    exti_irq_dirty: bool,
    #[serde(skip)]
    irq_sample_mask: u16,
    #[serde(rename = "unsupported")]
    attention: mimop::op_limits::BusAttention,
    now: Tick,
    #[serde(skip)]
    usart_events: Deadlines<6>,
    #[serde(with = "sorted_reset")]
    reset: HashSet<PeripheralId>,
    #[serde(skip)]
    pad_edges: Option<Vec<PadEdge>>,
}

struct PadSnapshot {
    cs: Option<u16>,
    edges: Option<(u16, [PinDrive; 16])>,
}

/// Mutable RCC view that propagates clock and reset changes when released.
pub struct RccGuard<'a, C: F4Chip = Stm32f411> {
    bus: &'a mut Stm32f4Bus<C>,
}

/// Mutable GPIO view that applies AF routing changes when released.
pub struct GpioMut<'a, C: F4Chip = Stm32f411> {
    bus: &'a mut Stm32f4Bus<C>,
    index: usize,
    routing_before: [u32; 3],
    before: u16,
    cs_levels_before: Option<u16>,
}
impl<C: F4Chip> GpioMut<'_, C> {
    pub fn set_external(&mut self, pin: usize, level: Option<bool>) {
        let changed = pin < 16 && self.bus.gpio[self.index].external_inputs()[pin] != level;
        self.bus.gpio[self.index].set_external(pin, level);
        if changed {
            self.bus.spdif_pad(self.index, pin);
            self.bus.spi_external(self.index * 16 + pin);
        }
        if changed && let Some(id) = self.bus.routed_rx(PortId::ALL[self.index], pin) {
            let high = self.bus.gpio[self.index].pad_levels() & (1 << pin) != 0;
            let now = self.bus.now;
            self.bus.usart_mut(id).rx_pad(high, now);
        }
    }
}
impl<C: F4Chip> Deref for GpioMut<'_, C> {
    type Target = GpioPort;
    fn deref(&self) -> &GpioPort {
        &self.bus.gpio[self.index]
    }
}
impl<C: F4Chip> DerefMut for GpioMut<'_, C> {
    fn deref_mut(&mut self) -> &mut GpioPort {
        &mut self.bus.gpio[self.index]
    }
}
impl<C: F4Chip> Drop for GpioMut<'_, C> {
    fn drop(&mut self) {
        let port = &self.bus.gpio[self.index];
        let rising =
            mimop_stm32_common::power::wake_levels(port.pad_levels(), port.external_inputs())
                & !self.before;
        let enabled = self.bus.pwr.read(4, false);
        if (self.index == PortId::A.index() && rising & 1 != 0 && enabled & 256 != 0)
            || (self.index == PortId::C.index() && rising & (1 << 13) != 0 && enabled & 128 != 0)
        {
            self.bus.pwr.wake();
        }
        let routing_after = [
            port.config(crate::gpio::reg::MODER),
            port.config(crate::gpio::reg::AFRL),
            port.config(crate::gpio::reg::AFRH),
        ];
        if routing_after != self.routing_before {
            self.bus.reroute_ports();
            self.bus.schedule_can();
        }
        if let Some(before) = self.cs_levels_before {
            let after = self.bus.gpio[self.index].cs_levels();
            self.bus.ports.update_cs(self.index, before ^ after, after);
        }
        if routing_after != self.routing_before {
            for timer in &mut self.bus.tim {
                timer.sync(self.bus.now);
            }
            self.bus.rebuild_timer_routes();
            self.bus.refresh_af_outputs();
            self.bus.invalidate_all_tim_deadlines();
        }
        self.bus.sample_cts();
        self.bus.sample_capture_port(self.index);
        if (self.index == PortId::C.index() || (C::RTC_AF2 && self.index == PortId::A.index()))
            && self.bus.rtc.rtc.watching_pins()
        {
            self.bus.sample_rtc();
        }
    }
}

/// Mutable DMA register view that invalidates IRQ sampling when released.
pub struct DmaGuard<'a, C: F4Chip = Stm32f411> {
    bus: &'a mut Stm32f4Bus<C>,
    index: usize,
}
impl<C: F4Chip> Deref for DmaGuard<'_, C> {
    type Target = Dma;
    fn deref(&self) -> &Dma {
        &self.bus.dma[self.index]
    }
}
impl<C: F4Chip> DerefMut for DmaGuard<'_, C> {
    fn deref_mut(&mut self) -> &mut Dma {
        &mut self.bus.dma[self.index]
    }
}
impl<C: F4Chip> Drop for DmaGuard<'_, C> {
    fn drop(&mut self) {
        self.bus.bump_boundary_generation();
        self.bus.dma_irq_dirty |= 0xff << (8 * self.index);
        self.bus.irq_sample_mask |= IRQ_DMA;
        self.bus.refresh_dma_active();
        self.bus.refresh_i2c_dma();
    }
}

impl<C: F4Chip> RccGuard<'_, C> {
    /// Write RCC register lanes and apply clock and reset effects immediately.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        self.bus.auxiliary.clock_initialized = false;
        self.bus.write_rcc(offset, value, lanes);
    }
}

impl<C: F4Chip> Deref for RccGuard<'_, C> {
    type Target = F4Rcc<C>;
    fn deref(&self) -> &F4Rcc<C> {
        &self.bus.rcc
    }
}

impl<C: F4Chip> DerefMut for RccGuard<'_, C> {
    fn deref_mut(&mut self) -> &mut F4Rcc<C> {
        &mut self.bus.rcc
    }
}

impl<C: F4Chip> Drop for RccGuard<'_, C> {
    fn drop(&mut self) {
        self.bus.auxiliary.clock_initialized = false;
        self.bus.refresh_rcc();
        self.bus.schedule_can();
    }
}

impl<C: F4Chip> Stm32f4Bus<C> {
    pub(crate) fn canonicalize_state(&mut self) {
        for usart in &mut self.usart {
            usart.sync(self.now);
        }
    }
    pub(crate) fn valid_saved_state(&self) -> bool {
        self.flash.len() == C::FLASH_SIZE as usize
            && self.sram.len() == C::SRAM_SIZE as usize
            && self.timer_requests.valid_for(C::TIMERS)
            && !self.dma_servicing
            && self
                .gpio
                .iter()
                .zip(PortId::ALL)
                .all(|(port, id)| port.valid_saved_state(id))
            && self
                .tim
                .iter()
                .zip(C::TIMERS)
                .all(|(timer, id)| timer.valid_saved_state(id))
            && self.usart.iter().all(Usart::valid_saved_state)
            && self.dma.iter().all(Dma::valid_saved_state)
            && self.ports.valid_instances::<C>()
            && self.dac.valid(self.now, dac_trigger)
            && self.multi.valid()
            && self.extra_adc.len() == Self::EXTRA_ADCS
            && self.adcs().all(Adc::valid_saved_state)
    }
    fn refresh_cs(&mut self) {
        for (i, gpio) in self.gpio.iter().enumerate() {
            if self.ports.cs[i] != 0 {
                self.ports.update_cs(i, !0, gpio.cs_levels());
            }
        }
    }

    pub(crate) fn restore_caches(&mut self) {
        self.refresh_gates();
        self.refresh_pair_clocks();
        self.rebuild_port_events();
        self.auxiliary = Default::default();
        self.rtc.schedule(!self.stopped);
        self.refresh_watchdog_events();
        self.refresh_cs();
        self.rebuild_timer_routes();
        self.dma_servicing = false;
        self.adc_irq_dirty = true;
        self.adc_irq_active = false;
        self.refresh_analog_triggers();
        self.next_adc_event.set(None);
        self.adc_deadline_dirty.set(true);
        self.refresh_dma_active();
        self.dma_irq_active = 0;
        self.dma_irq_dirty = u16::MAX;
        self.tim_irq_active = 0;
        self.tim_irq_dirty = (1 << C::TIMER_COUNT) - 1;
        self.serial_irq_active = 0;
        self.serial_irq_dirty = (1 << C::USART_IRQS.len()) - 1;
        self.exti_sample_dirty = true;
        self.exti_irq_dirty = true;
        self.irq_sample_mask = IRQ_ALL;
        self.tim_events.invalidate_all();
        self.usart_events.invalidate_all();
        self.next_event.set(None);
        self.events_dirty.set(true);
    }
}

impl<C: F4Chip> mimop_cortex_m::v7m::bus::PollBus for Stm32f4Bus<C> {
    type Chip = C;
    fn peek(&self, address: u32, width: usize) -> Option<u32> {
        if self.flash_if.deadline().is_some() && address & !m::FLASH_BASE < C::FLASH_SIZE {
            return None;
        }
        self.peek(address, width)
    }
    fn repeatable_write(&self, a: u32, v: u32) -> bool {
        self.flash_if.deadline().is_some() && a == 0x40003000 && self.iwdg.inactive_reload(v)
    }
    fn next_event(&self) -> Option<Tick> {
        self.next_event()
    }

    /// Identify idempotent MMIO reads eligible for polling (RM0383 §§8.4, 9.5, 13.4, 19.6).
    #[inline]
    fn is_poll_register(&self, address: u32, width: AccessWidth) -> bool {
        self.check(address, width)
            .ok()
            .and_then(|target| poll_register::<C>(target, address, width))
            .is_some_and(|reg| match reg {
                PollRegister::Spi(i) => self.ports.spi[i].poll_status().is_some(),
                _ => true,
            })
    }

    /// Return the CPU-visible value and exclusive validity deadline for idempotent MMIO (RM0383 §§8.4, 9.5, 13.4, 19.6).
    fn poll_value(&self, address: u32, width: AccessWidth, now: Tick) -> Option<(u32, Tick)> {
        let target = self.check(address, width).ok()?;
        let (_, lanes) = access_lanes(address, width);
        let offset = address & 3;
        let deadline = match poll_register::<C>(target, address, width)? {
            PollRegister::TimSr(i) => self.tim[i].flag_deadline().ok()?,
            PollRegister::TimCnt(i) => self.tim[i].counter_deadline().ok()?,
            PollRegister::TimCr1(i) => self.tim[i].next_event(),
            PollRegister::Spi(i) => self.ports.spi[i].next_event(),
            PollRegister::Usart(i) => self.usart[i].next_event(),
            PollRegister::Dma => self.next_event(),
            PollRegister::AdcSr => self.adcs().filter_map(Adc::next_event).min(),
            PollRegister::FlashStatus => self.flash_if.deadline(),
            PollRegister::GpioIdr(i) => self.timer_output_deadline_for_port(i),
            PollRegister::Static => None,
        };
        if deadline.is_some_and(|t| t <= now) {
            return None;
        }
        let word = if !self.enabled(target) {
            0
        } else {
            match target {
                Target::Tim(i, o) => {
                    let mut timer = self.tim[i].clone();
                    timer.read(o & !3, now)
                }
                Target::Spi(i, _) => self.ports.spi[i].poll_status()?,
                Target::Usart(i, o) => {
                    let mut serial = self.usart[i].clone();
                    serial.read(o & !3, now)
                }
                Target::Gpio(i, o) => {
                    let mut gpio = self.gpio[i].clone();
                    gpio.read_lanes(o & !3, lanes)
                }
                Target::Rcc(o) => self.rcc.read(o & !3),
                Target::Pwr(o) => self.pwr.read(
                    o & !3,
                    self.rcc.read(crate::rcc::reg::CR) & crate::rcc::bit::CR_PLLON != 0,
                ),
                Target::FlashIf(o) => self.flash_if.read(o & !3),
                Target::Dma(i, o) => self.dma[i].read(o & !3),
                Target::Dac(o) => self.dac.read(o & !3),
                Target::Adc(o) => self.peek_adc(o & !3),
                _ => unreachable!(),
            }
        };
        Some((
            ((word & lanes) >> (offset * 8)),
            deadline.unwrap_or(Tick(u64::MAX)),
        ))
    }
}

impl<C: F4Chip> Stm32f4Bus<C> {
    fn check_adc_clock(&mut self) {
        let hz = self.rcc.clocks().hclk_hz;
        if hz > 72_000_000 && self.adcs().any(|adc| adc.overclocked(hz)) {
            self.attention
                .push_op_limit(("ADC clock exceeds 36 MHz".into(), format!("HCLK {hz} Hz")));
        }
    }
    fn check_flash_voltage_limits(&mut self) {
        let hclk = self.rcc.clocks().hclk_hz;
        let latency = self.flash_if.read(crate::flash_interface::reg::ACR) & 0xf;
        let limits = C::FLASH_LIMITS_HZ;
        let flash_limit = limits[(latency as usize).min(limits.len() - 1)];
        if hclk > flash_limit {
            self.attention.push_op_limit((
                "FLASH latency below HCLK requirement".into(),
                format!(
                    "HCLK {} Hz, limit {} Hz, latency {}",
                    hclk, flash_limit, latency
                ),
            ));
        }
        let pll_on = self.rcc.read(crate::rcc::reg::CR) & crate::rcc::bit::CR_PLLON != 0;
        let scale_limit = C::voltage_limit_hz(self.pwr.read(0, pll_on), pll_on);
        if hclk > scale_limit {
            self.attention.push_op_limit((
                "HCLK exceeds voltage scale limit".into(),
                format!(
                    "HCLK {} Hz, limit {} Hz, PWR_CR.VOS {:#04b}",
                    hclk,
                    scale_limit,
                    self.pwr.read(0, pll_on) >> 14 & 3
                ),
            ));
        }
    }

    pub fn has_op_limits(&self) -> bool {
        self.attention.has_op_limits()
    }
    pub fn take_op_limits(&mut self) -> Vec<(String, String)> {
        self.attention.take_op_limits()
    }

    #[cold]
    pub(crate) fn push_op_limits(&mut self, violations: Vec<(String, String)>) {
        self.attention.extend_op_limits(violations);
    }
    fn wwdg_enabled(&self) -> bool {
        const WWDGEN: u32 = 1 << 11;
        self.rcc.read(crate::rcc::reg::APB1ENR) & WWDGEN != 0
    }
    fn read_wwdg(&self, off: u32) -> u32 {
        if !self.wwdg_enabled() {
            return 0;
        }
        let mut w = self.wwdg;
        w.sync(self.now.0);
        w.read(off)
    }
    fn write_wwdg(&mut self, off: u32, v: u32, lanes: u32) {
        if !self.wwdg_enabled() {
            return;
        }

        self.sync_watchdogs(self.now);
        self.wwdg.write(off, v, lanes);
        self.refresh_watchdog_events();
    }
    pub(crate) fn debug_memory(&self, addr: u32, n: usize) -> bool {
        (0..n).all(|j| {
            addr.checked_add(j as u32).is_some_and(|a| {
                let i = (a & !0x08000000) as usize;
                i >= self.flash.len() || !self.flash_if.protected() && !self.flash_if.code_only(i)
            })
        })
    }
    pub(crate) fn debug_visible(&self) -> bool {
        if self.flash_if.level_two() {
            return false;
        }
        !self.stopped
            || (self.dbg.read(crate::dbgmcu::reg::CR) & (if self.standby() { 4 } else { 2 }) != 0)
    }
    pub(crate) fn debug_watchdogs(&mut self, at: Tick, hold: bool) {
        if self.debug_hold != hold {
            self.debug_hold = hold;
            self.schedule_can();
            self.refresh_timer_clocks();
            self.invalidate_all_tim_deadlines();
        }
        self.sync_watchdogs(at);
    }
    fn sync_watchdogs(&mut self, at: Tick) {
        const DBG_IWDG_STOP: u32 = 1 << 12;
        const DBG_WWDG_STOP: u32 = 1 << 11;
        let freeze_i =
            self.debug_hold && self.dbg.read(crate::dbgmcu::reg::APB1FZ) & DBG_IWDG_STOP != 0;
        let freeze_w = self.stopped
            || self.debug_hold && self.dbg.read(crate::dbgmcu::reg::APB1FZ) & DBG_WWDG_STOP != 0;

        let pclk = if !freeze_w && self.wwdg_enabled() {
            self.rcc.clocks().pclk1_hz
        } else {
            0
        };
        self.wwdg.clock(at.0, self.rcc.clocks().hclk_hz, pclk);

        if self.iwdg.running || self.iwdg.read(mimop_stm32_common::ip::iwdg::SR) != 0 {
            self.iwdg.clock(
                at.0,
                if freeze_i {
                    0
                } else {
                    self.rcc.clocks().hclk_hz
                },
            );
        }
        if self.iwdg.running {
            self.rcc.force_lsi();
        }
        self.auxiliary.clock_initialized = true;
        self.refresh_watchdog_events();
    }

    fn refresh_watchdog_events(&mut self) {
        self.auxiliary.watchdog = earliest(
            self.iwdg.deadline().map(Tick),
            self.wwdg.deadline().map(Tick),
        );
        self.refresh_auxiliary(IRQ_WATCHDOG);
    }

    fn refresh_auxiliary(&mut self, source: u16) {
        self.irq_sample_mask |= source;
        self.auxiliary.next = earliest(
            self.auxiliary.watchdog,
            earliest(
                self.rtc.clock.next,
                earliest(self.flash_if.deadline(), self.usb.due),
            ),
        );
        self.events_dirty.set(true);
    }

    fn write_iwdg(&mut self, off: u32, v: u32, lanes: u32) {
        self.iwdg.sync(self.now.0);
        self.iwdg.write(off, v, lanes);
        self.sync_watchdogs(self.now);
    }
    #[inline]
    pub(crate) fn attention_pending(&self) -> bool {
        self.attention.pending()
    }

    pub(crate) fn attention_mut(&mut self) -> &mut mimop::op_limits::BusAttention {
        &mut self.attention
    }

    /// Construct an erased-flash, zero-SRAM machine with optional HSE.
    pub fn new(hse_hz: Option<u32>) -> Self {
        let mut bus = Self {
            enabled_mask: 0,
            auxiliary: Default::default(),
            flash: vec![0xff; C::FLASH_SIZE as usize],
            sram: vec![0; C::SRAM_SIZE as usize],
            debug_hold: false,
            last_watchdog_reset: None,
            rtc: Default::default(),
            fmc: Default::default(),
            crc: Default::default(),
            iwdg: mimop_stm32_common::ip::iwdg::Iwdg::new(mimop_stm32_common::ip::iwdg::F4),
            can: Box::new(mimop_stm32_common::ip::bxcan::BxCan::new(
                if C::NAME == "Stm32f446" { 2 } else { 0 },
            )),
            usb: Box::new(usb::Link::new(
                mimop_stm32_common::ip::dwc2::Device::new(C::OTG_FS),
                false,
            )),
            wwdg: mimop_stm32_common::ip::wwdg::Wwdg::new(mimop_stm32_common::ip::wwdg::F4),
            rcc: F4Rcc::new(hse_hz),
            flash_if: FlashInterface::new(),
            gpio: [
                GpioPort::new(PortId::A),
                GpioPort::new(PortId::B),
                GpioPort::new(PortId::C),
                GpioPort::new(PortId::D),
                GpioPort::new(PortId::E),
                GpioPort::new(PortId::H),
            ],
            timer_routes: [[None; 16]; 6],
            timer_pin_masks: [0; 6],
            timer_channel_masks: [0; 14],
            timer_routed_mask: 0,
            capture_pin_masks: [0; 6],
            ports: Box::new(spi_i2c::SerialPorts::new::<C>()),
            usart: std::array::from_fn(|_| Usart::new()),
            pin_tx: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
            dbg: F4Dbgmcu::new(),
            syscfg: Syscfg::new(),
            exti: Exti::new(),
            stopped: false,
            pwr: F4Pwr::new(),
            timer_requests: Default::default(),
            tim: C::TIMERS.map(|id| {
                let mut t = Tim::new(id);
                if C::ZERO_RESET_RELOAD {
                    t.zero_reset_reload();
                }
                t
            }),
            dma: std::array::from_fn(|_| Dma::new()),
            dac: Default::default(),
            adc: Adc::new(),
            multi: Default::default(),
            extra_adc: vec![Adc::new(); Self::EXTRA_ADCS],
            adc_irq_dirty: true,
            adc_irq_active: false,
            analog_timers: 0,
            analog_exti: false,
            next_adc_event: std::cell::Cell::new(None),
            adc_deadline_dirty: std::cell::Cell::new(true),
            dma_servicing: false,
            dma_order: [0; 2],
            dma_irq_dirty: u16::MAX,
            dma_irq_active: 0,
            request_event: Default::default(),
            tim_events: Default::default(),
            next_event: std::cell::Cell::new(None),
            events_dirty: std::cell::Cell::new(true),
            boundary_generation: 0,
            tim_irq_dirty: (1 << C::TIMER_COUNT) - 1,
            tim_irq_active: 0,
            serial_irq_dirty: (1 << C::USART_IRQS.len()) - 1,
            serial_irq_active: 0,
            exti_sample_dirty: true,
            exti_irq_dirty: true,
            irq_sample_mask: IRQ_ALL,
            attention: Default::default(),
            now: Tick(0),
            usart_events: Default::default(),
            reset: HashSet::new(),
            pad_edges: None,
        };
        bus.rebuild_timer_routes();
        bus.refresh_rcc();
        bus
    }

    /// Load firmware bytes relative to main flash base.
    pub fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.flash[offset..offset + bytes.len()].copy_from_slice(bytes)
    }

    pub(crate) fn inherit_analog(&mut self, old: &Self) {
        self.adc.internal = old.adc.internal;
        self.adc.host = old.adc.host;
    }
    pub(crate) fn auxiliary_voltage(&self, ch: u8) -> Option<u32> {
        self.adc.internal.get(ch)
    }
    /// Rebuild MCU state while retaining already routed output and external wire inputs.
    pub(crate) fn rebuilt_for_reset(
        &mut self,
        hse_hz: Option<u32>,
        now: Tick,
        cause: mimop_stm32_common::ip::ResetCause,
    ) -> Self {
        let mut fresh = Self::new(hse_hz);
        fresh.inherit_cables(self);
        fresh.rcc.inherit(&self.rcc, cause);
        std::mem::swap(&mut fresh.dbg, &mut self.dbg);
        if self.standby() {
            fresh.pwr.standby_reset(&self.pwr);
        } else {
            fresh.sram = std::mem::take(&mut self.sram);
        }
        fresh.flash_if.reload(&self.flash_if);
        fresh.flash = std::mem::take(&mut self.flash);
        fresh.inherit_analog(self);
        fresh.set_adc_vref_mv(self.adc.vref_mv);
        fresh.pin_tx = std::mem::take(&mut self.pin_tx);
        fresh.pad_edges = self.pad_edges.take();
        for port in PortId::ALL {
            for (pin, level) in self.gpio[port.index()]
                .external_inputs()
                .into_iter()
                .enumerate()
            {
                fresh.gpio[port.index()].set_external(pin, level);
            }
        }
        for &id in &UsartId::ALL[..C::USART_IRQS.len()] {
            fresh.usart[id.index()].inherit_wire_input(&mut self.usart[id.index()]);
        }
        fresh.ports.inherit(&mut self.ports);
        fresh.refresh_links();
        fresh.refresh_cs();
        fresh.invalidate_usarts((1 << C::USART_IRQS.len()) - 1);
        fresh.set_now(now);
        self.rtc.advance(now, !self.stopped);
        fresh.rtc = std::mem::take(&mut self.rtc);
        fresh.rtc.rtc.system_reset();
        fresh.bind_rtc();
        fresh.reset_exti_sample();
        if fresh.flash_if.read(crate::flash_interface::reg::OPTCR) & 32 == 0 {
            fresh.write_iwdg(0, 0xcccc, !0);
        }
        fresh
    }

    /// Enable or disable recording of resolved GPIO pad level changes.
    pub fn set_pad_edge_recording(&mut self, enabled: bool) {
        if enabled {
            self.pad_edges.get_or_insert_with(Vec::new);
        } else {
            self.pad_edges = None;
        }
    }

    /// Drain recorded pad transitions.
    pub fn take_pad_edges(&mut self) -> Vec<PadEdge> {
        self.pad_edges
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Load SRAM bytes relative to its base.
    pub fn load_sram(&mut self, offset: usize, bytes: &[u8]) {
        self.sram[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    /// Inspect side-effect-free memory.
    pub fn peek(&self, address: u32, width: usize) -> Option<u32> {
        let (bytes, offset) = match Self::decode_memory(address)? {
            Target::Flash(i) => (&self.flash, i),
            Target::Sram(i) => (&self.sram, i),
            _ => unreachable!(),
        };
        (width <= 4 && offset.checked_add(width)? <= bytes.len())
            .then(|| read_bytes(bytes, offset, width))
    }

    const EXTRA_ADCS: usize = C::EXTRA_ADCS;

    fn adcs(&self) -> impl Iterator<Item = &Adc> {
        std::iter::once(&self.adc).chain(&self.extra_adc)
    }

    fn adc_register(offset: u32) -> (usize, u32) {
        if Self::EXTRA_ADCS != 0 && offset < 0x300 {
            ((offset >> 8) as usize, offset & 0xfc)
        } else {
            (0, offset & !3)
        }
    }

    fn converter(&mut self, i: usize) -> &mut Adc {
        if i == 0 {
            &mut self.adc
        } else {
            &mut self.extra_adc[i - 1]
        }
    }

    fn peek_adc(&self, offset: u32) -> u32 {
        if offset == crate::adc::reg::CDR {
            return self.multi.peek();
        }
        if offset == crate::adc::reg::CSR {
            return self
                .adcs()
                .enumerate()
                .fold(0, |v, (i, a)| v | (a.peek(0) << (8 * i)));
        }
        let (i, reg) = Self::adc_register(offset);
        self.adcs().nth(i).unwrap().peek(reg)
    }

    /// How many converters share the common data register.
    fn multi_adcs(&self) -> usize {
        if Self::EXTRA_ADCS == 0 {
            return 0;
        }
        crate::adc::multi::Multi::concerned(self.adc.peek(crate::adc::reg::CCR))
    }

    /// How many converters ignore regular triggers because one of them lost a result of the
    /// common DMA (RM0390 §13.9).
    fn multi_overrun(&self) -> usize {
        let count = self.multi_adcs();
        let lost = count != 0
            && self.adc.peek(crate::adc::reg::CCR) & 0xc000 != 0
            && self
                .adcs()
                .take(count)
                .any(|a| a.peek(crate::adc::reg::SR) & crate::adc::bit::OVR != 0);
        if lost { count } else { 0 }
    }

    fn advance_adcs(&mut self, tick: Tick) {
        let host = self.adc.host;
        let vref = self.adc.vref_mv;
        let internal = self.adc.internal;
        let ccr = self.adc.peek(crate::adc::reg::CCR);
        let concerned = self.multi_adcs();
        let overrun = self.multi_overrun() != 0;
        if overrun {
            self.multi.unpair();
        }
        let mut lost = None;
        for (i, adc) in std::iter::once(&mut self.adc)
            .chain(&mut self.extra_adc)
            .enumerate()
        {
            let collects = i < concerned && !overrun && adc.regular_due(tick);
            adc.advance(
                tick,
                |ch| match (i, ch) {
                    // ADC3 PF3..10 are not bonded on the RE package.
                    (2, 4..=9 | 14..=15) | (1.., 16..) => 0,
                    // RM0383 §11.10–11.11: VBATE takes priority over temperature.
                    (0, 18) if ccr & (1 << 22) != 0 => internal.battery.unwrap_or(3300) / 4,
                    (0, 17) if ccr & (1 << 23) != 0 => internal.reference.unwrap_or(1210),
                    (0, 18) if ccr & (1 << 23) != 0 => internal.temperature.unwrap_or(760),
                    (_, 16..) => 0,
                    (_, ch) => {
                        let ch = usize::from(ch);
                        if Self::EXTRA_ADCS != 0
                            && (4..=5).contains(&ch)
                            && let Some(mv) = self.dac.voltage(ch - 4, false, vref)
                        {
                            return mv;
                        }
                        if let Some(mv) = host[ch] {
                            return mv;
                        }
                        let (port, pin) = if ch < 8 {
                            (PortId::A, ch)
                        } else if ch < 10 {
                            (PortId::B, ch - 8)
                        } else {
                            (PortId::C, ch - 10)
                        };
                        let gpio = &self.gpio[port.index()];
                        match gpio.drive()[pin] {
                            PinDrive::High | PinDrive::PullUp => vref,
                            PinDrive::Low => 0,
                            _ => {
                                if gpio.external_inputs()[pin] == Some(true) {
                                    vref
                                } else {
                                    0
                                }
                            }
                        }
                    }
                },
                |_| {},
            );
            if collects && self.multi.collect(ccr, adc.peek(crate::adc::reg::DR)) {
                lost = Some(i);
            }
        }
        if let Some(lost) = lost {
            for (i, adc) in std::iter::once(&mut self.adc)
                .chain(&mut self.extra_adc)
                .take(concerned)
                .enumerate()
            {
                adc.overrun(i == lost);
            }
        }
    }
    fn propagate_adc(&mut self) {
        if Self::EXTRA_ADCS != 0 {
            self.multi
                .propagate(&mut self.adc, &mut self.extra_adc, self.now);
        }
    }

    fn refresh_analog_triggers(&mut self) {
        let mask = self
            .adcs()
            .flat_map(|a| [a.trigger(), a.injected_trigger()])
            .flatten()
            .filter_map(|s| s.timer().map(|(i, _)| i))
            .chain(self.dac.timers())
            .fold(0u16, |mask, i| mask | (1 << i));
        self.tim_events.invalidate(mask ^ self.analog_timers);
        self.analog_timers = mask;
        let exti = self.adcs().any(|a| {
            a.watches_exti15()
                || a.trigger() == Some(mimop_stm32_common::ip::tim::trgo::Source::Exti11)
        });
        self.analog_exti = exti
            || Self::EXTRA_ADCS != 0
                && self
                    .dac
                    .watches(mimop_stm32_common::ip::dac::Trigger::Exti9);
    }
    fn adc_timers(&self, index: usize) -> impl Iterator<Item = Option<usize>> + '_ {
        self.adcs()
            .flat_map(|a| [a.trigger(), a.injected_trigger()])
            .flatten()
            .filter_map(move |src| {
                let (i, ch) = src.timer()?;
                (i == index).then_some(ch)
            })
            .chain(self.dac.timers().filter(move |&i| i == index).map(|_| None))
    }
    fn adc_timer_edges(&mut self, i: usize, e: mimop_stm32_common::ip::tim::trgo::Edges) {
        let mut changed = false;
        if e.trgo() & 1 != 0 && self.dac.timers().any(|j| j == i) {
            self.tim_irq_dirty |= 256;
            self.irq_sample_mask |= IRQ_TIM;
            if let Err(reason) = self.dac.signal(
                mimop_stm32_common::ip::dac::Trigger::Timer(i),
                self.now,
                self.rcc.clocks().apb1_div,
            ) {
                self.attention.set_unsupported(reason.into());
            }
            changed = true;
        }
        let locked = self.multi_overrun();
        for (n, adc) in std::iter::once(&mut self.adc)
            .chain(&mut self.extra_adc)
            .enumerate()
        {
            changed |= n >= locked
                && adc
                    .trigger()
                    .is_some_and(|src| adc.external(src.edges(i, e), self.now));
            changed |= adc
                .injected_trigger()
                .is_some_and(|src| adc.inject_edge(src.edges(i, e), self.now));
        }
        if changed {
            self.propagate_adc();
            self.invalidate_adc_deadline();
        }
    }
    fn invalidate_adc_deadline(&mut self) {
        self.bump_boundary_generation();
        self.adc_deadline_dirty.set(true);
        self.events_dirty.set(true);
        self.adc_irq_dirty = true;
        self.irq_sample_mask |= IRQ_ADC;
    }

    fn sync_adc_before_pad_change(&mut self) {
        if self.adcs().all(|a| a.next_event().is_none()) {
            return;
        }
        self.set_now(self.now);
        self.advance_adcs(self.now);
    }

    fn invalidate_usarts(&mut self, mask: u8) {
        self.bump_boundary_generation();
        self.usart_events.invalidate(mask.into());
        self.events_dirty.set(true);
        self.serial_irq_dirty |= mask;
        self.irq_sample_mask |= IRQ_SERIAL;
    }

    fn invalidate_tim_deadline(&mut self, index: usize) {
        self.bump_boundary_generation();
        self.tim_events.invalidate(1 << index);
        self.events_dirty.set(true);
        // TIM1 shares its first three vectors with TIM9 through TIM11.
        self.tim_irq_dirty |= [
            15, 16, 32, 64, 128, 1, 2, 4, 256, 512, 0x3c00, 1024, 2048, 4096,
        ][index];
        self.irq_sample_mask |= IRQ_TIM;
    }

    fn invalidate_all_tim_deadlines(&mut self) {
        self.bump_boundary_generation();
        self.tim_events.invalidate_all();
        self.events_dirty.set(true);
        self.tim_irq_dirty = (1 << C::TIMER_COUNT) - 1;
        self.irq_sample_mask |= IRQ_TIM;
    }

    /// Changes made by a peripheral read that require instruction-boundary work.
    pub(crate) fn boundary_generation(&self) -> u64 {
        self.boundary_generation
    }

    fn bump_boundary_generation(&mut self) {
        self.boundary_generation = self.boundary_generation.wrapping_add(1);
    }

    #[cold]
    fn refresh_event_cache(&self) -> Option<Tick> {
        if self.stopped {
            let due =
                mimop_stm32_common::power::deadline(self.rtc.clock.next, self.iwdg.deadline());
            self.next_event.set(due);
            self.events_dirty.set(false);
            return due;
        }
        self.usart_events.refresh(|i| self.usart[i].next_event());
        if self.tim_events.refresh(|index| {
            if index >= C::TIMER_COUNT {
                return None;
            }
            let trigger = if self.analog_timers & (1 << index) == 0 {
                None
            } else {
                self.adc_timers(index)
                    .filter_map(|ch| self.tim[index].trigger_deadline(ch))
                    .min()
            };
            let irq = self
                .timer_requests
                .next_event(index, &self.tim[index])
                .into_iter()
                .chain(trigger)
                .min();
            let mask = self.timer_channel_masks[index];
            let output = if mask == 0 {
                None
            } else {
                let routed = std::array::from_fn(|ch| mask & (1 << ch) != 0);
                self.tim[index]
                    .output_deadline(&routed)
                    .or_else(|| self.tim[index].auto_enable_deadline())
            };
            earliest(irq, output)
        }) {
            self.request_event
                .set(self.timer_requests.deadline(self.now));
        }
        if self.adc_deadline_dirty.replace(false) {
            let next = self
                .adcs()
                .filter_map(|adc| {
                    let sample = adc.pending_sample().and_then(|(ch, tick)| {
                        let (port, pin) = match ch {
                            0..=7 => (PortId::A, ch as usize),
                            8..=9 => (PortId::B, (ch - 8) as usize),
                            10..=15 => (PortId::C, (ch - 10) as usize),
                            _ => return None,
                        };
                        self.timer_routes[port.index()][pin].map(|_| tick)
                    });
                    sample.or_else(|| adc.next_event())
                })
                .min();
            self.next_adc_event.set(if Self::EXTRA_ADCS == 0 {
                next
            } else {
                earliest(next, self.dac.deadline())
            });
        }
        let next = earliest(
            earliest(
                earliest(self.usart_events.next(), self.ports.deadlines.next()),
                earliest(
                    earliest(self.tim_events.next(), self.request_event.get()),
                    self.timer_requests.clock_deadline(),
                ),
            ),
            earliest(
                self.next_adc_event.get(),
                earliest(self.auxiliary.next, self.can_deadline()),
            ),
        );
        self.next_event.set(next);
        self.events_dirty.set(false);
        next
    }

    /// Advance HCLK time and service due peripheral events.
    pub fn set_now(&mut self, now: Tick) {
        let deadline = self.next_event();
        self.set_now_with_deadline(now, deadline);
    }

    pub(crate) fn set_now_with_deadline(&mut self, now: Tick, deadline: Option<Tick>) -> bool {
        if now < self.now {
            return false;
        }
        self.now = now;
        let deadline = if self.events_dirty.get() {
            self.next_event()
        } else {
            deadline
        };
        let due = deadline.is_some_and(|event| now >= event);
        if due {
            self.service_due_events(now);
        }
        due
    }

    fn service_auxiliary(&mut self, due: Tick) -> bool {
        let mut sof = false;
        // Establish the serialized clock phase even before the first RCC write.
        if !self.auxiliary.clock_initialized || self.auxiliary.watchdog == Some(due) {
            self.sync_watchdogs(due);
        }
        if self.rtc.clock.next == Some(due) {
            self.sync_rtc();
        }
        if self.can_deadline() == Some(due) {
            self.can.service(due.0);
            self.can_changed();
        }
        if self.usb.due == Some(due) {
            sof = self.usb.step_with_sof();
            self.schedule_usb();
        }
        if self.flash_if.deadline() == Some(due) {
            self.flash_if.complete(&mut self.flash);
            self.service_dma();
            self.refresh_auxiliary(IRQ_FLASH);
        }
        sof
    }

    #[cold]
    fn service_due_events(&mut self, now: Tick) {
        let mut serial_serviced = 0;
        let mut timer_serviced = false;
        while let Some(due) = self.next_event().filter(|due| *due <= now) {
            self.now = due;
            let sof = (!self.auxiliary.clock_initialized
                || self.auxiliary.next == Some(due)
                || self.can_deadline() == Some(due))
                && self.service_auxiliary(due);
            // At one tick, timer outputs and EXTI settle first, serial I/O and DMA
            // follow, then ADC samples or completes. The ADC latches the pad
            // at the end of SMP, so a simultaneous timer edge is visible.
            let mut due_mask = 0u16;
            if self.tim_events.next() == Some(due) {
                due_mask = self.tim_events.due_mask();
                for index in mimop_stm32_common::boundary::indices(due_mask.into()) {
                    if self.analog_timers & (1 << index) != 0 {
                        let (_, edges) =
                            self.timer_requests
                                .sync_edges(index, &mut self.tim[index], due);
                        self.adc_timer_edges(index, edges);
                    } else {
                        self.timer_requests.sync(index, &mut self.tim[index], due);
                    }
                    self.invalidate_tim_deadline(index);
                }
                if self.timer_requests.propagate(&mut self.tim, due) {
                    self.invalidate_all_tim_deadlines();
                    due_mask = u16::MAX;
                }
                timer_serviced = true;
            }
            if self.timer_requests.clock_deadline() == Some(due) {
                let driven = self.timer_requests.sync_clocks(&mut self.tim, due);
                self.signals_driven(driven);
                self.events_dirty.set(true);
                due_mask |= driven.timers;
                timer_serviced = true;
            }
            if sof && self.timer_requests.usb_sof(&mut self.tim, due) {
                self.invalidate_all_tim_deadlines();
                due_mask = u16::MAX;
                timer_serviced = true;
            }
            // Complete frames before same-tick PWM changes CS. DMA still observes settled pads.
            let ports_due = self.ports.sync(due, self.enabled_mask, &mut self.gpio);
            if ports_due {
                self.invalidate_ports();
            }
            if due_mask & self.timer_routed_mask != 0 {
                let full_sample_pending = self.exti_sample_dirty;
                let changed_ports = self.refresh_timer_outputs(due, due_mask);
                if full_sample_pending {
                    self.sample_exti();
                } else {
                    self.sample_exti_ports(changed_ports);
                }
            }
            if self.usart_events.next() == Some(due) {
                let mut serviced = 0;
                for (i, usart) in self.usart.iter_mut().enumerate() {
                    if self.usart_events.at(i) == Some(due) {
                        usart.sync(due);
                        serviced |= 1 << i;
                    }
                }
                serial_serviced |= serviced;
                if self
                    .usart
                    .iter()
                    .any(|u| u.rts_high().is_some() || u.clock_level().is_some())
                {
                    self.serial_outputs();
                }
                self.route_completed_tx();
                self.invalidate_usarts(serviced);
                self.service_dma();
            } else if ports_due {
                self.service_dma();
            }
            if self.timer_requests.pending() {
                self.service_dma();
            }
            if self.next_adc_event.get() == Some(due) {
                if Self::EXTRA_ADCS != 0 && self.dac.deadline() == Some(due) {
                    if due.0 > 0 {
                        self.advance_adcs(Tick(due.0 - 1));
                    }
                    self.dac.sync(due);
                }
                self.advance_adcs(due);
                self.invalidate_adc_deadline();
                self.service_dma();
            }
        }
        self.now = now;
        if timer_serviced && self.timer_routed_mask == 0 {
            for index in 0..C::TIMER_COUNT {
                if self.tim[index].sync(now) {
                    self.invalidate_tim_deadline(index);
                }
            }
        }
        if serial_serviced != 0 {
            for (i, usart) in self.usart.iter_mut().enumerate() {
                if serial_serviced & (1 << i) != 0 {
                    usart.sync(now);
                }
            }
        }
        self.next_event();
    }
    pub(crate) fn standby(&self) -> bool {
        self.stopped && self.pwr.read(0, false) & 2 != 0
    }
    pub(crate) fn low_power_reset(&self) -> bool {
        self.flash_if.active_options() & (64 << u32::from(self.pwr.read(0, false) & 2 != 0)) == 0
    }
    pub(crate) fn enter_stop(&mut self) -> Result<(), String> {
        if self.flash_if.deadline().is_some() {
            return Err(format!("{} SLEEPDEEP during FLASH_SR.BSY", C::NAME));
        }
        if self.ports.deadlines.next().is_some() || self.usb.due.is_some() {
            return Err(format!(
                "{} SLEEPDEEP with active SPI/I2C or USB transfer",
                C::NAME
            ));
        }
        self.canonicalize_state();
        self.sync_adc_before_pad_change();
        for t in &mut self.tim {
            t.sync(self.now);
        }
        self.sync_rtc();
        self.stopped = true;
        self.bind_rtc();
        self.sync_watchdogs(self.now);
        Ok(())
    }
    pub(crate) fn advance_stop(&mut self, now: Tick) -> bool {
        let dt = now.0 - self.now.0;
        self.now = now;
        for u in &mut self.usart {
            u.skip_gated_interval(now);
        }
        for t in &mut self.tim {
            t.resume_clock(now);
        }
        self.timer_requests.skip_clocks(now);
        self.dac.freeze(dt);
        self.adc.freeze(dt);
        for adc in &mut self.extra_adc {
            adc.freeze(dt);
        }
        if self.rtc.clock.next.is_some_and(|t| t <= now) {
            self.sync_rtc();
        }
        if self.rtc_lines() != 0 {
            self.pwr.wake();
        }
        if self.iwdg.deadline().is_some_and(|t| t <= now.0) {
            self.sync_watchdogs(now);
        }
        self.pwr.read(4, false) & 1 != 0
    }
    pub(crate) fn resume_stop(&mut self) {
        self.sync_rtc();
        self.stopped = false;
        self.rcc.wake();
        self.bind_rtc();
        self.sync_watchdogs(self.now);
        self.invalidate_all_tim_deadlines();
        self.usart_events.invalidate_all();
        self.invalidate_adc_deadline();
        self.refresh_rcc();
        self.route_rtc_wakeup();
    }
    pub(crate) fn now(&self) -> Tick {
        self.now
    }

    fn route_completed_tx(&mut self) {
        for &id in &UsartId::ALL[..C::USART_IRQS.len()] {
            if !self.usart[id.index()].has_tx() {
                continue;
            }
            for frame in self.usart[id.index()].take_tx() {
                // A frame without a routed output pad never left the chip.
                for port in PortId::ALL {
                    for pin in 0..16 {
                        if self.routed(port, pin, crate::af::Signal::Tx) == Some(id) {
                            self.pin_tx[port.index()][pin].push(frame);
                        }
                    }
                }
            }
        }
    }

    /// Drain frames observed on one routed output pad.
    pub fn take_tx_on_pin(&mut self, port: PortId, pin: usize) -> Vec<crate::usart::TxFrame> {
        if pin >= 16 {
            return Vec::new();
        }
        std::mem::take(&mut self.pin_tx[port.index()][pin])
    }

    /// Inject an immediate byte only through a configured USART RX pad.
    pub fn inject_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, now: Tick) -> bool {
        let Some(id) = self.routed_rx(port, pin) else {
            return false;
        };
        if self.stopped {
            return true;
        }

        self.usart[id.index()].inject_rx(data, now);
        self.invalidate_usarts(1 << id.index());
        self.service_dma();
        true
    }

    /// Inject a frame only through a configured USART RX alternate function.
    pub fn push_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, at: Tick) -> bool {
        let Some(id) = self.routed_rx(port, pin) else {
            return false;
        };
        let accepted = self.usart[id.index()].push_rx(data, at);
        self.invalidate_usarts(1 << id.index());
        self.service_dma();
        accepted
    }

    pub fn push_rx_error_on_pin(
        &mut self,
        port: PortId,
        pin: usize,
        data: u16,
        error: mimop::fault::UartLineError,
        at: Tick,
    ) -> bool {
        let Some(id) = self.routed_rx(port, pin) else {
            return false;
        };
        let accepted = self.usart[id.index()].push_rx_error(data, error, at);
        self.invalidate_usarts(1 << id.index());
        self.service_dma();
        accepted
    }

    pub(crate) fn serial_output(&self, port: PortId, pin: usize) -> Option<bool> {
        use PortId::{A, B};
        use UsartId::*;
        if let Some(id) = self.routed(port, pin, crate::af::Signal::Tx) {
            return self.usart(id).tx_pad_at(self.now);
        }
        let id = match (port, pin, Self::pad_af(self.gpio(port), pin)?) {
            (A, 8, 7) => One,
            (A, 4, 7) => Two,
            (PortId::C, 8, 8) => Six,
            (B | PortId::C, 12, 7) if C::USART_IRQS.len() > 3 => Three,
            _ => return None,
        };
        self.usart(id).clock_level()
    }
    fn routed_rx(&self, port: PortId, pin: usize) -> Option<UsartId> {
        self.routed(port, pin, crate::af::Signal::Rx)
            .filter(|id| !self.usart(*id).single_wire())
            .or_else(|| {
                self.routed(port, pin, crate::af::Signal::Tx)
                    .filter(|id| self.usart(*id).single_wire())
            })
    }
    fn routed(&self, port: PortId, pin: usize, signal: crate::af::Signal) -> Option<UsartId> {
        C::usart_at(port, pin, signal, Self::pad_af(self.gpio(port), pin)?)
    }

    fn pad_af(gpio: &GpioPort, pin: usize) -> Option<u32> {
        use crate::gpio::reg::*;
        if gpio.config(MODER) >> (pin * 2) & 3 != 2 {
            return None;
        }
        let offset = if pin < 8 { AFRL } else { AFRH };
        Some(gpio.config(offset) >> ((pin % 8) * 4) & 15)
    }

    fn routed_timer(&self, port: PortId, pin: usize) -> Option<(TimId, usize)> {
        C::timer_route(port, pin, Self::pad_af(&self.gpio[port.index()], pin)?)
    }

    fn rebuild_timer_routes(&mut self) {
        let previous_routes = self.timer_routes;
        self.timer_routes = [[None; 16]; 6];
        self.timer_pin_masks = [0; 6];
        self.timer_channel_masks = [0; 14];
        self.timer_routed_mask = 0;
        for port in PortId::ALL {
            let i = port.index();
            for pin in 0..16 {
                if let Some((id, channel)) = self.routed_timer(port, pin) {
                    self.timer_routes[i][pin] = Some((id.index(), channel));
                    self.timer_pin_masks[i] |= 1 << pin;
                    self.timer_channel_masks[id.index()] |= 1 << (channel % 4);
                    self.timer_routed_mask |= 1 << id.index();
                }
            }
        }
        self.rebuild_capture_routes(previous_routes);
        // Routing changes whether an ADC sample needs its own deadline.
        self.adc_deadline_dirty.set(true);
        self.events_dirty.set(true);
    }

    fn rebuild_capture_routes(&mut self, previous_routes: [[Option<(usize, usize)>; 16]; 6]) {
        let previous_masks = self.capture_pin_masks;
        self.capture_pin_masks = [0; 6];
        for port in PortId::ALL {
            let index = port.index();
            for pin in 0..16 {
                if let Some((timer, source)) = self.timer_routes[index][pin]
                    && self.tim[timer].uses_input(source)
                {
                    self.capture_pin_masks[index] |= 1 << pin;
                }
            }
            let capture_pins = self.capture_pin_masks[index];
            if capture_pins != 0 {
                let levels = self.gpio[index].pad_levels();
                for pin in 0..16 {
                    if capture_pins & (1 << pin) != 0
                        && (previous_masks[index] & (1 << pin) == 0
                            || previous_routes[index][pin] != self.timer_routes[index][pin])
                        && let Some((timer, source)) = self.timer_routes[index][pin]
                    {
                        // A new timer input must start at the pad's current level.
                        self.tim[timer].prime_input(source, levels & (1 << pin) != 0);
                    }
                }
            }
        }
    }

    fn drive_signals(&mut self, mask: u32, levels: u32) {
        // A stopped timer sees the level when its clock returns.
        if self.stopped {
            return;
        }
        let driven = self
            .timer_requests
            .drive(&mut self.tim, mask, levels, self.now);
        if driven.timers != 0 {
            self.signals_driven(driven);
            self.refresh_timer_outputs(self.now, driven.timers);
        }
    }
    fn signals_driven(&mut self, driven: signal::Driven) {
        for i in mimop_stm32_common::boundary::indices(driven.timers.into()) {
            self.adc_timer_edges(i, self.tim[i].capture_edges(driven.captured[i]));
            self.invalidate_tim_deadline(i);
        }
    }
    fn bind_signal_clocks(&mut self) {
        let rcc = &self.rcc;
        self.timer_requests
            .bind_clocks(rcc.clocks().hclk_hz, self.now, |signal| {
                rcc.measured_hz(signal)
            });
        self.events_dirty.set(true);
    }
    fn route_rtc_wakeup(&mut self) {
        let wakeup = self.rtc.rtc.interrupts()[2];
        self.drive_signals(signal::RTC_WAKEUP, u32::from(wakeup) * signal::RTC_WAKEUP);
    }
    fn timer_aux(&mut self) {
        if !self.timer_requests.auxiliary_inputs() {
            return;
        }
        for (port, pin, af, id, signal) in [
            (PortId::A, 0, 3, TimId::Eight, 0),
            (PortId::A, 6, 3, TimId::Eight, 1),
            (PortId::A, 12, 1, TimId::One, 0),
            (PortId::A, 6, 1, TimId::One, 1),
            (PortId::B, 12, 1, TimId::One, 1),
            (PortId::A, 0, 1, TimId::Two, 0),
            (PortId::A, 15, 1, TimId::Two, 0),
            (PortId::A, 5, 1, TimId::Two, 0),
            (PortId::B, 8, 1, TimId::Two446, 0),
            (PortId::D, 2, 2, TimId::Three, 0),
        ] {
            let index = port.index();
            let i = id.index();
            if id == TimId::Two446 && C::TIMERS[i] != id {
                continue;
            }
            if self.tim[i].uses_aux(signal) && Self::pad_af(&self.gpio[index], pin) == Some(af) {
                let high = self.gpio[index].pad_levels() & (1 << pin) != 0;
                if self
                    .timer_requests
                    .auxiliary(i, &mut self.tim[i], signal, high, self.now)
                {
                    self.invalidate_tim_deadline(i);
                    self.refresh_timer_outputs(self.now, 1 << i);
                }
            }
        }
    }
    fn sample_capture_port(&mut self, index: usize) {
        self.timer_aux();
        let mask = self.capture_pin_masks[index];
        if mask == 0 && !self.timer_requests.linked() {
            return;
        }
        let levels = self.gpio[index].pad_levels();
        for pin in 0..16 {
            if mask & (1 << pin) == 0 {
                continue;
            }
            if let Some((timer, source)) = self.timer_routes[index][pin]
                && let captured = self.timer_requests.capture(
                    timer,
                    &mut self.tim[timer],
                    source,
                    levels & (1 << pin) != 0,
                    self.now,
                )
            {
                self.adc_timer_edges(timer, self.tim[timer].capture_edges(captured));
                self.invalidate_tim_deadline(timer);
            }
        }
        if self.timer_requests.propagate(&mut self.tim, self.now) {
            self.invalidate_all_tim_deadlines();
            self.refresh_timer_outputs(self.now, u16::MAX);
        }
    }

    fn timer_output_deadline_for_port(&self, index: usize) -> Option<Tick> {
        let mut masks = [0u8; 14];
        for route in self.timer_routes[index].iter().flatten() {
            masks[route.0] |= 1 << (route.1 % 4);
        }
        masks
            .iter()
            .enumerate()
            .filter_map(|(i, &mask)| {
                if mask == 0 {
                    return None;
                }
                let routed = std::array::from_fn(|ch| mask & (1 << ch) != 0);
                self.tim[i]
                    .output_deadline(&routed)
                    .or_else(|| self.tim[i].auto_enable_deadline())
            })
            .min()
    }

    fn pad_snapshot(&self, index: usize) -> PadSnapshot {
        let gpio = &self.gpio[index];
        PadSnapshot {
            cs: (self.ports.cs[index] != 0).then(|| gpio.cs_levels()),
            edges: self
                .pad_edges
                .as_ref()
                .map(|_| (gpio.pad_levels(), gpio.drive())),
        }
    }

    fn record_pad_edges(&mut self, index: usize, before: PadSnapshot, tick: Tick) {
        if let Some(old) = before.cs {
            let levels = self.gpio[index].cs_levels();
            self.ports.update_cs(index, old ^ levels, levels);
        }
        let Some((old_levels, old_drive)) = before.edges else {
            return;
        };
        let new_levels = self.gpio[index].pad_levels();
        let new_drive = self.gpio[index].drive();
        if let Some(edges) = &mut self.pad_edges {
            for pin in 0..16 {
                if (old_levels ^ new_levels) & (1 << pin) != 0
                    && (matches!(old_drive[pin], PinDrive::Low | PinDrive::High)
                        || matches!(new_drive[pin], PinDrive::Low | PinDrive::High))
                {
                    edges.push(PadEdge {
                        tick,
                        port: PortId::ALL[index],
                        pin: pin as u8,
                        level: new_levels & (1 << pin) != 0,
                    });
                }
            }
        }
    }

    fn refresh_timer_outputs(&mut self, tick: Tick, timers: u16) -> u8 {
        let mut changed_ports = 0u8;
        for port in PortId::ALL {
            let i = port.index();
            let mut pins = self.timer_pin_masks[i];
            let mut previous = None;
            while pins != 0 {
                let pin = pins.trailing_zeros() as usize;
                pins &= pins - 1;
                let Some((timer, ch)) = self.timer_routes[i][pin] else {
                    continue;
                };
                if timers & (1 << timer) == 0 {
                    continue;
                }
                previous.get_or_insert_with(|| self.pad_snapshot(i));
                let level = self.tim[timer].output(ch).or_else(|| {
                    self.routed(port, pin, crate::af::Signal::Tx)
                        .is_some_and(|id| self.usart[id.index()].tx_enabled())
                        .then_some(true)
                });
                self.gpio[i].set_af_output(pin, level);
            }
            let Some(before) = previous else { continue };
            changed_ports |= 1 << i;
            self.record_pad_edges(i, before, tick);
        }
        self.exti_sample_dirty |= changed_ports != 0;
        changed_ports
    }

    fn sample_cts(&mut self) {
        for (i, pins, af) in [
            (0, &[(0, 11)][..], 7),
            (1, &[(0, 0), (3, 3)][..], 7),
            (3, &[(1, 13)][..], 7),
            (4, &[(1, 0)][..], 8),
            (5, &[(2, 9)][..], 7),
        ] {
            if i >= C::USART_IRQS.len() {
                continue;
            }
            let high = pins.iter().any(|&(p, n)| {
                Self::pad_af(&self.gpio[p], n) == Some(af)
                    && self.gpio[p].pad_levels() & (1 << n) != 0
            });
            if self.usart[i].sample_cts(high, self.now) {
                self.invalidate_usarts(1 << i);
            }
        }
    }
    fn serial_outputs(&mut self) {
        for (i, p, n, af, ck) in [
            (0, 0, 12, 7, false),
            (1, 0, 1, 7, false),
            (1, 3, 4, 7, false),
            (0, 0, 8, 7, true),
            (1, 0, 4, 7, true),
            (1, 3, 7, 7, true),
            (2, 2, 8, 8, true),
            (3, 1, 12, 7, true),
            (3, 2, 12, 7, true),
            (3, 1, 14, 7, false),
            (4, 0, 15, 8, false),
            (5, 2, 8, 7, false),
        ] {
            if i < C::USART_IRQS.len() && Self::pad_af(&self.gpio[p], n) == Some(af) {
                let u = &self.usart[i];
                self.gpio[p].set_af_output(n, if ck { u.clock_level() } else { u.rts_high() });
            }
        }
    }
    fn refresh_af_outputs(&mut self) {
        self.exti_sample_dirty = true;
        for port in PortId::ALL {
            let mode = self.gpio[port.index()].config(crate::gpio::reg::MODER);
            let mut alternate = (mode >> 1) & !mode & 0x55555555;
            while alternate != 0 {
                let pin = alternate.trailing_zeros() as usize / 2;
                alternate &= alternate - 1;
                let enabled = self
                    .routed(port, pin, crate::af::Signal::Tx)
                    .is_some_and(|id| self.usart[id.index()].tx_enabled());
                let timer = self
                    .routed_timer(port, pin)
                    .and_then(|(id, ch)| self.tim[id.index()].output(ch));
                self.gpio[port.index()].set_af_output(pin, timer.or(enabled.then_some(true)));
            }
        }
        self.sample_cts();
        self.serial_outputs();
    }

    pub fn analog_output_millivolts(&self, pin: u8) -> Option<u32> {
        match pin {
            4 | 5 => self
                .dac
                .voltage(usize::from(pin - 4), false, self.adc.vref_mv),
            _ => None,
        }
    }
    pub fn set_analog_input(&mut self, channel: u8, millivolts: Option<u32>) {
        if channel >= 16 {
            self.sync_adc_before_pad_change();
            self.adc.internal.set(channel, millivolts);
            return;
        }
        self.sync_adc_before_pad_change();
        self.adc.host[channel as usize] = millivolts.map(|mv| mv.min(self.adc.vref_mv));
    }

    /// Configure VDDA/VREF+ for the SoC ADC voltage model.
    pub fn set_adc_vref_mv(&mut self, millivolts: u32) {
        if millivolts == 0 {
            return;
        }
        self.sync_adc_before_pad_change();
        self.adc.vref_mv = millivolts;
        for adc in &mut self.extra_adc {
            adc.vref_mv = millivolts;
        }
        for value in self.adc.host.iter_mut().flatten() {
            *value = (*value).min(millivolts);
        }
    }

    /// Inspect ADC1 without MMIO side effects.
    pub fn adc(&self) -> &Adc {
        &self.adc
    }

    pub(crate) fn sample_adc_irq(&mut self) -> bool {
        if self.adc_irq_dirty {
            self.adc_irq_dirty = false;
            let active =
                self.adc.irq() || Self::EXTRA_ADCS != 0 && self.extra_adc.iter().any(Adc::irq);
            self.adc_irq_active = active;
        }
        self.adc_irq_active
    }

    /// Sources requiring NVIC sampling, including lines that remain asserted.
    pub(crate) fn irq_sample_mask(&self) -> u16 {
        self.irq_sample_mask
    }

    /// Re-arm asserted lines after the cold sampling path refreshes dirty state.
    pub(crate) fn finish_irq_sample(&mut self, mask: u16) {
        self.irq_sample_mask = mask;
    }

    /// First pending peripheral event.
    #[inline]
    pub fn next_event(&self) -> Option<Tick> {
        if self.events_dirty.get() {
            return self.refresh_event_cache();
        }
        self.next_event.get()
    }

    pub(crate) fn next_event_if_dirty(&self, previous: Option<Tick>) -> Option<Tick> {
        if self.events_dirty.get() {
            return self.next_event();
        }
        previous
    }
    /// Return the stored state of a timer instance.
    pub fn tim(&self, id: TimId) -> &Tim {
        &self.tim[id.index()]
    }
    /// Inspect a DMA controller.
    pub fn dma(&self, index: usize) -> &Dma {
        &self.dma[index]
    }
    /// Mutate DMA state and refresh its IRQ output at the next boundary.
    pub fn dma_mut(&mut self, index: usize) -> DmaGuard<'_, C> {
        DmaGuard { bus: self, index }
    }
    /// Return a clock-gated DMA stream IRQ level for NVIC sampling (RM0383 §9.3.16).
    pub fn dma_irq(&self, index: usize, stream: usize) -> bool {
        self.enabled(Target::Dma(index, 0)) && self.dma[index].irq(stream)
    }
    /// Return a timer snapshot advanced to the given tick.
    pub fn tim_at(&self, id: TimId, now: Tick) -> Tim {
        let mut tim = self.tim[id.index()].clone();
        tim.sync(now);
        tim
    }
    /// Return the power control registers.
    pub fn pwr(&self) -> &F4Pwr<C> {
        &self.pwr
    }
    pub(crate) fn sample_irq_group(&mut self, source: u16, set: impl FnMut(usize, bool)) -> bool {
        const TIM: [usize; 14] = [24, 25, 26, 27, 28, 29, 30, 50, 54, 55, 43, 44, 45, 46];
        match source {
            IRQ_TIM => {
                self.tim_irq_active = sample_lines(
                    &TIM,
                    std::mem::take(&mut self.tim_irq_dirty),
                    self.tim_irq_active,
                    |i| self.tim_irq(TIM[i]),
                    set,
                );
                self.tim_irq_active != 0
            }
            IRQ_SERIAL => {
                self.serial_irq_active = sample_lines(
                    C::USART_IRQS,
                    std::mem::take(&mut self.serial_irq_dirty).into(),
                    self.serial_irq_active.into(),
                    |i| self.usart[i].irq_line(),
                    set,
                ) as u8;
                self.serial_irq_active != 0
            }
            IRQ_DMA => {
                self.dma_irq_active = sample_lines(
                    &[
                        11, 12, 13, 14, 15, 16, 17, 47, 56, 57, 58, 59, 60, 68, 69, 70,
                    ],
                    std::mem::take(&mut self.dma_irq_dirty),
                    self.dma_irq_active,
                    |i| self.dma_irq(i / 8, i % 8),
                    set,
                );
                self.dma_irq_active != 0
            }
            _ => unreachable!(),
        }
    }
    /// Return whether a timer interrupt line is active.
    pub fn tim_irq(&self, irq: usize) -> bool {
        let t = |id: TimId| self.tim[id.index()].irq();
        match irq {
            24 => self.tim[0].break_irq() || t(TimId::Nine),
            25 => self.tim[0].update_irq() || t(TimId::Ten),
            26 => self.tim[0].trigger_commutation_irq() || t(TimId::Eleven),
            27 => self.tim[0].compare_irq(),
            28 => t(TimId::Two),
            29 => t(TimId::Three),
            30 => t(TimId::Four),
            50 => t(TimId::Five),
            54 => {
                t(TimId::Six)
                    || Self::EXTRA_ADCS != 0 && self.enabled(Target::Dac(0)) && self.dac.irq()
            }
            55 => t(TimId::Seven),
            43 => self.tim[10].break_irq() || t(TimId::Twelve),
            44 => self.tim[10].update_irq() || t(TimId::Thirteen),
            45 => self.tim[10].trigger_commutation_irq() || t(TimId::Fourteen),
            46 => self.tim[10].compare_irq(),
            _ => false,
        }
    }

    /// Inspect a GPIO port.
    pub fn gpio(&self, id: PortId) -> &GpioPort {
        &self.gpio[id.index()]
    }

    /// Inspect EXTI registers (RM0383 §10.3).
    pub fn exti(&self) -> &Exti {
        &self.exti
    }
    /// Inspect SYSCFG registers (RM0383 §7.2).
    pub fn syscfg(&self) -> &Syscfg {
        &self.syscfg
    }
    /// Take the latest unsupported peripheral operation, if any.
    pub fn take_unsupported(&mut self) -> Option<String> {
        self.attention.take_unsupported()
    }
    /// MEMRMP requests ride on the same flag because every SYSCFG write sets it.
    pub(crate) fn exti_sample_pending(&self) -> bool {
        self.exti_sample_dirty
    }
    pub(crate) fn sample_exti(&mut self) -> bool {
        self.bump_boundary_generation();
        self.exti_sample_dirty = false;
        let old_pending = self.exti.read(0x14);
        let ports = std::array::from_fn(|i| self.gpio[i].pad_levels());
        let codes = std::array::from_fn(|i| self.syscfg.port_code(i) as u8);
        let previous = self.analog_exti.then(|| self.exti.adc_lines());
        self.exti.sample(&ports, &codes);
        if let Some(previous) = previous {
            self.analog_exti_edges(previous);
        }
        self.finish_exti_sample(old_pending)
    }
    fn sample_exti_ports(&mut self, ports: u8) -> bool {
        self.bump_boundary_generation();
        self.exti_sample_dirty = false;
        let old_pending = self.exti.read(0x14);
        let previous = self.analog_exti.then(|| self.exti.adc_lines());
        for index in 0..self.gpio.len() {
            if ports & (1 << index) != 0 {
                self.exti.sample_port(index, self.gpio[index].pad_levels());
            }
        }
        if let Some(previous) = previous {
            self.analog_exti_edges(previous);
        }
        self.finish_exti_sample(old_pending)
    }
    fn analog_exti_edges(&mut self, previous: [(u8, bool); 3]) {
        let [(port, level), (jport, jlevel), (dp, dl)] = self.exti.adc_lines();
        let [previous, jprevious, (oldp, oldl)] = previous;
        if Self::EXTRA_ADCS != 0 && dp == oldp && !oldl && dl {
            if let Err(e) = self.dac.signal(
                mimop_stm32_common::ip::dac::Trigger::Exti9,
                self.now,
                self.rcc.clocks().apb1_div,
            ) {
                self.attention.set_unsupported(e.into());
            }
            self.invalidate_adc_deadline();
        }
        let mut changed = false;
        let locked = self.multi_overrun();
        for (n, adc) in std::iter::once(&mut self.adc)
            .chain(&mut self.extra_adc)
            .enumerate()
        {
            if jport == jprevious.0
                && jlevel != jprevious.1
                && adc.exti15(
                    mimop_stm32_common::ip::tim::trgo::pad_edge(jprevious.1, jlevel),
                    self.now,
                )
            {
                changed = true;
            }
            if n >= locked
                && port == previous.0
                && level != previous.1
                && adc.trigger() == Some(mimop_stm32_common::ip::tim::trgo::Source::Exti11)
                && adc.external(
                    mimop_stm32_common::ip::tim::trgo::pad_edge(previous.1, level),
                    self.now,
                )
            {
                changed = true;
            }
        }
        if changed {
            self.propagate_adc();
            self.invalidate_adc_deadline();
        }
    }
    fn finish_exti_sample(&mut self, old_pending: u32) -> bool {
        self.exti_irq_dirty |= self.exti.read(0x14) != old_pending;
        if self.exti_irq_dirty {
            self.irq_sample_mask |= IRQ_EXTI;
        }
        self.exti.take_event()
    }
    pub(crate) fn take_exti_irq_dirty(&mut self) -> bool {
        std::mem::take(&mut self.exti_irq_dirty)
    }
    pub(crate) fn invalidate_exti_irq(&mut self) {
        self.bump_boundary_generation();
        self.exti_irq_dirty = true;
        self.irq_sample_mask |= IRQ_EXTI;
    }
    fn reset_exti_sample(&mut self) {
        let ports = std::array::from_fn(|i| self.gpio[i].pad_levels());
        self.exti.reset_sample(&ports);
    }

    /// Mutably access GPIO pad hooks or registers.
    pub fn gpio_mut(&mut self, id: PortId) -> GpioMut<'_, C> {
        // Mutable host GPIO access may change an EXTI input before the next boundary.
        self.sync_adc_before_pad_change();
        if self.timer_routed_mask != 0 {
            for timer in &mut self.tim {
                timer.sync(self.now);
            }
        }
        self.bump_boundary_generation();
        self.exti_sample_dirty = true;
        let port = &self.gpio[id.index()];
        let routing_before = [
            port.config(crate::gpio::reg::MODER),
            port.config(crate::gpio::reg::AFRL),
            port.config(crate::gpio::reg::AFRH),
        ];
        GpioMut {
            before: mimop_stm32_common::power::wake_levels(
                port.pad_levels(),
                port.external_inputs(),
            ),
            cs_levels_before: (self.ports.cs[id.index()] != 0)
                .then(|| self.gpio[id.index()].cs_levels()),
            bus: self,
            index: id.index(),
            routing_before,
        }
    }

    /// Inspect a USART.
    pub fn usart(&self, id: UsartId) -> &Usart {
        &self.usart[id.index()]
    }

    /// Drain output or inject input on a USART.
    pub fn usart_mut(&mut self, id: UsartId) -> &mut Usart {
        self.invalidate_usarts(1 << id.index());
        &mut self.usart[id.index()]
    }

    /// Inspect RCC.
    pub fn rcc(&self) -> &F4Rcc<C> {
        &self.rcc
    }

    fn fmc_enabled(&self) -> bool {
        use crate::f446::rcc::reg::{AHB3ENR, AHB3RSTR};
        self.rcc.read(AHB3ENR) & !self.rcc.read(AHB3RSTR) & 1 != 0
    }
    fn write_rcc(&mut self, offset: u32, value: u32, lanes: u32) {
        if offset == crate::f446::rcc::reg::AHB3RSTR && value & lanes & 1 != 0 {
            self.fmc = Default::default();
        }
        if offset == crate::rcc::reg::AHB1RSTR && value & lanes & 4096 != 0 {
            self.crc = Default::default();
        }
        if offset == crate::rcc::reg::BDCR && self.pwr.read(0, false) & 256 == 0 {
            return;
        }
        self.sync_rtc();
        self.rcc.write(offset, value, lanes);
        if Self::EXTRA_ADCS != 0 {
            if self.rcc.read(0x20) & (1 << 29) != 0 {
                self.dac = Default::default();
            }
            self.dac.enabled(self.enabled(Target::Dac(0)), self.now);
        }
        if offset == crate::rcc::reg::BDCR && self.rcc.read(crate::rcc::reg::BDCR) & 65536 != 0 {
            let old = self.rtc_lines();
            *self.rtc = Default::default();
            self.rtc.advance(self.now, !self.stopped);
            self.update_rtc(old);
        }
        self.clock_tree_changed();
    }
    fn clock_tree_changed(&mut self) {
        self.sync_watchdogs(self.now);
        self.refresh_rcc();
        self.bind_rtc();
        // RM0383 §12.3.12 and RM0390 §16.3.12. CSS is the only internal break source.
        let failed = self.rcc.clock_failed();
        if failed {
            self.irq_sample_mask |= IRQ_CSS;
        }
        for id in [crate::tim::TimId::One, crate::tim::TimId::Eight] {
            self.tim[id.index()].system_break(failed, self.now);
        }
    }
    pub(crate) fn fail_hse(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        self.sync_rtc();
        let failed = self.rcc.fail_hse();
        if failed {
            self.clock_tree_changed();
        }
        failed
    }
    pub(crate) fn clock_failed(&self) -> bool {
        self.rcc.clock_failed()
    }

    /// Mutably access RCC; reset and APB clock effects apply when the guard is dropped.
    pub fn rcc_mut(&mut self) -> RccGuard<'_, C> {
        RccGuard { bus: self }
    }

    /// Inspect flash control state.
    pub fn flash_interface(&self) -> &FlashInterface {
        &self.flash_if
    }

    /// Keep lenient device maps disjoint from the shared decoder.
    #[doc(hidden)]
    pub fn is_modelled(address: u32) -> bool {
        Self::decode(address).is_some()
    }

    fn decode(address: u32) -> Option<Target> {
        Self::decode_memory(address).or_else(|| Self::decode_peripheral(address))
    }

    fn decode_memory(address: u32) -> Option<Target> {
        let i = address & !m::FLASH_BASE;
        if i < C::FLASH_SIZE {
            return Some(Target::Flash(i as usize));
        }
        if (m::SRAM_BASE..m::SRAM_BASE + C::SRAM_SIZE).contains(&address) {
            return Some(Target::Sram((address - m::SRAM_BASE) as usize));
        }
        None
    }

    fn decode_peripheral(address: u32) -> Option<Target> {
        if C::NAME == "Stm32f446" && address.wrapping_sub(0x40006400) < 2048 {
            return Some(Target::Can(address - 0x40006400));
        }
        for (index, port) in PortId::ALL.iter().enumerate() {
            let base = port.base();
            if address >= base && address < base + 0x400 {
                return Some(Target::Gpio(index, address - base));
            }
        }
        if let Some(port) = Self::decode_ports(address) {
            return Some(port);
        }
        for (index, usart) in UsartId::ALL[..C::USART_IRQS.len()].iter().enumerate() {
            let base = usart.base();
            if address >= base && address < base + 0x400 {
                return Some(Target::Usart(index, address - base));
            }
        }
        for (index, tim) in C::TIMERS[..C::TIMER_COUNT].iter().enumerate() {
            let base = tim.base();
            if (base..base + 0x400).contains(&address) {
                return Some(Target::Tim(index, address - base));
            }
        }
        if Self::EXTRA_ADCS != 0 && (0x40007400..0x40007438).contains(&address) {
            return Some(Target::Dac(address - 0x40007400));
        }
        if (m::ADC1_BASE..m::ADC1_BASE + 0x400).contains(&address) {
            return Some(Target::Adc(address - m::ADC1_BASE));
        }
        if (m::PWR_BASE..m::PWR_BASE + m::PWR_SIZE).contains(&address) {
            return Some(Target::Pwr(address - m::PWR_BASE));
        }
        if (m::RCC_BASE..m::RCC_BASE + 0x400).contains(&address) {
            return Some(Target::Rcc(address - m::RCC_BASE));
        }
        if (m::SYSCFG_BASE..m::SYSCFG_BASE + 0x400).contains(&address) {
            return Some(Target::Syscfg(address - m::SYSCFG_BASE));
        }
        if (m::EXTI_BASE..m::EXTI_BASE + 0x400).contains(&address) {
            return Some(Target::Exti(address - m::EXTI_BASE));
        }
        if (m::FLASH_INTERFACE_BASE..m::FLASH_INTERFACE_BASE + 0x400).contains(&address) {
            return Some(Target::FlashIf(address - m::FLASH_INTERFACE_BASE));
        }
        if (m::DBGMCU_BASE..m::DBGMCU_BASE + 0x10).contains(&address) {
            return Some(Target::Dbg(address - m::DBGMCU_BASE));
        }
        for (index, base) in [m::DMA1_BASE, m::DMA2_BASE].into_iter().enumerate() {
            if (base..base + 0x400).contains(&address) {
                return Some(Target::Dma(index, address - base));
            }
        }
        // Keep rare windows after the common memory and peripheral decodes.
        if (0x1fff_7a2a..0x1fff_7a30).contains(&address) {
            return Some(Target::FactoryCalibration((address - 0x1fff_7a2a) as usize));
        }
        let off = address & 0x3ff;
        match address & !0x3ff {
            0x4000_2800 => Some(Target::Rtc),
            0x4000_2c00 if off < 12 => Some(Target::Wwdg(off)),
            0x4000_3000 if off < 16 => Some(Target::Iwdg(off)),
            0xa000_0000
                if C::NAME == "Stm32f446"
                    && mimop_stm32_common::ip::fmc::Fmc::implemented(off & !3, true) =>
            {
                Some(Target::Fmc)
            }
            0x4002_3000 => Some(Target::Crc),
            0x5000_0000..=0x5000_ffff => Some(Target::Usb(address - 0x5000_0000)),
            _ => None,
        }
    }

    fn check(&self, address: u32, width: AccessWidth) -> Result<Target, BusError> {
        let (len, _) = access_lanes(address, width);
        let len = len as u32;
        if !address.is_multiple_of(len) {
            return Err(BusError::Alignment { address, width });
        }
        // Every block starts on and spans a multiple of 4 bytes, so an access
        // aligned to its own width cannot straddle a block boundary.
        Self::decode(address).ok_or(BusError::Unmapped { address })
    }

    fn id(target: Target) -> Option<PeripheralId> {
        match target {
            Target::Gpio(index, _) => Some(PortId::ALL[index].peripheral_id()),
            Target::I2sExt(i, _) | Target::Spi(i, _) => {
                Some(crate::spi::SpiId::ALL[i].peripheral_id())
            }
            Target::I2c(i, _) => Some(crate::i2c::I2cId::ALL[i].peripheral_id()),
            Target::Usart(index, _) => Some(UsartId::ALL[index].peripheral_id()),
            Target::Syscfg(_) => Some(PeripheralId::Syscfg),
            Target::Pwr(_) => Some(PeripheralId::Pwr),
            Target::Tim(index, _) => Some(match TimId::BANK[index] {
                TimId::One => PeripheralId::Tim1,
                TimId::Two => PeripheralId::Tim2,
                TimId::Three => PeripheralId::Tim3,
                TimId::Four => PeripheralId::Tim4,
                TimId::Five => PeripheralId::Tim5,
                TimId::Nine => PeripheralId::Tim9,
                TimId::Ten => PeripheralId::Tim10,
                TimId::Eleven => PeripheralId::Tim11,
                TimId::Six => PeripheralId::Tim6,
                TimId::Seven => PeripheralId::Tim7,
                TimId::Eight => PeripheralId::Tim8,
                TimId::Twelve => PeripheralId::Tim12,
                TimId::Thirteen => PeripheralId::Tim13,
                TimId::Fourteen => PeripheralId::Tim14,
                _ => unreachable!(),
            }),
            Target::Adc(_) => Some(PeripheralId::Adc1),
            Target::Dma(0, _) => Some(PeripheralId::Dma1),
            Target::Dma(1, _) => Some(PeripheralId::Dma2),
            _ => None,
        }
    }

    fn enabled(&self, target: Target) -> bool {
        if matches!(target, Target::Dac(_)) {
            return self.rcc.read(0x40) & (1 << 29) != 0 && self.rcc.read(0x20) & (1 << 29) == 0;
        }
        if Self::EXTRA_ADCS != 0
            && let Target::Adc(o) = target
        {
            let gates = self.rcc.read(crate::rcc::reg::APB2ENR);
            let mask = if o >= 0x300 {
                0x700
            } else {
                1 << (8 + (o >> 8))
            };
            return !self.rcc.in_reset(PeripheralId::Adc1) && gates & mask != 0;
        }
        Self::id(target).is_none_or(|id| self.enabled_mask & (1 << id as u32) != 0)
    }

    fn refresh_gates(&mut self) {
        self.enabled_mask = 0;
        for id in PeripheralId::ALL.into_iter().chain(
            PeripheralId::ADDITIONAL_TIMERS
                .into_iter()
                .take(C::TIMER_COUNT - 8),
        ) {
            if self.rcc.clock_enabled(id) && !self.rcc.in_reset(id) {
                self.enabled_mask |= 1 << id as u32;
            }
        }
    }

    fn refresh_timer_clocks(&mut self) {
        let clocks = self.rcc.clocks();
        for (index, tim) in self.tim[..C::TIMER_COUNT].iter_mut().enumerate() {
            let id = Self::id(Target::Tim(index, 0)).unwrap();
            let apb = if TimId::BANK[index].apb2() {
                clocks.apb2_div
            } else {
                clocks.apb1_div
            };
            let timpre = self.rcc.read(crate::rcc::reg::DCKCFGR) & (1 << 24) != 0;
            let divider = if timpre {
                if apb <= 4 { 1 } else { apb / 4 }
            } else if apb == 1 {
                1
            } else {
                apb / 2
            };
            let (_, bit) = F4Rcc::<C>::gate_bit(id);
            let freeze = if TimId::BANK[index].apb2() {
                crate::dbgmcu::reg::APB2FZ
            } else {
                crate::dbgmcu::reg::APB1FZ
            };
            let frozen = self.debug_hold && self.dbg.read(freeze) & (1 << bit) != 0;
            tim.set_clock(
                !frozen && self.rcc.clock_enabled(id) && !self.rcc.in_reset(id),
                divider as u64,
                self.now,
            );
        }
    }
    fn refresh_rcc(&mut self) {
        self.refresh_gates();
        // Clock and reset writes can change GPIO and SYSCFG routing state.
        self.sync_adc_before_pad_change();
        self.exti_sample_dirty = true;
        self.dma_irq_dirty = u16::MAX;
        self.irq_sample_mask |= IRQ_DMA;
        let clocks = self.rcc.clocks();
        self.ports.sync(self.now, self.enabled_mask, &mut self.gpio);
        for id in PeripheralId::ALL.into_iter().chain(
            PeripheralId::ADDITIONAL_TIMERS
                .into_iter()
                .take(C::TIMER_COUNT - 8),
        ) {
            let on = self.rcc.in_reset(id);
            if on && !self.reset.contains(&id) {
                match id.block() {
                    PeripheralBlock::Gpio(port) => {
                        let before = self.pad_snapshot(port.index());
                        self.gpio[port.index()].reset_registers(port);
                        self.reroute_ports();
                        self.record_pad_edges(port.index(), before, self.now);
                        self.rebuild_timer_routes();
                    }
                    PeripheralBlock::Spi(id) => {
                        self.ports.spi[id.index()].release_i2s(&mut self.gpio);
                        self.ports.spi[id.index()].reset();
                        if let Some(ext) = self.ports.extensions.get_mut(id.index().wrapping_sub(1))
                            && let Some(e) = ext
                        {
                            e.release_i2s(&mut self.gpio);
                            e.reset();
                            if e.attached_audio().is_none() {
                                *ext = None;
                            }
                        }
                    }
                    PeripheralBlock::I2c(id) => self.ports.i2c[id.index()].reset(),
                    PeripheralBlock::Usart(usart) => self.usart[usart.index()].reset(),
                    PeripheralBlock::Syscfg => self.syscfg = Syscfg::new(),
                    PeripheralBlock::Pwr => self.pwr = F4Pwr::new(),
                    PeripheralBlock::Tim(tim) => {
                        self.timer_requests.reset(tim.index());
                        self.tim[tim.index()].reset(self.now);
                        if C::ZERO_RESET_RELOAD {
                            self.tim[tim.index()].zero_reset_reload();
                        }
                    }
                    PeripheralBlock::Adc1 => {
                        let internal = self.adc.internal;
                        let host = self.adc.host;
                        let vref = self.adc.vref_mv;
                        self.adc = Adc::new();
                        self.multi = Default::default();
                        self.extra_adc.fill(Adc::new());
                        self.adc.internal = internal;
                        self.adc.host = host;
                        self.adc.vref_mv = vref;
                        self.invalidate_adc_deadline();
                    }
                    PeripheralBlock::Dma(index) => {
                        self.dma[index] = Dma::new();
                        self.dma_irq_dirty = u16::MAX;
                        self.irq_sample_mask |= IRQ_DMA;
                        self.refresh_dma_active();
                    }
                }
            }
            if on {
                self.reset.insert(id);
            } else {
                self.reset.remove(&id);
            }
        }
        for (index, usart) in self.usart[..C::USART_IRQS.len()].iter_mut().enumerate() {
            let id = UsartId::ALL[index].peripheral_id();
            if !self.rcc.clock_enabled(id) || self.rcc.in_reset(id) {
                usart.set_clock_enabled(false, self.now);
            }
        }
        self.refresh_timer_clocks();
        self.bind_signal_clocks();
        self.rebuild_capture_routes(self.timer_routes);
        self.advance_adcs(self.now);
        for (i, a) in self.extra_adc.iter_mut().enumerate() {
            a.vref_mv = self.adc.vref_mv;
            a.set_clock(clocks.apb2_div as u64, self.now);
            a.set_clock_enabled(
                self.rcc.read(0x44) & (1 << (9 + i)) != 0 && !self.rcc.in_reset(PeripheralId::Adc1),
                self.now,
            );
        }
        self.adc.set_clock(clocks.apb2_div as u64, self.now);
        self.adc.set_clock_enabled(
            self.rcc.clock_enabled(PeripheralId::Adc1) && !self.rcc.in_reset(PeripheralId::Adc1),
            self.now,
        );
        self.check_adc_clock();
        self.refresh_analog_triggers();
        self.invalidate_adc_deadline();
        self.invalidate_all_tim_deadlines();
        self.refresh_ports();
        self.rebind_sai();
        self.refresh_i2c_dma();
        self.usart[0].set_apb_divider(clocks.apb2_div, self.now);
        self.usart[1].set_apb_divider(clocks.apb1_div, self.now);
        self.usart[2].set_apb_divider(clocks.apb2_div, self.now);
        for u in &mut self.usart[3..C::USART_IRQS.len()] {
            u.set_apb_divider(clocks.apb1_div, self.now);
        }
        for (index, usart) in self.usart[..C::USART_IRQS.len()].iter_mut().enumerate() {
            let id = UsartId::ALL[index].peripheral_id();
            usart.set_clock_enabled(
                self.rcc.clock_enabled(id) && !self.rcc.in_reset(id),
                self.now,
            );
        }
        self.refresh_af_outputs();
        self.route_completed_tx();
        self.invalidate_usarts((1 << C::USART_IRQS.len()) - 1);
        self.service_dma();
    }

    fn validate_dma_start(&mut self, controller: usize, stream: usize) {
        match dma::validate_start(self, controller, stream) {
            dma::DmaStart::Valid => {}
            dma::DmaStart::StaleFlags => {
                self.dma[controller].streams[stream].cr &= !dma_bit::CR_EN;
            }
            dma::DmaStart::Unsupported(reason) => {
                self.dma[controller].streams[stream].cr &= !dma_bit::CR_EN;
                self.attention.set_unsupported(reason)
            }
        }
    }

    fn refresh_dma_active(&mut self) {
        self.dma_order = self.dma.each_ref().map(dma::service_order);
    }

    /// Deliver a routed peripheral's last single or burst request (zero-based indices).
    pub fn dma_last_request(&mut self, c: usize, i: usize, burst: bool) {
        if self.dma_servicing {
            return;
        }
        self.dma_servicing = true;
        dma::last_request(self, c, i, burst);
        self.dma_servicing = false;
        self.refresh_i2c_dma();
    }

    fn service_dma(&mut self) {
        if self.dma_servicing {
            return;
        }
        if self.dma_order == [0; 2] || self.attention.has_unsupported() {
            self.clear_timer_requests();
            return;
        }
        self.dma_servicing = true;
        dma::service(self);
        self.dma_servicing = false;
        self.refresh_i2c_dma();
    }

    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let (len, _) = access_lanes(address, width);
        if !address.is_multiple_of(len as u32) {
            return Err(BusError::Alignment { address, width });
        }
        let i = address & !m::FLASH_BASE;
        if i < C::FLASH_SIZE {
            if self.flash_if.pcrop(i as usize) {
                self.refresh_auxiliary(IRQ_FLASH);
                return Ok(0);
            }
            return Ok(read_bytes(&self.flash, i as usize, len));
        }
        let i = address.wrapping_sub(m::SRAM_BASE);
        if i < C::SRAM_SIZE {
            return Ok(read_bytes(&self.sram, i as usize, len));
        }
        match width {
            AccessWidth::Word => self.read_peripheral::<true>(address, width),
            _ => self.read_peripheral::<false>(address, width),
        }
    }

    #[inline(never)]
    fn read_peripheral<const WORD: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        let target = Self::decode_peripheral(address).ok_or(BusError::Unmapped { address })?;
        let (byte_count, mask) = if WORD {
            (4, u32::MAX)
        } else {
            access_lanes(address, width)
        };
        let Some(lanes) = Register::lanes(address, mask, &mut self.attention, || {
            target.register::<C>(address)
        }) else {
            return Ok(0);
        };
        let word = match target {
            Target::Flash(_) | Target::Sram(_) => unreachable!(),
            Target::FactoryCalibration(index) => {
                // DS10314 "Temperature sensor calibration values" and "Internal
                // reference voltage calibration values"; RM0383 §11.10–11.11:
                // 3.3 V reference, 760 mV at 25 C, and +2.5 mV/C.
                const CAL: [u8; 6] = [0xde, 0x05, 0xbf, 0x03, 0xb7, 0x04];
                return Ok(read_bytes(&CAL, index, byte_count));
            }
            _ if !self.enabled(target) => 0,
            Target::Rcc(offset) => self.rcc.read(offset & !3),
            Target::FlashIf(offset) => self.flash_if.read(offset & !3),
            Target::Gpio(index, offset) => self.gpio[index].read_lanes(offset & !3, lanes),
            Target::Sai(i, o) => self.sai_access(i, o, lanes, None),
            Target::Spdif(o) => self.spdif_access(o, lanes, None),
            Target::I2sExt(..) | Target::Spi(..) | Target::I2c(..) => {
                self.port_access(target, lanes, None)
            }
            Target::Usart(index, offset) => {
                let before = (self.usart[index].next_event(), self.usart[index].irq_line());
                let value = self.usart[index].read(offset & !3, self.now);
                if self.usart[index].rts_high().is_some() {
                    self.serial_outputs();
                }
                if before != (self.usart[index].next_event(), self.usart[index].irq_line()) {
                    self.invalidate_usarts(1 << index);
                }
                value
            }
            Target::Rtc => {
                self.bump_boundary_generation();
                self.rtc_access(address, lanes, None)
            }
            Target::Fmc => {
                if self.fmc_enabled() {
                    self.fmc.as_ref()[0].read(address & 0x3fc).unwrap()
                } else {
                    0
                }
            }
            Target::Crc => {
                self.bump_boundary_generation();
                if self.rcc.read(crate::rcc::reg::AHB1ENR)
                    & !self.rcc.read(crate::rcc::reg::AHB1RSTR)
                    & 4096
                    != 0
                {
                    self.crc
                        .read(mimop_stm32_common::ip::crc::Version::Fixed, address & 0x3fc)
                        .unwrap_or_else(|reason| {
                            self.attention.set_unsupported(format!(
                                "unsupported STM32F4 {reason} at {address:#x}"
                            ));
                            0
                        })
                } else {
                    0
                }
            }
            Target::Iwdg(o) => self.iwdg.read(o & !3),
            Target::Can(o) => self.can_access(o, None),
            Target::Usb(o) => self.usb_access(o, lanes, None),
            Target::Wwdg(o) => self.read_wwdg(o & !3),
            Target::Dbg(offset) => self.dbg.read(offset & !3),
            Target::Syscfg(offset) => self.syscfg.read(offset & !3),
            Target::Exti(offset) => self.exti.read(offset & !3),
            Target::Pwr(offset) => self.pwr.read(
                offset & !3,
                self.rcc.read(crate::rcc::reg::CR) & crate::rcc::bit::CR_PLLON != 0,
            ),
            Target::Tim(index, offset) => {
                let old_lines = (self.tim[index].update_irq(), self.tim[index].compare_irq());
                let (v, changed) = self.tim[index].read_with_change(offset & !3, self.now);
                if changed {
                    let irq_dirty = self.tim_irq_dirty;
                    self.invalidate_tim_deadline(index);
                    if old_lines == (self.tim[index].update_irq(), self.tim[index].compare_irq()) {
                        self.tim_irq_dirty = irq_dirty;
                    }
                    if self.tim_irq_dirty | self.tim_irq_active == 0 {
                        self.irq_sample_mask &= !IRQ_TIM;
                    }
                }
                v
            }
            Target::Dma(index, offset) => self.dma[index].read(offset & !3),
            Target::Dac(o) => self.dac.read(o & !3),
            Target::Adc(offset) => {
                let (i, reg) = Self::adc_register(offset);
                if reg == crate::adc::reg::CDR {
                    self.multi.read()
                } else if reg == crate::adc::reg::DR {
                    let value = self.converter(i).read(reg);
                    self.invalidate_adc_deadline();
                    value
                } else {
                    self.peek_adc(offset & !3)
                }
            }
        };
        Ok(if WORD {
            word
        } else {
            (word & mask) >> ((address & 3) * 8)
        })
    }

    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        // Keep aligned SRAM writes independent of the external register decoder.
        let index = address.wrapping_sub(m::SRAM_BASE);
        if index < C::SRAM_SIZE && width == AccessWidth::Word && index & 3 == 0 {
            let i = index as usize;
            self.sram[i..i + 4].copy_from_slice(&value.to_le_bytes());
            return Ok(());
        }
        let target = self.check(address, width)?;
        let (byte_count, lanes) = access_lanes(address, width);
        match target {
            Target::Flash(i) => {
                self.flash_if
                    .program(self.now, self.rcc.clocks().hclk_hz, i, byte_count, value);
                self.refresh_auxiliary(IRQ_FLASH);
                self.bump_boundary_generation();
                return Ok(());
            }
            Target::Sram(index) => {
                self.sram[index..index + byte_count]
                    .copy_from_slice(&value.to_le_bytes()[..byte_count]);
                return Ok(());
            }
            Target::FactoryCalibration(_) => return Ok(()),
            _ => {}
        }
        if !self.enabled(target) {
            return Ok(());
        }
        // RM0383 §§6.3.2, 6.3.20 and RM0390 §§6.3.2, 6.3.23–24:
        // PLLN spans the two low bytes and requires a single write.
        if width == AccessWidth::Byte
            && matches!(target, Target::Rcc(o) if matches!(o, 4..=5 | 0x84..=0x85 | 0x88..=0x89))
        {
            self.attention
                .set_unsupported("unsupported: PLLN requires a halfword or word write".into());
            return Ok(());
        }
        self.bump_boundary_generation();
        let Some((value, lanes)) =
            Register::write(address, value, lanes, &mut self.attention, || {
                target.register::<C>(address)
            })
        else {
            return Ok(());
        };
        match target {
            Target::Rcc(offset) => {
                self.write_rcc(offset & !3, value, lanes);
                self.schedule_usb();
                self.schedule_can();
                if matches!(
                    offset & !3,
                    crate::rcc::reg::CR | crate::rcc::reg::CFGR | crate::rcc::reg::PLLCFGR
                ) {
                    self.check_flash_voltage_limits();
                }
            }
            Target::FlashIf(offset) => {
                self.flash_if.write(offset & !3, value, lanes);
                self.flash_if
                    .start(self.now, self.rcc.clocks().hclk_hz, C::NAME == "Stm32f446");
                self.refresh_auxiliary(IRQ_FLASH);
                if offset & !3 == crate::flash_interface::reg::ACR {
                    self.check_flash_voltage_limits();
                }
            }
            Target::Gpio(index, offset) => {
                if matches!(
                    offset & !3,
                    crate::gpio::reg::MODER
                        | crate::gpio::reg::OTYPER
                        | crate::gpio::reg::PUPDR
                        | crate::gpio::reg::ODR
                        | crate::gpio::reg::BSRR
                        | crate::gpio::reg::AFRL
                        | crate::gpio::reg::AFRH
                ) {
                    self.sync_adc_before_pad_change();
                }
                self.exti_sample_dirty = true;
                let route_register = matches!(
                    offset & !3,
                    crate::gpio::reg::MODER | crate::gpio::reg::AFRL | crate::gpio::reg::AFRH
                );
                let old_route_value = route_register.then(|| self.gpio[index].config(offset & !3));
                let old_output = self.pad_snapshot(index);
                self.gpio[index].write(offset & !3, value, lanes);
                if matches!(offset & !3, 0 | 32 | 36) {
                    for (n, ext) in self.ports.extensions.iter_mut().enumerate() {
                        if let Some(ext) = ext {
                            ext.route_extension(n + 1, &mut self.gpio, C::PIN_SIGNALS);
                        }
                    }
                    for (i, spi) in self.ports.spi.iter_mut().enumerate() {
                        if spi.i2s_selected() {
                            spi.route_i2s(i, &mut self.gpio, C::PIN_SIGNALS);
                        }
                    }
                }
                if old_route_value.is_some_and(|old| old != self.gpio[index].config(offset & !3)) {
                    self.reroute_ports();
                    self.schedule_can();
                    if index == 0 {
                        self.schedule_usb();
                    }
                    for timer in &mut self.tim {
                        timer.sync(self.now);
                    }
                    self.rebuild_timer_routes();
                    self.refresh_af_outputs();
                    self.invalidate_all_tim_deadlines();
                }
                self.record_pad_edges(index, old_output, self.now);
                self.sample_capture_port(index);
            }
            Target::Sai(i, o) => {
                self.sai_access(i, o, lanes, Some(value));
            }
            Target::Spdif(o) => {
                self.spdif_access(o, lanes, Some(value));
            }
            Target::I2sExt(..) | Target::Spi(..) | Target::I2c(..) => {
                self.port_access(target, lanes, Some(value));
            }
            Target::Usart(index, offset) => {
                if offset & !3 == crate::usart::reg::CR1 {
                    self.sync_adc_before_pad_change();
                }
                if index >= 4
                    && (offset & !3 == crate::usart::reg::CR2
                        && value & lanes & crate::usart::bit::CR2_CLKEN != 0
                        || offset & !3 == crate::usart::reg::CR3
                            && value & lanes & crate::usart::bit::CR3_SCEN != 0)
                {
                    self.attention.set_unsupported(format!(
                        "UART{index} has no synchronous or smartcard mode"
                    ));
                    return Ok(());
                }
                self.usart[index].write(offset & !3, value, lanes, self.now);
                if let Some(reason) = self.usart[index].unsupported() {
                    self.attention.set_unsupported(reason.into());
                }
                if offset & !3 == 20 || offset & !3 == 16 {
                    self.sample_cts();
                    self.serial_outputs();
                }
                if index == 2 && self.usart[index].flow_enabled() {
                    self.attention
                        .set_unsupported("USART6_CR3.CTSE/RTSE pins unavailable".into());
                }
                self.invalidate_usarts(1 << index);
                if offset & !3 == crate::usart::reg::CR1 {
                    self.refresh_af_outputs();
                }
                self.service_dma();
            }
            Target::Dac(o) => {
                self.tim_irq_dirty |= 256;
                self.irq_sample_mask |= IRQ_TIM;
                let div = self.rcc.clocks().apb1_div;
                for i in self.dac.timers() {
                    self.tim_events.invalidate(1 << i);
                }
                if let Err(reason) =
                    self.dac
                        .write(o & !3, value, self.now, div, 0x3fff3fff, 0, dac_trigger)
                {
                    self.attention.set_unsupported(reason.into());
                }
                for i in self.dac.timers() {
                    self.tim[i].sync(self.now);
                    self.tim_events.invalidate(1 << i);
                }
                self.refresh_analog_triggers();
                self.invalidate_adc_deadline();
            }
            Target::Adc(offset) => {
                self.advance_adcs(self.now);
                let (unit, offset) = Self::adc_register(offset);
                let now = self.now;
                let adc = self.converter(unit);
                let old = [adc.trigger(), adc.injected_trigger()];
                let failure =
                    adc.write_with_tim8(offset & !3, value, lanes, now, C::TIMER_COUNT > 8);
                let new = [adc.trigger(), adc.injected_trigger()];
                if let Some(reason) = failure {
                    self.attention.set_unsupported(reason.into());
                }
                self.refresh_analog_triggers();
                if old != new {
                    for (i, _) in old
                        .into_iter()
                        .chain(new)
                        .flatten()
                        .filter_map(|s| s.timer())
                    {
                        self.tim[i].sync(self.now);
                        self.invalidate_tim_deadline(i);
                    }
                }
                if offset & !3 == crate::adc::reg::CCR {
                    if self.adc.peek(offset) & 31 == 0 {
                        self.multi = Default::default();
                    }
                    for a in &mut self.extra_adc {
                        a.write_with_tim8(offset, value, lanes, self.now, true);
                        a.set_clock(self.rcc.clocks().apb2_div as u64, self.now);
                    }
                    self.adc
                        .set_clock(self.rcc.clocks().apb2_div as u64, self.now);
                }
                self.check_adc_clock();
                self.propagate_adc();
                self.invalidate_adc_deadline();
                self.service_dma();
            }
            Target::Dma(index, offset) => {
                if (0x10..=0xb8).contains(&offset)
                    && (offset - 0x10).is_multiple_of(0x18)
                    && lanes & 1 != 0
                    && value & 1 == 0
                {
                    let i = ((offset - 0x10) / 0x18) as usize;
                    if self.dma[index].streams[i].enabled() {
                        dma::suspend(self, index, i);
                    }
                }
                let start = self.dma[index].write(offset & !3, value, lanes);
                self.dma_irq_dirty |= 0xff << (8 * index);
                self.irq_sample_mask |= IRQ_DMA;
                if let Some(stream) = start {
                    self.validate_dma_start(index, stream);
                }
                self.refresh_dma_active();
                if index == 0 {
                    self.refresh_i2c_dma();
                }
                self.service_dma();
            }
            Target::Rtc => {
                self.rtc_access(address, lanes, Some(value));
            }
            Target::Fmc => {
                if self.fmc_enabled()
                    && let Err(reason) =
                        self.fmc.as_mut()[0].write_unbonded(address & 0x3fc, value, lanes)
                {
                    self.attention
                        .set_unsupported(format!("unsupported STM32F4 {reason} at {address:#x}"));
                }
            }
            Target::Crc => {
                if self.rcc.read(crate::rcc::reg::AHB1ENR)
                    & !self.rcc.read(crate::rcc::reg::AHB1RSTR)
                    & 4096
                    != 0
                    && let Err(reason) = self.crc.write(
                        mimop_stm32_common::ip::crc::Version::Fixed,
                        address & 0x3fc,
                        value,
                        lanes,
                    )
                {
                    self.attention
                        .set_unsupported(format!("unsupported STM32F4 {reason} at {address:#x}"));
                }
            }
            Target::Iwdg(o) => self.write_iwdg(o & !3, value, lanes),
            Target::Can(o) => {
                self.can_access(o, Some(value));
            }
            Target::Usb(o) => {
                self.usb_access(o, lanes, Some(value));
            }
            Target::Wwdg(o) => self.write_wwdg(o & !3, value, lanes),
            Target::Dbg(offset) => {
                self.dbg.write(offset & !3, value, lanes);
                self.schedule_can();
                if self.debug_hold {
                    self.refresh_timer_clocks();
                    self.invalidate_all_tim_deadlines();
                    self.auxiliary.clock_initialized = false;
                }
            }
            Target::Syscfg(offset) => {
                self.exti_sample_dirty = true;
                if self.syscfg.write(offset & !3, value, lanes) {
                    self.attention
                        .set_unsupported("unsupported: SYSCFG MEMRMP non-flash alias".into());
                }
            }
            Target::Exti(offset) => {
                let old_mask = self.exti.read(0);
                let old_pending = self.exti.read(0x14);
                self.exti.write(offset & !3, value, lanes);
                self.exti_sample_dirty = true;
                self.exti_irq_dirty |=
                    self.exti.read(0) != old_mask || self.exti.read(0x14) != old_pending;
                if self.exti_irq_dirty {
                    self.irq_sample_mask |= IRQ_EXTI;
                }
            }
            Target::Pwr(offset) => {
                let pll_on = self.rcc.read(crate::rcc::reg::CR) & crate::rcc::bit::CR_PLLON != 0;
                self.pwr
                    .write_with_source(offset & !3, value, lanes, pll_on, Some(&self.rcc));
                if offset & !3 == 0 {
                    self.check_flash_voltage_limits();
                }
            }
            Target::Tim(index, offset) => {
                let triggered = self.analog_timers & (1 << index) != 0;
                let before = triggered.then(|| {
                    self.tim[index].sync(self.now);
                    self.tim[index].trigger_levels()
                });
                if let Some(reason) = self.timer_requests.write(
                    index,
                    &mut self.tim[index],
                    offset & !3,
                    value,
                    lanes,
                    self.now,
                ) {
                    self.attention.set_unsupported(reason.into());
                }
                if let Some(before) = before {
                    self.adc_timer_edges(
                        index,
                        self.tim[index].write_edges(before, offset & !3, value & lanes),
                    );
                }
                if matches!(
                    offset & !3,
                    crate::tim::reg::SMCR
                        | crate::tim::reg::CR2
                        | crate::tim::reg::CCER
                        | crate::tim::reg::CCMR1
                        | crate::tim::reg::CCMR2
                        | crate::tim::reg::OR
                ) {
                    self.bind_signal_clocks();
                    self.rebuild_capture_routes(self.timer_routes);
                }
                if self.timer_requests.propagate(&mut self.tim, self.now)
                    || matches!(offset & !3, 8 | 24 | 28 | 32)
                {
                    self.invalidate_all_tim_deadlines();
                }
                if matches!(offset & !3, 8 | 24 | 28 | 68) {
                    self.timer_aux();
                }
                if self.timer_channel_masks[index] != 0 {
                    self.refresh_timer_outputs(self.now, 1 << index);
                }
                self.invalidate_tim_deadline(index);
            }
            _ => {}
        }
        Ok(())
    }
}

impl<C: F4Chip> DmaPort for Stm32f4Bus<C> {
    fn source_busy(&self, a: u32) -> bool {
        self.flash_if.deadline().is_some() && (a & !0x08000000) < self.flash.len() as u32
    }

    fn service_order(&self, controller: usize) -> u32 {
        self.dma_order[controller]
    }
    fn timer_request(&self, c: usize, s: usize) -> Option<bool> {
        let (id, mask) =
            crate::dma_map::timer(C::TIMER_COUNT > 8, c, s, self.dma[c].streams[s].channel())?;
        Some(self.timer_requests.is_requested(id.index(), mask))
    }
    fn timer_burst(&self, address: u32) -> Option<(u32, u32)> {
        C::TIMERS
            .into_iter()
            .take(C::TIMER_COUNT)
            .zip(&self.tim)
            .find(|(id, _)| id.base() + 0x4c == address)
            .map(|(id, t)| t.dma_window(id.base()))
    }
    fn clear_timer_requests(&mut self) {
        if self.timer_requests.pending() {
            self.timer_requests.clear();
            self.request_event.set(None);
            self.events_dirty.set(true);
        }
    }
    fn dma(&self, controller: usize) -> &Dma {
        &self.dma[controller]
    }

    fn dma_mut(&mut self, controller: usize) -> &mut Dma {
        &mut self.dma[controller]
    }

    fn controller_clocked(&self, controller: usize) -> bool {
        self.enabled(Target::Dma(controller, 0))
    }

    fn request_register(
        &self,
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<u32> {
        if Self::EXTRA_ADCS != 0
            && controller == 0
            && (5..=6).contains(&stream)
            && channel == 7
            && direction == 1
        {
            let par = self.dma[controller].streams[stream].par;
            return mimop_stm32_common::ip::dac::Dma::destination(stream - 5, par).then_some(par);
        }
        if C::dma_request_adc(controller, stream, channel, direction) {
            if channel == 0 && self.adc.multi_dma() {
                return Some(m::ADC1_BASE + crate::adc::reg::CDR);
            }
            return Some(m::ADC1_BASE + 256 * channel + crate::adc::reg::DR);
        }
        C::dma_request_usart(controller, stream, channel, direction)
            .map(|u| UsartId::ALL[u].base() + crate::usart::reg::DR)
            .or_else(|| {
                C::dma_request_spi_i2c(controller, stream, channel, direction).map(|req| req.dr())
            })
    }

    fn request(
        &self,
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<bool> {
        if Self::EXTRA_ADCS != 0
            && controller == 0
            && (5..=6).contains(&stream)
            && channel == 7
            && direction == 1
        {
            return Some(self.enabled(Target::Dac(0)) && self.dac.dma.request(stream - 5));
        }
        // A gated or held-in-reset USART drives no request: it ignores the
        // DMA's DR access, so a level request would never drop.
        if C::dma_request_adc(controller, stream, channel, direction) {
            if channel == 0 && self.adc.multi_dma() {
                return Some(self.enabled(Target::Adc(0)) && self.multi.pending());
            }
            return Some(
                self.enabled(Target::Adc(256 * channel))
                    && self
                        .adcs()
                        .nth(channel as usize)
                        .is_some_and(Adc::dma_request),
            );
        }
        if let Some(req) = C::dma_request_spi_i2c(controller, stream, channel, direction) {
            return Some(self.port_request(req, direction));
        }
        C::dma_request_usart(controller, stream, channel, direction).map(|u| {
            if !self.enabled(Target::Usart(u, 0)) {
                false
            } else if direction == 0 {
                self.usart[u].rx_dma_request()
            } else {
                self.usart[u].tx_dma_request()
            }
        })
    }

    fn diagnostic(&mut self, reason: &'static str) {
        self.attention
            .set_unsupported(format!("unsupported: {reason}"));
    }
    fn read_beat(&mut self, a: u32, size: usize) -> Result<u32, DmaPortError> {
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        self.read(a, width).map_err(|_| DmaPortError)
    }
    fn write_beat(&mut self, a: u32, size: usize, value: u32) -> Result<(), DmaPortError> {
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        self.write(a, width, value).map_err(|_| DmaPortError)
    }
    fn transfer(
        &mut self,
        _controller: usize,
        _stream: usize,
        source: u32,
        destination: u32,
        size: usize,
    ) -> Result<(), DmaPortError> {
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        self.read(source, width)
            .and_then(|value| self.write(destination, width, value))
            .map_err(|_| DmaPortError)
    }

    fn transfer_complete(&mut self, controller: usize, stream: usize) {
        let s = &self.dma[controller].streams[stream];
        if C::dma_request_adc(controller, stream, s.channel(), s.direction()) {
            self.converter(s.channel() as usize).dma_complete();
        } else {
            use crate::dma_map::SerialRequest;
            match C::dma_request_spi_i2c(controller, stream, s.channel(), s.direction()) {
                Some(SerialRequest::Spi(id)) => {
                    self.ports.spi[id.index()].dma_complete(s.direction() == 1)
                }
                Some(SerialRequest::I2c(id)) if s.direction() == 1 => {
                    self.ports.i2c[id.index()].dma_tx_complete()
                }
                _ => {}
            }
        }
    }

    fn dma_irq_dirty(&mut self, controller: usize, stream: usize) {
        if !self.dma[controller].streams[stream].enabled() {
            self.dma_order[controller] = dma::service_order(&self.dma[controller]);
        }
        self.dma_irq_dirty |= 1 << (controller * 8 + stream);
        self.irq_sample_mask |= IRQ_DMA;
    }
}

impl<C: F4Chip> mimop_cortex_m::v7m::bus::V7mBus for Stm32f4Bus<C> {
    const BOOT_ALIAS_SIZE: u32 = Self::FLASH_SIZE;
    #[inline(always)]
    fn peripheral_alias(a: u32) -> Option<(u32, u32)> {
        mimop_stm32_common::bus::peripheral_alias(a)
    }
    const FLASH_BASE: u32 = m::FLASH_BASE;
    const FLASH_SIZE: u32 = C::FLASH_SIZE;
    const SRAM_BASE: u32 = m::SRAM_BASE;
    const SRAM_SIZE: u32 = C::SRAM_SIZE;
    fn sram_bank_mut(&mut self, _: usize) -> Option<&mut [u8]> {
        Some(&mut self.sram)
    }

    const FLASH_STORE_MMIO: bool = true;
    fn set_now(&mut self, now: Tick) {
        self.set_now(now)
    }
    type ReadMark = u64;
    fn read_mark(&self) -> u64 {
        self.boundary_generation()
    }
    fn read_needs_boundary(&self, mark: u64, _: u32) -> bool {
        self.boundary_generation() != mark
    }
}

impl<C: F4Chip> BusAccessor<()> for Stm32f4Bus<C> {
    fn read8(&mut self, _: &(), address: u32) -> Result<u8, BusError> {
        self.read(address, AccessWidth::Byte)
            .map(|value| value as u8)
    }

    fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        self.read(address, AccessWidth::HalfWord)
            .map(|value| value as u16)
    }

    fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
        self.read(address, AccessWidth::Word)
    }

    fn write8(&mut self, _: &(), address: u32, value: u8) -> Result<(), BusError> {
        self.write(address, AccessWidth::Byte, value as u32)
    }

    fn write16(&mut self, _: &(), address: u32, value: u16) -> Result<(), BusError> {
        self.write(address, AccessWidth::HalfWord, value as u32)
    }

    fn write32(&mut self, _: &(), address: u32, value: u32) -> Result<(), BusError> {
        self.write(address, AccessWidth::Word, value)
    }

    fn fetch16_fast(&self, _: &(), address: u32) -> Option<u16> {
        if address & 1 != 0 {
            return None;
        }
        self.peek(address, 2).map(|x| x as u16)
    }

    fn probe(
        &self,
        _: &(),
        address: u32,
        width: AccessWidth,
        _: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(address, width).map(|_| ())
    }
}

macro_rules! restore_noop {
    ($($component:ident $(<$chip:ident>)?),+ $(,)?) => {
        $(impl $(<$chip: F4Chip>)? mimop::state::RestoreState for $component $(<$chip>)? {
            fn validate_restored(&self) -> Result<(), mimop::state::StateError> { Ok(()) }
            fn rebuild_caches(&mut self) {}
        })+
    };
}

restore_noop!(
    F4Rcc<C>,
    FlashInterface,
    F4Dbgmcu<C>,
    Syscfg,
    Exti,
    F4Pwr<C>
);

impl<C: F4Chip> mimop::state::RestoreState for Stm32f4Bus<C> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if !self.can.valid(if C::NAME == "Stm32f446" { 2 } else { 0 }) {
            return Err(mimop::state::StateError::InvalidState("bxCAN".into()));
        }
        self.usb.host.validate_restored()?;
        if !self.rtc.clock.valid(self.now)
            || !self.rtc.rtc.valid()
            || !self.usb.device.valid_for(C::OTG_FS)
            || !self.valid_saved_state()
        {
            return Err(mimop::state::StateError::InvalidState(format!(
                "{}Bus state",
                C::NAME
            )));
        }
        let Self {
            enabled_mask: _,
            auxiliary: _,
            flash: _,
            sram: _,
            rcc,
            debug_hold: _,
            last_watchdog_reset: _,
            rtc: _,
            fmc: _,
            crc: _,
            iwdg: _,
            wwdg: _,
            can: _,
            usb: _,
            flash_if,
            gpio,
            usart,
            ports,
            pin_tx: _,
            dbg,
            syscfg,
            exti,
            stopped: _,
            pwr,
            tim,
            timer_requests: _,
            dma,
            dma_servicing: _,
            dma_order: _,
            dma_irq_dirty: _,
            dma_irq_active: _,
            request_event: _,
            tim_events: _,
            next_event: _,
            events_dirty: _,
            boundary_generation: _,
            tim_irq_dirty: _,
            tim_irq_active: _,
            serial_irq_dirty: _,
            serial_irq_active: _,
            exti_sample_dirty: _,
            exti_irq_dirty: _,
            irq_sample_mask: _,
            attention: _,
            now: _,
            usart_events: _,
            reset: _,
            pad_edges: _,
            dac: _,
            adc: _,
            multi: _,
            extra_adc: _,
            adc_irq_dirty: _,
            adc_irq_active: _,
            analog_timers: _,
            analog_exti: _,
            next_adc_event: _,
            adc_deadline_dirty: _,
            timer_routes: _,
            timer_pin_masks: _,
            timer_channel_masks: _,
            timer_routed_mask: _,
            capture_pin_masks: _,
        } = self;
        macro_rules! check { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::validate_restored($item)?;)+ }; }
        check!(rcc, ports.as_ref(), flash_if, dbg, syscfg, exti, pwr);
        for component in gpio {
            mimop::state::RestoreState::validate_restored(component)?;
        }
        for component in usart {
            mimop::state::RestoreState::validate_restored(component)?;
        }
        for component in tim {
            mimop::state::RestoreState::validate_restored(component)?;
        }
        for component in dma {
            mimop::state::RestoreState::validate_restored(component)?;
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        let Self {
            enabled_mask: _,
            auxiliary: _,
            flash: _,
            sram: _,
            rcc,
            debug_hold: _,
            last_watchdog_reset: _,
            rtc: _,
            fmc: _,
            crc: _,
            iwdg: _,
            wwdg: _,
            can: _,
            usb: _,
            flash_if,
            gpio,
            usart,
            ports,
            pin_tx: _,
            dbg,
            syscfg,
            exti,
            stopped: _,
            pwr,
            tim,
            timer_requests: _,
            dma,
            dma_servicing: _,
            dma_order: _,
            dma_irq_dirty: _,
            dma_irq_active: _,
            request_event: _,
            tim_events: _,
            next_event: _,
            events_dirty: _,
            boundary_generation: _,
            tim_irq_dirty: _,
            tim_irq_active: _,
            serial_irq_dirty: _,
            serial_irq_active: _,
            exti_sample_dirty: _,
            exti_irq_dirty: _,
            irq_sample_mask: _,
            attention: _,
            now: _,
            usart_events: _,
            reset: _,
            pad_edges: _,
            dac: _,
            adc: _,
            multi: _,
            extra_adc: _,
            adc_irq_dirty: _,
            adc_irq_active: _,
            analog_timers: _,
            analog_exti: _,
            next_adc_event: _,
            adc_deadline_dirty: _,
            timer_routes: _,
            timer_pin_masks: _,
            timer_channel_masks: _,
            timer_routed_mask: _,
            capture_pin_masks: _,
        } = self;
        macro_rules! rebuild { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::rebuild_caches($item);)+ }; }
        rebuild!(rcc, ports.as_mut(), flash_if, dbg, syscfg, exti, pwr);
        for component in gpio {
            mimop::state::RestoreState::rebuild_caches(component);
        }
        for component in usart {
            mimop::state::RestoreState::rebuild_caches(component);
        }
        for component in tim {
            mimop::state::RestoreState::rebuild_caches(component);
        }
        for component in dma {
            mimop::state::RestoreState::rebuild_caches(component);
        }
        self.timer_requests.rebuild_inputs(&self.tim);
        self.restore_caches();
        self.usb.host.rebuild_caches();
        self.schedule_usb();
        self.can_changed();
        self.refresh_links();
    }
}
#[cfg(test)]
mod exti_edge_tests {
    use super::*;
    use crate::{gpio::reg as gpio, tim::reg as tim};

    #[test]
    fn arming_after_unobserved_pwm_edges_uses_the_current_latch() {
        let mut bus = Stm32f411Bus::new(None);
        bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
        bus.write32(&(), m::RCC_BASE + 0x40, 1).unwrap();
        bus.write32(&(), m::GPIOA_BASE + gpio::AFRL, 1 << 20)
            .unwrap();
        bus.write32(&(), m::GPIOA_BASE + gpio::MODER, 2 << 10)
            .unwrap();
        bus.write32(&(), m::TIM2_BASE + tim::ARR, 9).unwrap();
        bus.write32(&(), m::TIM2_BASE + tim::CCR1, 4).unwrap();
        bus.write32(&(), m::TIM2_BASE + tim::CCMR1, 6 << 4).unwrap();
        bus.write32(&(), m::TIM2_BASE + tim::CCER, 1).unwrap();
        bus.write32(&(), m::TIM2_BASE + tim::CR1, 1).unwrap();
        bus.set_now(Tick(22)); // PA5 is high after several complete PWM periods.
        bus.write32(&(), m::EXTI_BASE + 0x08, 1 << 5).unwrap();
        bus.sample_exti(); // The next instruction boundary sees no new edge.
        assert_eq!(bus.exti.read(0x14) & (1 << 5), 0);
        bus.set_now(Tick(29)); // The falling edge at 24 is not armed.
        assert_eq!(bus.exti.read(0x14) & (1 << 5), 0);
        bus.set_now(Tick(30));
        assert_eq!(bus.exti.read(0x14) & (1 << 5), 1 << 5);
    }
}

#[cfg(test)]
mod poll_tests {
    // RM0390 DBGMCU_APB1_FZ and DBGMCU_APB2_FZ. Freeze is per timer.
    #[test]
    fn freeze_basic_and_advanced_timers() {
        let mut bus = crate::f446::Stm32f446Bus::new(None);
        for (a, v) in [
            (m::RCC_BASE + 64, 48),
            (m::RCC_BASE + 68, 2),
            (m::DBGMCU_BASE + 8, 16),
            (m::DBGMCU_BASE + 12, 2),
        ] {
            bus.write32(&(), a, v).unwrap();
        }
        for base in [m::TIM6_BASE, m::TIM7_BASE, m::TIM8_BASE] {
            bus.write32(&(), base + 44, 99).unwrap();
            bus.write32(&(), base, 1).unwrap();
        }
        bus.set_now(Tick(5));
        bus.debug_watchdogs(Tick(5), true);
        bus.set_now(Tick(17));
        bus.debug_watchdogs(Tick(17), false);
        bus.set_now(Tick(19));
        for (base, cnt) in [(m::TIM6_BASE, 7), (m::TIM7_BASE, 19), (m::TIM8_BASE, 7)] {
            assert_eq!(bus.read32(&(), base + 36), Ok(cnt));
        }
    }

    use super::*;
    use mimop_cortex_m::v7m::bus::PollBus;

    #[test]
    fn poll_value_matches_cpu_reads_for_every_listed_register_and_lane() {
        // RM0383 §§8.4, 9.5, 13.4, 19.6; reset images and writable masks
        // are cross-checked against the ST SVD in tests/svd_conformance.rs.
        let mut bus = Stm32f411Bus::new(None);
        bus.write32(&(), m::RCC_BASE + 0x30, (1 << 22) | (1 << 21) | 0x1f)
            .unwrap();
        bus.write32(&(), m::RCC_BASE + 0x40, (1 << 28) | (1 << 17) | 0x1f)
            .unwrap();
        bus.write32(&(), m::RCC_BASE + 0x44, (1 << 21) | (1 << 5) | (1 << 4) | 1)
            .unwrap();
        let mut registers = Vec::new();
        for id in crate::spi::SpiId::ALL {
            registers.push(id.base() + crate::spi::reg::SR);
        }
        for id in crate::i2c::I2cId::ALL {
            for offset in [20, 24] {
                assert!(!bus.is_poll_register(id.base() + offset, AccessWidth::Word));
            }
        }
        for tim in TimId::ALL {
            for offset in (0..=crate::tim::reg::OR).step_by(4) {
                if offset != crate::tim::reg::EGR {
                    registers.push(tim.base() + offset);
                }
            }
        }
        for usart in UsartId::F411 {
            for offset in [0, 8, 12, 16, 20] {
                registers.push(usart.base() + offset);
            }
        }
        for gpio in [
            m::GPIOA_BASE,
            m::GPIOB_BASE,
            m::GPIOC_BASE,
            m::GPIOD_BASE,
            m::GPIOE_BASE,
            m::GPIOH_BASE,
        ] {
            registers.extend([gpio + 0x10, gpio + 0x14]);
        }
        registers.extend([
            m::RCC_BASE,
            m::RCC_BASE + 4,
            m::RCC_BASE + 8,
            m::PWR_BASE + 4,
            m::FLASH_INTERFACE_BASE,
        ]);
        for dma in [m::DMA1_BASE, m::DMA2_BASE] {
            registers.extend([dma, dma + 4]);
            for stream in 0..8 {
                registers.extend([dma + 0x10 + stream * 0x18, dma + 0x14 + stream * 0x18]);
            }
        }
        for base in registers {
            for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
                let n = mimop::bus::width_bytes(width);
                for lane in (0..4).step_by(n as usize) {
                    let address = base + lane;
                    let expected = bus.read(address, width).unwrap();
                    if let Some(reason) = bus.take_unsupported() {
                        assert!(reason.contains("word access"));
                        assert!(!bus.is_poll_register(address, width));
                        assert!(bus.poll_value(address, width, Tick(0)).is_none());
                        continue;
                    }
                    let (value, _) = bus
                        .poll_value(address, width, Tick(0))
                        .unwrap_or_else(|| panic!("{address:#x} {width:?}"));
                    assert!(
                        bus.is_poll_register(address, width),
                        "{address:#x} {width:?}"
                    );
                    assert_eq!(value, expected, "{address:#x} {width:?}");
                }
            }
        }
        assert!(
            bus.poll_value(m::USART2_BASE + 4, AccessWidth::Word, Tick(0))
                .is_none()
        );
        assert!(
            bus.poll_value(m::TIM2_BASE + 0x14, AccessWidth::Word, Tick(0))
                .is_none()
        );
    }
    #[test]
    fn rejects_bad_state_geometry_and_timer_divider() {
        use mimop::state::StateError;
        let mut state = crate::system::Stm32f411System::new(None)
            .to_state()
            .unwrap();
        state.bus.sram.pop();
        assert!(matches!(
            crate::system::Stm32f411System::from_state(state),
            Err(StateError::InvalidState(_))
        ));
        let mut state = crate::system::Stm32f411System::new(None)
            .to_state()
            .unwrap();
        state.bus.tim[0] = Tim::new(TimId::Two);
        assert!(matches!(
            crate::system::Stm32f411System::from_state(state),
            Err(StateError::InvalidState(_))
        ));
    }
}

#[cfg(test)]
mod irq_cache_tests {
    use super::*;

    #[test]
    fn irq_mask_rearms_asserted_sources_and_restores_dirty_sources() {
        let mut bus = Stm32f411Bus::new(None);
        assert_eq!(bus.irq_sample_mask(), IRQ_ALL);
        bus.tim_irq_dirty = 0;
        bus.tim_irq_active = 1;
        let mut lines = Vec::new();
        assert!(bus.sample_irq_group(IRQ_TIM, |irq, high| lines.push((irq, high))));
        assert_eq!(lines, [(24, true)]);
        bus.invalidate_tim_deadline(TimId::Nine.index());
        assert!(!bus.sample_irq_group(IRQ_TIM, |irq, high| lines.push((irq, high))));
        assert_eq!(lines, [(24, true), (24, false)]);
        bus.finish_irq_sample(0);
        bus.invalidate_adc_deadline();
        assert_eq!(bus.irq_sample_mask(), IRQ_ADC);
        bus.restore_caches();
        assert_eq!(bus.irq_sample_mask(), IRQ_ALL);
    }
}

fn dac_trigger(cr: u32) -> Option<mimop_stm32_common::ip::dac::Trigger> {
    use crate::tim::TimId::*;
    use mimop_stm32_common::ip::dac::Trigger::*;
    if cr & 4 == 0 {
        return Some(Direct);
    }
    Some(match cr >> 3 & 7 {
        7 => Software,
        6 => Exti9,
        n => Timer([Six, Eight, Seven, Five, Two, Four][n as usize] as usize),
    })
}
