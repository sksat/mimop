//! STM32F103C8 memory and MMIO (RM0008 Rev 21 §3.3 Table 3).
//! USART reads have whole-register
//! side effects. TX drives idle high and routes frames at completion, RX at enqueue.
//! One tick is one HCLK cycle (§7.2). SCS and bit-band translation belong to the CPU.
mod can;
mod converters;
mod usb;
use mimop_stm32_common::ip::{usb_fs::Device, usb_link::Link};
mod dma;
mod rtc;
mod spi_i2c;
use crate::adc::{self, Adc};
use spi_i2c::{Devices, Instance};
mod timers;
use crate::{
    af::Signal,
    afio::Afio,
    dbgmcu::Dbgmcu,
    exti::Exti,
    flash_interface::FlashInterface,
    gpio::{GpioPort, PinDrive, PinMode, PortId},
    memory_map as m,
    pwr::Pwr,
    rcc::{self, PeripheralId, Rcc},
    tim::{Tim, TimId, reg as tim_reg},
    usart::{self, Usart, UsartId},
};
use mimop::{
    bus::{AccessWidth, BusAccessKind, BusAccessor, BusError},
    time::Tick,
};
use mimop_stm32_common::boundary::{Deadlines, earliest, sample_lines};
use mimop_stm32_common::ip::dma_channel::ChannelDma;
use std::cell::Cell;
use std::ops::{Deref, DerefMut};

fn default_events_dirty() -> Cell<bool> {
    Cell::new(true)
}

// One dirty bit per retained vector, with a single bit for the EXTI group.
const EXTI: u32 = 1;
const FLASH: u32 = 1 << 1;
const RCC: u32 = 1 << 2;
const USB: u32 = 1 << 3;
const ADC: u32 = 1 << 4;
const USART: u32 = 7 << 5;
const DMA: u32 = 127 << 8;
const TIMER: u32 = 127 << 16;
const ALL_LINES: u32 = EXTI | FLASH | RCC | USB | ADC | USART | DMA | TIMER;

type PadState = Option<(u16, [PinDrive; 16])>;
fn access_lanes(address: u32, width: AccessWidth) -> (usize, u32) {
    let byte_count = match width {
        AccessWidth::Byte => 1,
        AccessWidth::HalfWord => 2,
        AccessWidth::Word => 4,
    };
    let low_mask = u32::MAX >> (32 - byte_count * 8);
    (byte_count, low_mask << ((address & 3) * 8))
}

fn read_bytes(bytes: &[u8], offset: usize, count: usize) -> u32 {
    let mut word = [0; 4];
    word[..count].copy_from_slice(&bytes[offset..offset + count]);
    u32::from_le_bytes(word)
}

#[derive(Clone, Copy)]
enum Target {
    Flash,
    Sram(usize),
    Rcc(u32),
    FlashIf(u32),
    Gpio(usize, u32),
    Tim(usize, u32),
    Adc(usize, u32),
    Dma(u32),
    Serial(Instance, u32),
    Usart(usize, u32),
    Rtc,
    Crc,
    Iwdg(u32),
    Wwdg(u32),
    Can(u32),
    Usb(u16),
    Dbg(u32),
    Afio(u32),
    Pwr(u32),
    Exti(u32),
}
use mimop_stm32_common::bus::Register;
impl Target {
    fn register(&self, address: u32) -> Register {
        use Register::*;
        use Target::*;
        let off = address & 0x3fc;
        match self {
            // RM0008 §§5.4, 13.4, 18.4, 19.4, 20.6, 23.5, 25.5–27.6.
            Crc | Can(_) => WordOnly,
            Serial(Instance::Spi(_), _) if off == 12 => Native,
            Serial(Instance::I2c(_), _) if off == 16 => Native,
            Usart(..) if off == 4 => Native,
            Serial(..) | Usart(..) | Tim(..) | Pwr(_) | Rtc | Iwdg(_) | Wwdg(_) => ApbHalf,
            Gpio(..) | Afio(_) | Exti(_) | Adc(..) => Apb,
            _ => Native,
        }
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

/// Owns flash, SRAM, and the modelled STM32F103 peripheral banks.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Stm32f103Bus {
    flash: Vec<u8>,
    sram: Vec<u8>,
    rcc: Rcc,
    #[serde(skip)]
    debug_hold: bool,
    #[serde(skip)]
    pub(crate) last_watchdog_reset: Option<(&'static str, Tick)>,
    rtc: Box<rtc::Backup>,
    crc: mimop_stm32_common::ip::crc::Crc,
    pub(crate) iwdg: mimop_stm32_common::ip::iwdg::Iwdg,
    pub(crate) can: Box<mimop_stm32_common::ip::bxcan::BxCan>,
    usb: Box<Link<Device>>,
    #[serde(skip)]
    dirty_lines: u32,
    pub(crate) wwdg: mimop_stm32_common::ip::wwdg::Wwdg,
    flash_if: FlashInterface,
    gpio: [GpioPort; 5],
    pub(crate) tim: [Tim; 4],
    timer_requests: mimop_stm32_common::ip::tim::TimDmaRequests<4>,
    #[serde(skip)]
    timer_outputs: [[bool; 7]; 4],
    #[serde(skip)]
    timer_due: Cell<Option<Tick>>,
    #[serde(skip)]
    timers_dirty: Cell<bool>,
    #[serde(skip)]
    tim_events: Deadlines<4>,
    #[serde(skip)]
    usart_rtc_events: Deadlines<4>,
    #[serde(skip)]
    gates: u32,
    #[serde(skip)]
    can_clocked: bool,
    #[serde(skip)]
    watchdog_idle: bool,
    #[serde(skip)]
    captures: timers::CaptureRoutes,
    #[serde(skip)]
    levels: [u16; 5],
    dma: ChannelDma<7>,
    #[serde(skip)]
    dma_servicing: bool,
    dma_due: Option<Tick>,
    adc: [Adc; 2],
    internal: mimop_stm32_common::ip::adc::Internal,
    analog: [Option<u32>; 10],
    devices: Devices,
    usart: [Usart; 3],
    pin_tx: [[Vec<usart::TxFrame>; 16]; 5],
    dbg: Dbgmcu,
    afio: Afio,
    pub(crate) stopped: bool,
    pwr: Pwr,
    exti: Exti,
    #[serde(rename = "unsupported")]
    attention: mimop::op_limits::BusAttention,
    now: Tick,
    #[serde(skip)]
    read_generation: u64,
    #[serde(skip)]
    next_event: Cell<Option<Tick>>,
    #[serde(skip, default = "default_events_dirty")]
    events_dirty: Cell<bool>,
    #[serde(skip)]
    pad_edges: Option<Vec<PadEdge>>,
}

/// Mutable RCC view that propagates clock and reset changes when released.
pub struct RccGuard<'a> {
    bus: &'a mut Stm32f103Bus,
}

/// Mutable GPIO view that applies AF routing changes when released.
pub struct GpioMut<'a> {
    bus: &'a mut Stm32f103Bus,
    index: usize,
    before: PadState,
    pa0_high: bool,
    modes: [u32; 2],
}

impl GpioMut<'_> {
    pub fn set_external(&mut self, pin: usize, level: Option<bool>) {
        let changed = pin < 16 && self.bus.gpio[self.index].external_inputs()[pin] != level;
        self.bus.gpio[self.index].set_external(pin, level);
        if changed {
            self.bus.spi_external(self.index * 16 + pin);
        }
        if changed && let Some(id) = self.bus.routed_rx(PortId::ALL[self.index], pin) {
            let high = self.bus.gpio[self.index].pad_levels() & (1 << pin) != 0;
            let now = self.bus.now;
            self.bus.usart_mut(id).rx_pad(high, now);
        }
    }
}
impl Deref for GpioMut<'_> {
    type Target = GpioPort;
    fn deref(&self) -> &GpioPort {
        &self.bus.gpio[self.index]
    }
}

impl DerefMut for GpioMut<'_> {
    fn deref_mut(&mut self) -> &mut GpioPort {
        &mut self.bus.gpio[self.index]
    }
}

impl Drop for GpioMut<'_> {
    fn drop(&mut self) {
        if self.index == PortId::A.index()
            && !self.pa0_high
            && self.bus.pwr.read(4) & 256 != 0
            && self.bus.pa0_high()
        {
            self.bus.pwr.wake();
        }
        let mode_change = self.modes != self.bus.gpio_modes(self.index);
        self.bus.finish_gpio(self.index, self.before, mode_change);
        if mode_change && self.bus.can_clocked {
            self.bus.schedule_can();
        }
    }
}

impl RccGuard<'_> {
    /// Write RCC register lanes and apply clock and reset effects immediately.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        self.bus.write_rcc(offset, value, lanes);
    }
}

impl Deref for RccGuard<'_> {
    type Target = Rcc;
    fn deref(&self) -> &Rcc {
        &self.bus.rcc
    }
}

impl DerefMut for RccGuard<'_> {
    fn deref_mut(&mut self) -> &mut Rcc {
        &mut self.bus.rcc
    }
}

impl Drop for RccGuard<'_> {
    fn drop(&mut self) {
        self.bus.refresh_rcc();
        self.bus.schedule_usb();
        self.bus.schedule_can();
    }
}

impl Stm32f103Bus {
    /// Construct an erased-flash, zero-SRAM machine with optional HSE.
    pub fn new(hse_hz: Option<u32>) -> Self {
        let mut bus = Self {
            flash: vec![0xff; m::FLASH_SIZE as usize],
            sram: vec![0; m::SRAM_SIZE as usize],
            debug_hold: false,
            last_watchdog_reset: None,
            rtc: Default::default(),
            crc: Default::default(),
            iwdg: mimop_stm32_common::ip::iwdg::Iwdg::new(mimop_stm32_common::ip::iwdg::F1),
            can: Box::new(mimop_stm32_common::ip::bxcan::BxCan::new(1)),
            usb: Box::new(Link::new(Device::default(), true)),
            dirty_lines: ALL_LINES,
            wwdg: mimop_stm32_common::ip::wwdg::Wwdg::new(mimop_stm32_common::ip::wwdg::F1),
            rcc: Rcc::new(hse_hz),
            flash_if: FlashInterface::new(),
            gpio: PortId::ALL.map(GpioPort::new),
            timer_requests: Default::default(),
            tim: TimId::ALL.map(Tim::new),
            timer_outputs: Default::default(),
            timer_due: Cell::new(None),
            timers_dirty: Cell::new(true),
            tim_events: Default::default(),
            usart_rtc_events: Default::default(),
            gates: 0,
            can_clocked: false,
            watchdog_idle: false,
            captures: Default::default(),
            levels: [0; 5],
            dma: ChannelDma::new(),
            dma_servicing: false,
            dma_due: None,
            adc: [Adc::new(false), Adc::new(true)],
            internal: Default::default(),
            analog: [None; 10],
            devices: Devices::new(),
            usart: std::array::from_fn(|_| Usart::new()),
            pin_tx: Default::default(),
            dbg: Dbgmcu::new(),
            afio: Afio::new(),
            stopped: false,
            pwr: Pwr::default(),
            exti: Exti::new(),
            now: Tick(0),
            read_generation: 0,
            next_event: Cell::new(None),
            events_dirty: default_events_dirty(),
            pad_edges: None,
            attention: Default::default(),
        };
        bus.refresh_rcc();
        bus
    }
    pub(crate) fn inherit_analog(&mut self, old: &Self) {
        self.internal = old.internal;
        self.analog = old.analog;
    }
    pub(crate) fn auxiliary_voltage(&self, ch: u8) -> Option<u32> {
        self.internal.get(ch)
    }
    // A core reset preserves firmware and host-side wires, including queued input.
    pub(crate) fn rebuilt_for_reset(
        &mut self,
        hse_hz: Option<u32>,
        now: Tick,
        cause: mimop_stm32_common::ip::ResetCause,
    ) -> Self {
        let mut fresh = Self::new(hse_hz);
        fresh.inherit_analog(self);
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
        for id in UsartId::ALL {
            fresh.usart[id.index()].inherit_wire_input(&mut self.usart[id.index()]);
        }
        fresh.set_now(now);
        self.sync_rtc();
        fresh.rtc = std::mem::take(&mut self.rtc);
        fresh.rtc.reset_interface();
        fresh.bind_rtc();
        fresh.inherit_devices(self);
        fresh.sample_exti();
        if fresh.flash_if.read(crate::flash_interface::reg::OBR) & 4 == 0 {
            fresh.write_iwdg(0, 0xcccc, !0);
        }
        fresh
    }

    // Only registers whose repeated reads are idempotent can participate in a
    // polling proof. A real SR read has already armed the SR/DR clear sequence.
    fn poll_target(&self, address: u32, width: AccessWidth) -> Option<Target> {
        let t = self.check(address, width).ok()?;
        let allowed = match t {
            Target::Tim(_, o) => matches!(o & !3, tim_reg::SR | tim_reg::CNT | tim_reg::CR1),
            Target::Adc(_, o) => matches!(o & !3, adc::reg::SR | adc::reg::CR2),
            Target::Dma(o) => o & !3 == 0,
            Target::Usart(_, o) => matches!(
                o & !3,
                usart::reg::SR
                    | usart::reg::BRR
                    | usart::reg::CR1
                    | usart::reg::CR2
                    | usart::reg::CR3
            ),
            Target::Gpio(_, o) => matches!(o & !3, crate::gpio::reg::IDR | crate::gpio::reg::ODR),
            Target::Rcc(o) => matches!(
                o & !3,
                rcc::reg::CR | rcc::reg::CFGR | rcc::reg::BDCR | rcc::reg::CSR
            ),
            Target::FlashIf(o) => o & !3 == crate::flash_interface::reg::ACR,
            _ => false,
        };
        allowed.then_some(t)
    }
}

impl mimop_cortex_m::v7m::bus::PollBus for Stm32f103Bus {
    type Chip = crate::chip::Stm32f103;
    fn peek(&self, address: u32, width: usize) -> Option<u32> {
        self.peek(address, width)
    }
    fn next_event(&self) -> Option<Tick> {
        self.next_event()
    }

    fn is_poll_register(&self, address: u32, width: AccessWidth) -> bool {
        self.poll_target(address, width).is_some()
    }

    fn poll_value(&self, address: u32, width: AccessWidth, now: Tick) -> Option<(u32, Tick)> {
        let target = self.poll_target(address, width)?;
        let polled = match target {
            Target::Tim(i, o) if o & !3 == tim_reg::SR => self.tim[i].flag_deadline().ok()?,
            Target::Tim(i, o) if o & !3 == tim_reg::CNT => self.tim[i].counter_deadline().ok()?,
            _ => None,
        };
        let deadline = self
            .next_event()
            .into_iter()
            .chain(polled)
            .min()
            .unwrap_or(Tick(u64::MAX));
        if deadline <= now {
            return None;
        }
        let (_, lanes) = access_lanes(address, width);
        let word = match target {
            _ if !self.enabled(target) => 0,
            Target::Adc(i, o) => self.adc[i].peek(o & !3),
            Target::Tim(i, o) => self.tim[i].clone().read(o & !3, now),
            Target::Dma(o) => self.dma.read(o & !3),
            Target::Usart(i, o) => self.usart[i].clone().read(o & !3, now),
            Target::Gpio(i, o) => self.gpio[i].clone().read_lanes(o & !3, lanes),
            Target::Rcc(o) => self.rcc.read(o & !3),
            Target::FlashIf(o) => self.flash_if.read(o & !3),
            _ => unreachable!(),
        };
        Some(((word & lanes) >> ((address & 3) * 8), deadline))
    }
}

impl Stm32f103Bus {
    /// Load firmware bytes relative to main flash base.
    pub fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.flash[offset..offset + bytes.len()].copy_from_slice(bytes)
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
        let (bytes, offset) = if address < m::FLASH_SIZE {
            (&self.flash, address as usize)
        } else if (m::FLASH_BASE..m::FLASH_BASE + m::FLASH_SIZE).contains(&address) {
            (&self.flash, (address - m::FLASH_BASE) as usize)
        } else if (m::SRAM_BASE..m::SRAM_BASE + m::SRAM_SIZE).contains(&address) {
            (&self.sram, (address - m::SRAM_BASE) as usize)
        } else {
            return None;
        };
        (width <= 4 && offset.checked_add(width)? <= bytes.len())
            .then(|| read_bytes(bytes, offset, width))
    }

    /// Earliest timer, ADC, DMA or serial deadline.
    pub fn next_event(&self) -> Option<Tick> {
        if self.events_dirty.get() {
            return self.refresh_event_cache();
        }
        self.next_event.get()
    }

    fn refresh_event_cache(&self) -> Option<Tick> {
        if self.stopped {
            let due =
                mimop_stm32_common::power::deadline(self.rtc.clock.next, self.iwdg.deadline());
            self.next_event.set(due);
            self.events_dirty.set(false);
            return due;
        }
        if self.timers_dirty.replace(false) {
            self.timer_due.set(self.timer_deadline());
        }
        self.usart_rtc_events.refresh(|i| {
            if i == self.usart.len() {
                self.rtc.clock.next
            } else {
                self.usart[i].next_event()
            }
        });
        let next = self
            .usart_rtc_events
            .next()
            .into_iter()
            .chain(self.devices.events.next())
            .chain(self.timer_due.get())
            .chain(self.adc.iter().filter_map(Adc::next_event))
            .chain(self.dma_due)
            .chain(self.flash_if.deadline())
            .chain(self.iwdg.deadline().map(Tick))
            .chain(self.usb.due)
            .chain(if self.can_clocked {
                self.can.due()
            } else {
                None
            })
            .chain(self.wwdg.deadline().map(Tick))
            .chain(self.timer_requests.deadline(self.now))
            .min();
        self.next_event.set(next);
        self.events_dirty.set(false);
        next
    }

    pub(crate) fn standby(&self) -> bool {
        self.stopped && self.pwr.read(0) & 2 != 0
    }
    pub(crate) fn low_power_reset(&self) -> bool {
        self.flash_if.read(crate::flash_interface::reg::OBR)
            & (8 << u32::from(self.pwr.read(0) & 2 != 0))
            == 0
    }
    pub(crate) fn enter_stop(&mut self) -> Result<(), &'static str> {
        if self.flash_if.deadline().is_some() {
            return Err("STM32F103 SLEEPDEEP during FLASH_SR.BSY");
        }
        if self.devices.events.next().is_some() || self.usb.due.is_some() {
            return Err("STM32F103 SLEEPDEEP with active SPI/I2C or USB transfer");
        }
        self.sync(self.now);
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
        for a in &mut self.adc {
            a.freeze(dt);
        }
        if let Some(due) = &mut self.dma_due {
            due.0 = due.0.saturating_add(dt);
        }
        if self.rtc.clock.next.is_some_and(|t| t <= now) {
            self.sync_rtc();
        }
        if self.rtc.compare() {
            self.pwr.wake();
        }
        if self.iwdg.deadline().is_some_and(|t| t <= now.0) {
            self.sync_watchdogs(now);
        }
        self.pwr.read(4) & 1 != 0
    }
    pub(crate) fn resume_stop(&mut self) {
        self.sync_rtc();
        self.stopped = false;
        self.rcc.wake();
        self.bind_rtc();
        self.sync_watchdogs(self.now);
        self.invalidate_timers();
        self.usart_rtc_events.invalidate_all();
        self.refresh_rcc();
    }
    pub fn now(&self) -> Tick {
        self.now
    }
    /// Advance HCLK time, servicing only deadlines reached by this tick.
    pub fn set_now(&mut self, now: Tick) {
        self.advance_to(now);
    }

    pub(crate) fn advance_to(&mut self, now: Tick) -> bool {
        if now < self.now {
            return false;
        }
        let deadline = self.next_event();
        self.now = now;
        let due = deadline.is_some_and(|event| now >= event);
        if due {
            self.service_due_events(now);
        }
        due
    }

    /// Canonicalize lazy peripheral state without introducing a DMA service point.
    pub fn sync(&mut self, now: Tick) {
        if now >= self.now {
            self.set_now(now);
            self.sync_timers();
            for u in &mut self.usart {
                u.sync(now);
            }
            self.route_completed_tx();
            self.sample_exti();
        }
    }

    fn service_due_events(&mut self, now: Tick) {
        // A large host step must not coalesce RXNE pulses or PWM edges.
        while let Some(due) = self.next_event().filter(|&t| t <= now) {
            if !self.watchdog_idle {
                self.sync_watchdogs(due);
            }
            self.now = due;
            if self.rtc.clock.next == Some(due) {
                self.sync_rtc();
            }
            if self.can_clocked && self.can.due() == Some(due) {
                self.can.service(due.0);
                self.can_changed();
            }
            if self.usb.due == Some(due) {
                self.usb.step();
                self.schedule_usb();
            }
            let flash_done = self.flash_if.deadline() == Some(due);
            if flash_done {
                self.flash_if.complete(&mut self.flash);
                self.dirty_lines |= FLASH;
            }
            self.events_dirty.set(true);
            // A frame ending on a PWM edge belongs to the old selection.
            let spi_i2c = self.service_serial();
            if self.timer_due.get() == Some(due) {
                self.service_timers();
            }
            let serial = self.usart_rtc_events.next() == Some(due);
            if serial {
                for i in 0..self.usart.len() {
                    if self.usart_rtc_events.at(i) == Some(due) {
                        self.invalidate_usart(i);
                        self.usart[i].sync(due);
                        if self.usart[i].flow_enabled() || self.usart[i].clock_level().is_some() {
                            self.serial_pads();
                        }
                    }
                }
                self.route_completed_tx();
            }
            let dma = flash_done || self.dma_due == Some(due);
            let adc_request = self.service_adc();
            if serial || spi_i2c || dma || adc_request || self.timer_requests.pending() {
                self.service_dma(dma);
            }
        }
        self.now = now;
    }
    fn route_completed_tx(&mut self) {
        for id in UsartId::ALL {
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

        self.set_now(now);
        self.usart_mut(id).inject_rx(data, now);
        self.service_dma(false);
        true
    }

    /// Inject a frame only through a configured USART RX alternate function.
    pub fn push_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, at: Tick) -> bool {
        let Some(id) = self.routed_rx(port, pin) else {
            return false;
        };
        let at = at.max(self.now);
        let accepted = self.usart_mut(id).push_rx(data, at);
        self.service_dma(false);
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
        let at = at.max(self.now);
        let accepted = self.usart_mut(id).push_rx_error(data, error, at);
        self.service_dma(false);
        accepted
    }

    pub(crate) fn serial_output(&self, port: PortId, pin: usize) -> Option<bool> {
        use PortId::*;
        use UsartId::*;
        if let Some(id) = self.routed(port, pin, crate::af::Signal::Tx) {
            return self.usart(id).tx_pad_at(self.now);
        }
        let map = self.afio.read(crate::afio::reg::MAPR);
        let id = match (port, pin) {
            (A, 8) => One,
            (A, 4) if map & 8 == 0 => Two,
            (B, 12) if map & 48 == 0 => Three,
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
        let id = crate::af::route(port, pin, signal, &self.afio)?;
        if port.capabilities().pads & (1 << pin) == 0 {
            return None;
        }
        match (signal, self.gpio(port).pin_mode(pin)) {
            (Signal::Tx, PinMode::OutputAf { .. })
            | (Signal::Rx, PinMode::InputFloating | PinMode::InputPull { .. }) => Some(id),
            _ => None,
        }
    }
    fn pad_snapshot(&self, index: usize) -> PadState {
        self.pad_edges
            .as_ref()
            .map(|_| (self.levels[index], self.gpio[index].drive()))
    }

    fn publish_pad_changes(&mut self, index: usize, before: PadState, tick: Tick) {
        self.refresh_cs(index);
        let Some((old_levels, old_drive)) = before else {
            return;
        };
        let new_levels = self.levels[index];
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

    fn snapshot(&self) -> [PadState; 5] {
        std::array::from_fn(|i| self.pad_snapshot(i))
    }
    fn gpio_modes(&self, i: usize) -> [u32; 2] {
        use crate::gpio::reg::{CRH, CRL};
        [CRL, CRH].map(|reg| self.gpio[i].config(reg))
    }

    fn serial_pads(&mut self) {
        let map = self.afio.read(crate::afio::reg::MAPR);
        let (p2, n2) = if map & 8 == 0 { (0, 0) } else { (3, 3) };
        let (p3, n3) = if map & 48 == 48 { (3, 11) } else { (1, 13) };
        for (i, p, n) in [(0, 0, 11), (1, p2, n2), (2, p3, n3)] {
            let g = &self.gpio[p];
            let high = matches!(
                g.pin_mode(n),
                PinMode::InputFloating | PinMode::InputPull { .. }
            ) && g.pad_levels() & (1 << n) != 0;
            if self.usart[i].sample_cts(high, self.now) {
                self.invalidate_usart(i);
            }
            if matches!(self.gpio[p].pin_mode(n + 1), PinMode::OutputAf { .. })
                && let Some(high) = self.usart[i].rts_high()
            {
                self.gpio[p].set_af_output(n + 1, Some(high));
            }
        }
        for (i, p, n) in [
            (0, 0, 8),
            (1, p2, n2 + 4),
            (
                2,
                match map & 48 {
                    16 => 2,
                    48 => 3,
                    _ => 1,
                },
                if map & 48 == 48 { 10 } else { 12 },
            ),
        ] {
            if matches!(self.gpio[p].pin_mode(n), PinMode::OutputAf { .. })
                && let Some(high) = self.usart[i].clock_level()
            {
                self.gpio[p].set_af_output(n, Some(high));
            }
        }
    }
    fn finish_gpio(&mut self, i: usize, before: PadState, mode_change: bool) {
        if let Some(reason) = self.gpio[i].unsupported() {
            self.attention.set_unsupported(reason.into());
        }
        if mode_change {
            self.reroute_ports();
            self.sync_timers();
            self.rebuild_timer_routes();
        }
        // The host guard also exposes AF and debug overrides. Restore ownership
        // even when the host left CRL and CRH alone.
        self.refresh_port(PortId::ALL[i]);
        self.serial_pads();
        self.sample_port(i, before, mode_change);
        if i == PortId::C.index() {
            self.sample_tamper();
        }
    }

    fn sample_port(&mut self, i: usize, before: PadState, mode_change: bool) {
        let levels = self.gpio[i].pad_levels();
        let changed = self.levels[i] ^ levels;
        self.levels[i] = levels;
        if mode_change || changed != 0 {
            if self.timer_requests.auxiliary_inputs() {
                self.timer_aux();
            }
            self.capture_inputs(i, (!mode_change).then_some(changed), false);
        }
        self.publish_pad_changes(i, before, self.now);
        if changed != 0 {
            let pending = self.exti.read(crate::exti::reg::PR);
            self.exti.sample_port(i, levels);
            if self.exti.read(crate::exti::reg::PR) != pending {
                self.dirty_lines |= EXTI;
            }
            self.adc_exti_events();
        }
    }

    fn refresh_port(&mut self, port: PortId) {
        let mut outputs = [None; 16];
        for id in TimId::ALL {
            let i = id.index();
            if !self.timer_outputs[i].contains(&true) {
                continue;
            }
            for (ch, (p, pin)) in crate::af::timer_drives(id, &self.afio).enumerate() {
                if p == port
                    && self.timer_outputs[i][ch]
                    && let Some(level) = self.tim[i].output(ch)
                    && outputs[pin].replace(level).is_some()
                {
                    self.attention.set_unsupported(format!(
                        "unsupported: multiple timers drive P{port:?}{pin}"
                    ));
                }
            }
        }
        let evcr = self.afio.read(crate::afio::reg::EVCR);
        for (pin, output) in outputs.into_iter().enumerate() {
            let tx = self
                .routed(port, pin, Signal::Tx)
                .filter(|&id| self.usart(id).tx_enabled());
            let gpio = &mut self.gpio[port.index()];
            gpio.set_af_output(pin, output.or(tx.map(|_| true)));
            gpio.set_forced_drive(pin, self.afio.debug_drive(port, pin));

            // EVENTOUT and clock outputs claim AF pads without synthesizing waveforms
            // (RM0008 §9.4.1, DS5319 Table 5). USART TX routes are pairwise disjoint.
            if !matches!(gpio.pin_mode(pin), PinMode::OutputAf { .. }) {
                continue;
            }
            let mut owner = tx.map(|id| match id {
                UsartId::One => "USART1 TX",
                UsartId::Two => "USART2 TX",
                UsartId::Three => "USART3 TX",
            });
            let mut claim = |name| {
                if let Some(other) = owner.replace(name) {
                    self.attention.set_unsupported(format!(
                        "unsupported: AFIO: {other} and {name} both drive P{port:?}{pin}"
                    ));
                }
            };
            if output.is_some() {
                claim("TIM channel");
            }
            if evcr == (0x80 | (port.index() as u32) << 4 | pin as u32) {
                claim("EVENTOUT");
            }
            if port == PortId::A && pin == 8 {
                if self.rcc.read(rcc::reg::CFGR) & (1 << 26) != 0 {
                    claim("RCC MCO");
                }
                if self.usart[0].tx_enabled()
                    && self.usart[0].config(usart::reg::CR2).unwrap_or(0) & (1 << 11) != 0
                {
                    claim("USART1 CK");
                }
            }
        }
    }
    fn refresh_pads(&mut self, before: [PadState; 5]) {
        self.sync_timers();
        self.rebuild_timer_routes();
        for p in PortId::ALL {
            self.refresh_port(p);
        }
        self.sample_exti();
        for (i, pad) in before.into_iter().enumerate() {
            self.capture_inputs(i, None, true);
            self.publish_pad_changes(i, pad, self.now);
        }
    }
    fn sample_exti(&mut self) {
        self.levels = self.gpio.each_ref().map(GpioPort::pad_levels);
        let pending = self.exti.read(crate::exti::reg::PR);
        self.exti.sample(&self.levels, &self.afio.exti_codes());
        if self.exti.read(crate::exti::reg::PR) != pending {
            self.dirty_lines |= EXTI;
        }
        self.adc_exti_events();
    }
    pub(crate) fn invalidate_irq_lines(&mut self) {
        self.devices.irq_dirty = 15;
        self.dirty_lines = ALL_LINES;
    }
    pub(crate) fn sample_io_lines(&mut self, nvic: &mut crate::nvic::Nvic) {
        if self.devices.irq_dirty != 0 {
            self.sample_devices(nvic);
        }
        let dirty = std::mem::take(&mut self.dirty_lines);
        if dirty == 0 {
            return;
        }
        if dirty & EXTI != 0 {
            let [tamper, rtc] = self.rtc.irqs();
            nvic.set_line(2, tamper);
            nvic.set_line(3, rtc);
            for irq in [1, 6, 7, 8, 9, 10, 23, 40, 41, 42] {
                nvic.set_line(irq, self.exti_irq(irq));
            }
        }
        if dirty & FLASH != 0 {
            nvic.set_line(4, self.flash_if.irq_line());
        }
        if dirty & USB != 0 {
            for (i, high) in self.can.irqs(0).into_iter().enumerate() {
                nvic.set_line(19 + i, high || i == 1 && self.usb_irq());
            }
        }
        if dirty & RCC != 0 {
            nvic.set_line(5, self.rcc.irq_line());
        }
        if dirty & ADC != 0 {
            nvic.set_line(18, self.adc.iter().any(Adc::irq));
        }
        if dirty & USART != 0 {
            sample_lines(
                &[37, 38, 39],
                ((dirty & USART) >> 5) as u16,
                0,
                |i| self.usart[i].irq_line(),
                |irq, high| nvic.set_line(irq, high),
            );
        }
        if dirty & TIMER != 0 {
            sample_lines(
                &[24, 25, 26, 27, 28, 29, 30],
                ((dirty & TIMER) >> 16) as u16,
                0,
                |i| self.tim_irq(24 + i),
                |irq, high| nvic.set_line(irq, high),
            );
        }
        if dirty & DMA != 0 {
            let enabled = self.clocked(PeripheralId::Dma1);
            sample_lines(
                &[11, 12, 13, 14, 15, 16, 17],
                ((dirty & DMA) >> 8) as u16,
                0,
                |i| enabled && self.dma.irq(i),
                |irq, high| nvic.set_line(irq, high),
            );
        }
    }
    /// Consume the latched WFE event independently of interrupt delivery.
    pub fn take_exti_event(&mut self) -> bool {
        self.exti.take_event()
    }
    /// Interrupt levels indexed by NVIC IRQ number (RM0008 Table 63).
    pub fn exti_irq(&self, irq: usize) -> bool {
        self.exti.irq_level(irq)
    }
    /// Update pad routing and sample EXTI when the host releases this guard.
    pub fn gpio_mut(&mut self, id: PortId) -> GpioMut<'_> {
        let index = id.index();
        GpioMut {
            before: self.pad_snapshot(index),
            pa0_high: id == PortId::A && self.pa0_high(),
            modes: self.gpio_modes(index),
            bus: self,
            index,
        }
    }
    fn pa0_high(&self) -> bool {
        let port = self.gpio(PortId::A);
        port.external_inputs()[0].unwrap_or(self.levels[PortId::A.index()] & 1 != 0)
    }
    /// Inspect a GPIO port.
    pub fn gpio(&self, id: PortId) -> &GpioPort {
        &self.gpio[id.index()]
    }

    /// Inspect EXTI registers (RM0008 §10.3).
    pub fn exti(&self) -> &Exti {
        &self.exti
    }
    pub(crate) fn pwr(&self) -> &Pwr {
        &self.pwr
    }
    /// Inspect AFIO registers (RM0008 §9.4).
    pub fn afio(&self) -> &Afio {
        &self.afio
    }
    /// Take the latest unsupported peripheral operation, if any.
    pub fn take_unsupported(&mut self) -> Option<String> {
        self.attention.take_unsupported()
    }
    pub fn has_op_limits(&self) -> bool {
        self.attention.has_op_limits()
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
        self.watchdog_idle = false;
    }
    pub(crate) fn debug_memory(&self, addr: u32, n: usize) -> bool {
        (0..n).all(|j| {
            addr.checked_add(j as u32).is_some_and(|a| {
                let i = (a & !0x08000000) as usize;
                i >= self.flash.len() || !self.flash_if.protected()
            })
        })
    }
    pub(crate) fn debug_visible(&self) -> bool {
        !self.stopped
            || (self.dbg.read(crate::dbgmcu::reg::CR) & (if self.standby() { 4 } else { 2 }) != 0)
    }
    pub(crate) fn debug_watchdogs(&mut self, at: Tick, hold: bool) {
        self.debug_hold = hold;
        self.schedule_can();
        self.sync_watchdogs(at);
    }
    fn sync_watchdogs(&mut self, at: Tick) {
        const DBG_IWDG_STOP: u32 = 1 << 8;
        const DBG_WWDG_STOP: u32 = 1 << 9;
        let freeze_i =
            self.debug_hold && self.dbg.read(crate::dbgmcu::reg::CR) & DBG_IWDG_STOP != 0;
        let freeze_w = self.stopped
            || self.debug_hold && self.dbg.read(crate::dbgmcu::reg::CR) & DBG_WWDG_STOP != 0;

        let pclk = if !freeze_w && self.wwdg_enabled() {
            self.rcc.clocks().pclk1_hz
        } else {
            0
        };
        self.watchdog_idle = !self.iwdg.running
            && self.iwdg.read(mimop_stm32_common::ip::iwdg::SR) == 0
            && self.wwdg.read(mimop_stm32_common::ip::wwdg::CR)
                & mimop_stm32_common::ip::wwdg::WDGA
                == 0;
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
    pub fn take_op_limits(&mut self) -> Vec<(String, String)> {
        self.attention.take_op_limits()
    }
    /// Inspect a timer.
    pub fn timer(&self, id: TimId) -> &Tim {
        &self.tim[id.index()]
    }
    /// Inspect a USART.
    pub fn usart(&self, id: UsartId) -> &Usart {
        &self.usart[id.index()]
    }

    /// Drain output or inject input on a USART.
    fn invalidate_usart(&mut self, i: usize) {
        self.events_dirty.set(true);
        self.dirty_lines |= 1 << (5 + i);
        self.usart_rtc_events.invalidate(1 << i);
    }
    pub fn usart_mut(&mut self, id: UsartId) -> &mut Usart {
        self.invalidate_usart(id.index());
        &mut self.usart[id.index()]
    }

    /// Inspect RCC.
    pub fn rcc(&self) -> &Rcc {
        &self.rcc
    }

    fn write_rcc(&mut self, offset: u32, value: u32, lanes: u32) {
        if offset == rcc::reg::BDCR && self.pwr.read(0) & 256 == 0 {
            return;
        }
        self.sync_rtc();
        self.rcc.write(offset, value, lanes);
        if offset == rcc::reg::BDCR && self.rcc.read(rcc::reg::BDCR) & 65536 != 0 {
            *self.rtc = Default::default();
            self.sync_rtc();
        }
        self.clock_tree_changed();
    }
    fn clock_tree_changed(&mut self) {
        self.bind_rtc();
        self.sync_watchdogs(self.now);
        self.refresh_rcc();
        // RM0008 §14.3.12. CSS is the only internal break source.
        self.tim[TimId::One.index()].system_break(self.rcc.clock_failed(), self.now);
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
    pub fn rcc_mut(&mut self) -> RccGuard<'_> {
        RccGuard { bus: self }
    }

    /// Inspect flash control state.
    pub(crate) fn take_flash_change(&mut self) -> bool {
        std::mem::take(&mut self.flash_if.changed)
    }
    pub fn flash_interface(&self) -> &FlashInterface {
        &self.flash_if
    }

    fn decode(address: u32) -> Option<Target> {
        if address < m::FLASH_SIZE {
            return Some(Target::Flash);
        }
        if (m::FLASH_BASE..m::FLASH_BASE + m::FLASH_SIZE).contains(&address) {
            return Some(Target::Flash);
        }
        if (m::SRAM_BASE..m::SRAM_BASE + m::SRAM_SIZE).contains(&address) {
            return Some(Target::Sram((address - m::SRAM_BASE) as usize));
        }
        Self::decode_peripheral(address)
    }

    fn decode_peripheral(address: u32) -> Option<Target> {
        if address.wrapping_sub(0x40006400) < 1024 {
            return Some(Target::Can(address - 0x40006400));
        }
        if (0x40005c00..0x40006400).contains(&address) {
            return Some(Target::Usb((address - 0x40005c00) as u16));
        }
        const WWDG: u32 = 0x4000_2c00;
        if address.wrapping_sub(WWDG) < 12 {
            return Some(Target::Wwdg(address - WWDG));
        }
        const IWDG: u32 = 0x4000_3000;
        if address.wrapping_sub(IWDG) < 16 {
            return Some(Target::Iwdg(address - IWDG));
        }
        for id in TimId::ALL {
            if address.wrapping_sub(id.base()) < 0x400 {
                return Some(Target::Tim(id.index(), address - id.base()));
            }
        }
        let offset = address.wrapping_sub(m::ADC1_BASE);
        if offset < 0x800 {
            return Some(Target::Adc((offset >> 10) as usize, offset & 0x3ff));
        }
        if address.wrapping_sub(m::DMA1_BASE) < 0x400 {
            return Some(Target::Dma(address - m::DMA1_BASE));
        }
        for (index, port) in PortId::ALL.iter().enumerate() {
            let base = port.base();
            if address >= base && address < base + 0x400 {
                return Some(Target::Gpio(index, address - base));
            }
        }
        if let Some(t) = Instance::decode(address) {
            return Some(t);
        }
        for (index, usart) in UsartId::ALL.iter().enumerate() {
            let base = usart.base();
            if address >= base && address < base + 0x400 {
                return Some(Target::Usart(index, address - base));
            }
        }
        if (m::RCC_BASE..m::RCC_BASE + 0x400).contains(&address) {
            return Some(Target::Rcc(address - m::RCC_BASE));
        }
        if (m::PWR_BASE..m::PWR_BASE + 0x400).contains(&address) {
            return Some(Target::Pwr(address - m::PWR_BASE));
        }
        if (m::AFIO_BASE..m::AFIO_BASE + 0x400).contains(&address) {
            return Some(Target::Afio(address - m::AFIO_BASE));
        }
        if (m::EXTI_BASE..m::EXTI_BASE + 0x400).contains(&address) {
            return Some(Target::Exti(address - m::EXTI_BASE));
        }
        if (m::FLASH_INTERFACE_BASE..m::FLASH_INTERFACE_BASE + 0x400).contains(&address) {
            return Some(Target::FlashIf(address - m::FLASH_INTERFACE_BASE));
        }
        if (m::DBGMCU_BASE..m::DBGMCU_BASE + 8).contains(&address) {
            return Some(Target::Dbg(address - m::DBGMCU_BASE));
        }
        if matches!(address & !1023, 0x4000_2800 | 0x4000_6c00) {
            return Some(Target::Rtc);
        }
        if address & !1023 == 0x4002_3000 {
            return Some(Target::Crc);
        }
        None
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

    fn clocked(&self, id: PeripheralId) -> bool {
        self.gates & (1 << id as u32) != 0
    }
    fn rebuild_gates(&mut self) {
        self.can_clocked = self.rcc.read(rcc::reg::APB1ENR) & (1 << 25) != 0;
        self.gates = 0;
        for id in PeripheralId::ALL {
            if self.rcc.clock_enabled(id) && !self.rcc.in_reset(id) {
                self.gates |= 1 << id as u32;
            }
        }
        self.watchdog_idle = false;
        self.usart_rtc_events.invalidate_all();
    }
    fn enabled(&self, target: Target) -> bool {
        match target {
            Target::Tim(i, _) => self.clocked(TimId::ALL[i].peripheral_id()),
            Target::Adc(i, _) => self.clocked(converters::GATES[i]),
            Target::Dma(_) => self.clocked(PeripheralId::Dma1),
            Target::Gpio(i, _) => self.clocked(PortId::ALL[i].peripheral_id()),
            Target::Pwr(_) => self.clocked(PeripheralId::Pwr),
            Target::Afio(_) => self.clocked(PeripheralId::Afio),
            Target::Serial(id, _) => self.clocked(id.gate()),
            Target::Usart(i, _) => self.clocked(UsartId::ALL[i].peripheral_id()),
            _ => true,
        }
    }
    fn refresh_rcc(&mut self) {
        self.rebuild_gates();
        self.dirty_lines |= RCC;
        self.dirty_lines |= USART;
        self.refresh_adc();
        self.refresh_serial();
        self.dirty_lines |= DMA;
        self.events_dirty.set(true);
        let before = self.snapshot();
        let clocks = self.rcc.clocks();
        for p in PortId::ALL {
            if self.rcc.in_reset(p.peripheral_id()) {
                self.gpio[p.index()].reset_registers(p);
                self.reroute_ports();
            }
        }
        if self.rcc.in_reset(PeripheralId::Pwr) {
            self.pwr = Pwr::default();
        }
        if self.rcc.in_reset(PeripheralId::Afio) {
            self.afio = Afio::new();
            self.reroute_ports();
        }
        for id in TimId::ALL {
            let gate = id.peripheral_id();
            let enabled = self.clocked(gate);
            let timer = &mut self.tim[id.index()];
            if self.rcc.in_reset(gate) {
                self.timer_requests.reset(id.index());
                timer.reset(self.now);
            }
            let apb = if id.apb2() {
                clocks.apb2_div
            } else {
                clocks.apb1_div
            };
            timer.set_clock(enabled, u64::from((apb / 2).max(1)), self.now);
        }
        for id in UsartId::ALL {
            let gate = id.peripheral_id();
            let enabled = self.clocked(gate);
            let u = &mut self.usart[id.index()];
            if self.rcc.in_reset(gate) {
                u.reset();
            }
            if !enabled {
                u.set_clock_enabled(false, self.now);
            }
            u.set_apb_divider(
                if id == UsartId::One {
                    clocks.apb2_div
                } else {
                    clocks.apb1_div
                },
                self.now,
            );
            u.set_clock_enabled(enabled, self.now);
        }
        self.route_completed_tx();
        self.refresh_pads(before);
        self.service_dma(false);
    }
    fn check_limits(&mut self) {
        let clocks = self.rcc.clocks();
        let latency = self.flash_if.read(crate::flash_interface::reg::ACR) & 7;
        if self.rcc.read(rcc::reg::CR) & rcc::bit::CR_PLLON != 0
            && let Some(hz) = self.rcc.pll_hz()
            && hz > rcc::MAX_PLL_HZ
        {
            self.attention.push_op_limit((
                "RCC: PLL output exceeds 72 MHz".into(),
                format!("PLL output {hz} Hz, limit {} Hz", rcc::MAX_PLL_HZ),
            ));
        }
        if clocks.pclk1_hz > 36_000_000 {
            self.attention.push_op_limit((
                "RCC: PCLK1 exceeds 36 MHz".into(),
                format!("PCLK1 {} Hz, limit 36000000 Hz", clocks.pclk1_hz),
            ));
        }
        if clocks.sysclk_hz > 24_000_000 * (latency.min(2) + 1) {
            self.attention.push_op_limit((
                "FLASH latency below SYSCLK requirement".into(),
                format!("SYSCLK {} Hz, latency {}", clocks.sysclk_hz, latency),
            ));
        }
    }
    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let (len, _) = access_lanes(address, width);
        if !address.is_multiple_of(len as u32) {
            return Err(BusError::Alignment { address, width });
        }
        if let Some(value) = self.peek(address, len) {
            return Ok(value);
        }
        self.read_peripheral(address, width)
    }

    fn read_peripheral(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        if (0x1ffff800..0x1ffff810).contains(&address) {
            return Ok(read_bytes(
                self.flash_if.option_bytes(),
                (address & 15) as usize,
                access_lanes(address, width).0,
            ));
        }
        let target = Self::decode_peripheral(address).ok_or(BusError::Unmapped { address })?;
        let (_, mask) = access_lanes(address, width);
        let Some(lanes) = Register::lanes(address, mask, &mut self.attention, || {
            target.register(address)
        }) else {
            return Ok(0);
        };
        // The decoded target already resolves bit-band aliases. A second decode at
        // every CPU boundary would charge unrelated reads for every serial window.
        let side_effect = match target {
            Target::Rtc | Target::Crc => true,
            Target::Serial(..) => true,
            Target::Adc(_, o) => o & !3 == adc::reg::DR,
            Target::Usart(_, o) => o & !3 == usart::reg::DR,
            Target::Tim(_, o) => (tim_reg::CCR1..=tim_reg::CCR4).contains(&(o & !3)),
            _ => false,
        };
        if side_effect {
            self.read_generation = self.read_generation.wrapping_add(1);
        }
        let word = match target {
            Target::Flash | Target::Sram(_) => unreachable!(),
            _ if !self.enabled(target) => 0,
            Target::Rcc(o) => self.rcc.read(o & !3),
            Target::FlashIf(o) => self.flash_if.read(o & !3),
            Target::Tim(i, o) => {
                let (value, changed) = self.tim[i].read_with_change(o & !3, self.now);
                if changed {
                    self.invalidate_timer(i);
                }
                value
            }
            Target::Dma(o) => self.dma.read(o & !3),
            Target::Adc(i, o) => {
                if o & !3 == adc::reg::DR {
                    self.dirty_lines |= ADC;
                    self.events_dirty.set(true);
                }
                self.adc[i].read(o & !3)
            }
            Target::Gpio(i, o) => self.gpio[i].read_lanes(o & !3, lanes),
            Target::Serial(id, o) => self.read_serial(id, o, lanes),
            Target::Usart(i, o) => {
                self.invalidate_usart(i);
                let v = self.usart[i].read(o & !3, self.now);
                if self.usart[i].rts_high().is_some() {
                    self.serial_pads();
                }
                v
            }
            Target::Rtc => self.rtc_access(address, lanes, None),
            Target::Crc => {
                if self.rcc.read(crate::rcc::reg::AHBENR) & 64 != 0 {
                    self.crc
                        .read(mimop_stm32_common::ip::crc::Version::Fixed, address & 0x3fc)
                        .unwrap_or_else(|reason| {
                            self.attention.set_unsupported(format!(
                                "unsupported STM32F103 {reason} at {address:#x}"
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
            Target::Dbg(o) => self.dbg.read(o & !3),
            Target::Pwr(o) => self.pwr.read(o & !3),
            Target::Afio(o) => self.afio.read(o & !3),
            Target::Exti(o) => self.exti.read(o & !3),
        };
        Ok((word & mask) >> ((address & 3) * 8))
    }

    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        let (byte_count, lanes) = access_lanes(address, width);
        if (0x1ffff800..0x1ffff810).contains(&address) {
            if !address.is_multiple_of(byte_count as u32) {
                return Err(BusError::Alignment { address, width });
            }
            self.flash_if.option_store(
                self.now,
                self.rcc.clocks().hclk_hz,
                (address & 15) as usize,
                byte_count,
                value as u8,
            );
            self.events_dirty.set(true);
            self.dirty_lines |= FLASH;
            return Ok(());
        }
        let target = self.check(address, width)?;
        match target {
            Target::Flash => {
                self.dirty_lines |= FLASH;
                self.flash_if.program(
                    self.now,
                    self.rcc.clocks().hclk_hz,
                    (address & !m::FLASH_BASE) as usize,
                    byte_count,
                    value,
                    &self.flash,
                );
                self.events_dirty.set(true);
                return Ok(());
            }
            Target::Sram(index) => {
                self.sram[index..index + byte_count]
                    .copy_from_slice(&value.to_le_bytes()[..byte_count]);
                return Ok(());
            }

            _ => {}
        }
        if !self.enabled(target) {
            return Ok(());
        }
        let Some((value, lanes)) =
            Register::write(address, value, lanes, &mut self.attention, || {
                target.register(address)
            })
        else {
            return Ok(());
        };
        match target {
            Target::Rcc(o) => {
                self.write_rcc(o & !3, value, lanes);
                self.schedule_usb();
                self.schedule_can();
                if matches!(o & !3, rcc::reg::CR | rcc::reg::CFGR) {
                    self.check_limits();
                }
            }
            Target::FlashIf(o) => {
                self.dirty_lines |= FLASH;
                if let Some(reason) = self.flash_if.write(o & !3, value, lanes) {
                    self.attention.set_unsupported(reason.into());
                }
                self.flash_if.start(self.now, self.rcc.clocks().hclk_hz);
                self.events_dirty.set(true);
                if o & !3 == crate::flash_interface::reg::ACR {
                    self.check_limits();
                }
            }
            Target::Tim(i, o) => {
                if o & !3 == tim_reg::DIER
                    && value & lanes & 0x4000 != 0
                    && matches!(TimId::ALL[i], TimId::Two | TimId::Four)
                {
                    self.attention
                        .set_unsupported("unsupported: TIM DMA request without DMA1 route".into());
                }
                let affects_pads = !matches!(o & !3, tim_reg::SR | tim_reg::DIER);
                let before = affects_pads.then(|| self.snapshot());
                let levels = self.watches(i).then(|| {
                    self.tim[i].sync(self.now);
                    self.tim[i].trigger_levels()
                });
                if let Some(reason) =
                    self.timer_requests
                        .write(i, &mut self.tim[i], o & !3, value, lanes, self.now)
                {
                    self.attention.set_unsupported(reason.into());
                }
                if let Some(levels) = levels {
                    self.timer_edges(i, self.tim[i].write_edges(levels, o & !3, value & lanes));
                }
                if self.timer_requests.propagate(&mut self.tim, self.now) || o & !3 == 8 {
                    self.invalidate_timers();
                    self.events_dirty.set(true);
                    for i in 0..self.tim.len() {
                        self.mark_timer_lines(i);
                    }
                }
                if matches!(o & !3, tim_reg::SMCR | tim_reg::BDTR) {
                    self.timer_aux();
                }
                if o & !3 == tim_reg::EGR {
                    self.adc_cc_events(i, ((value & lanes) >> 1) as u8 & 15);
                }
                if let Some(before) = before {
                    self.refresh_pads(before);
                } else {
                    self.mark_timer_lines(i);
                    // SR is absent from the update, compare and output schedules.
                    if o & !3 == tim_reg::DIER {
                        self.invalidate_timer(i);
                    }
                }
            }
            Target::Adc(i, o) => self.write_adc(i, o & !3, value, lanes),
            Target::Dma(o) => self.write_dma(o & !3, value, lanes),
            Target::Gpio(i, o)
                if matches!(
                    o & !3,
                    crate::gpio::reg::ODR | crate::gpio::reg::BSRR | crate::gpio::reg::BRR
                ) =>
            {
                // ODR/BSRR/BRR can change pull direction but never AF ownership.
                let before = self.pad_snapshot(i);
                self.gpio[i].write(o & !3, value, lanes);
                self.sample_port(i, before, false);
                if i == 0 {
                    self.schedule_usb();
                }
            }
            Target::Gpio(i, o) => {
                self.gpio_mut(PortId::ALL[i]).write(o & !3, value, lanes);

                if i == 0 {
                    self.schedule_usb();
                }
            }
            Target::Serial(id, o) => {
                self.write_serial(id, o, value, lanes);
                self.service_dma(false);
            }
            Target::Usart(i, o) => {
                let reg = o & !3;

                let before = matches!(reg, usart::reg::CR1 | usart::reg::CR2 | usart::reg::CR3)
                    .then(|| self.snapshot());
                self.invalidate_usart(i);
                self.usart[i].write(reg, value & usart::writable_mask(reg), lanes, self.now);
                if let Some(reason) = self.usart[i].unsupported() {
                    self.attention.set_unsupported(reason.into());
                }
                self.route_completed_tx();
                if let Some(before) = before {
                    self.refresh_pads(before);
                    self.serial_pads();
                }
                self.service_dma(false);
            }
            Target::Pwr(o) => self.pwr.write(o & !3, value, lanes),
            Target::Afio(o) => {
                let before = self.snapshot();
                if let Some(reason) = self.afio.write(o & !3, value, lanes) {
                    self.attention.set_unsupported(reason.into());
                }
                if o & !3 == crate::afio::reg::MAPR {
                    self.schedule_can();
                    self.reroute_ports();
                }
                for adc in &self.adc {
                    if let Err(reason) = adc.check_triggers(self.afio.read(crate::afio::reg::MAPR))
                    {
                        self.attention.set_unsupported(reason.into());
                    }
                }
                self.refresh_pads(before);
            }
            Target::Exti(o) => {
                self.dirty_lines |= EXTI;
                self.exti.write(o & !3, value, lanes);
                self.adc_exti_events();
            }
            Target::Rtc => {
                self.rtc_access(address, lanes, Some(value));
            }
            Target::Crc => {
                if self.rcc.read(crate::rcc::reg::AHBENR) & 64 != 0
                    && let Err(reason) = self.crc.write(
                        mimop_stm32_common::ip::crc::Version::Fixed,
                        address & 0x3fc,
                        value,
                        lanes,
                    )
                {
                    self.attention
                        .set_unsupported(format!("unsupported STM32F103 {reason} at {address:#x}"));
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
            Target::Dbg(o) => {
                self.dbg.write(o & !3, value, lanes);
                self.schedule_can();
            }
            Target::Flash | Target::Sram(_) => unreachable!(),
        }
        Ok(())
    }
}

impl mimop_cortex_m::v7m::bus::V7mBus for Stm32f103Bus {
    const BOOT_ALIAS_SIZE: u32 = Self::FLASH_SIZE;
    #[inline(always)]
    fn peripheral_alias(a: u32) -> Option<(u32, u32)> {
        mimop_stm32_common::bus::peripheral_alias(a)
    }
    const FLASH_BASE: u32 = m::FLASH_BASE;
    const FLASH_SIZE: u32 = m::FLASH_SIZE;
    const SRAM_BASE: u32 = m::SRAM_BASE;
    const SRAM_SIZE: u32 = m::SRAM_SIZE;
    fn sram_bank_mut(&mut self, _: usize) -> Option<&mut [u8]> {
        Some(&mut self.sram)
    }
    // A flash array store can raise PGERR and therefore IRQ 4.
    const FLASH_STORE_MMIO: bool = true;
    fn set_now(&mut self, now: Tick) {
        self.set_now(now)
    }
    type ReadMark = u64;
    fn read_mark(&self) -> u64 {
        self.read_generation
    }
    fn read_needs_boundary(&self, mark: u64, _: u32) -> bool {
        self.read_generation != mark
    }
}

impl BusAccessor<()> for Stm32f103Bus {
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
    ($($component:ty),+ $(,)?) => {
        $(impl mimop::state::RestoreState for $component {
            fn validate_restored(&self) -> Result<(), mimop::state::StateError> { Ok(()) }
            fn rebuild_caches(&mut self) {}
        })+
    };
}

restore_noop!(Rcc, FlashInterface, Dbgmcu, Afio, Pwr, Exti);

impl mimop::state::RestoreState for Stm32f103Bus {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if !self.can.valid(1) {
            return Err(mimop::state::StateError::InvalidState("bxCAN".into()));
        }
        self.dma.validate_restored()?;
        if !self
            .tim
            .iter()
            .zip(TimId::ALL)
            .all(|(t, id)| t.valid_saved_state(id))
            || !self
                .adc
                .iter()
                .enumerate()
                .all(|(i, a)| a.valid(i == 1, self.now))
            || !self.rtc.valid(self.now)
            || !self.internal.valid()
            || self.analog.iter().flatten().any(|&mv| mv > 3300)
            || !self.timer_requests.valid_for(TimId::ALL)
            || self.dma_due.is_some_and(|t| t <= self.now)
            || self.flash.len() != m::FLASH_SIZE as usize
            || self.sram.len() != m::SRAM_SIZE as usize
            || !self
                .gpio
                .iter()
                .zip(PortId::ALL)
                .all(|(p, id)| p.valid_saved_state(id))
        {
            return Err(mimop::state::StateError::InvalidState(
                "Stm32f103Bus state".into(),
            ));
        }
        self.usb.host.validate_restored()?;
        if !self.usb.device.valid() {
            return Err(mimop::state::StateError::InvalidState("USB FS".into()));
        }
        self.devices.validate()?;
        for u in &self.usart {
            u.validate_restored()?;
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        self.timer_requests.rebuild_inputs(&self.tim);
        self.rtc.schedule();
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.clock.next);
        self.rebuild_gates();
        self.usb.host.rebuild_caches();
        self.schedule_usb();
        self.can_changed();
        self.devices.rebuild_caches();
        self.refresh_links();
        self.invalidate_irq_lines();
        for timer in &mut self.tim {
            timer.rebuild_caches();
        }
        self.rebuild_timer_routes();
        self.next_event.set(None);
        self.events_dirty.set(true);
        for port in PortId::ALL {
            self.refresh_port(port);
        }
        self.levels = self.gpio.each_ref().map(GpioPort::pad_levels);
    }
}
