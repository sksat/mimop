//! RM0351 Rev 9 §2 bus fabric. All SRAM paths use the same physical offset.
mod dma;
mod irq;
use irq::Dirty;
use mimop_stm32_common::boundary::{Deadlines, earliest, sample_lines};
use timers::{TimerCache, TimerSet};
mod can;
mod power;
mod rtc;
mod serial;
mod spi_i2c;
mod timers;
mod transfers;
mod usb;
use crate::{
    exti::{Exti, Syscfg},
    gpio::{GpioPort, PortId},
    i2c::I2cId,
    memory_map as m,
    nvic::Nvic,
    pwr::Pwr,
    rcc::{Rcc, reg::*},
    sleep::PowerState,
    spi::SpiId,
    tim::{Tim, TimId, signal},
    usart::{TxFrame, Usart, UsartId},
};
use mimop::{
    state::{RestoreState, StateError},
    time::Tick,
};
use mimop_stm32_common::ip::{dma_channel::ChannelDma, dma_cselr::DmaCselr, tim::TimDmaRequests};
use mimop_stm32_common::ip::{
    dwc2::{Device, Instance},
    usb_link::Link,
};
use std::cell::Cell;

// STM32L476.svd CR, APB1_FZR1/2, APB2_FZR. No debugger advances virtual time while halted.
const DBG_MASKS: [u32; 4] = [0xe7, 0x82e0_1c3f, 0x20, 0x72800];

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Stm32l476Bus {
    pub(crate) flash: Vec<u8>,
    pub(crate) sram: Vec<u8>,
    now: Tick,
    rcc: Rcc,
    #[serde(skip)]
    debug_hold: bool,
    #[serde(skip)]
    pub(crate) last_watchdog_reset: Option<(&'static str, Tick)>,
    rtc: Box<mimop_stm32_common::ip::rtc_clock::Domain>,
    fmc: mimop_stm32_common::ip::fmc::Fmc,
    crc: mimop_stm32_common::ip::crc::Crc,
    pub(crate) lptim: mimop_stm32_common::ip::lptim::Lptim,
    pub(crate) iwdg: mimop_stm32_common::ip::iwdg::Iwdg,
    pub(crate) can: Box<mimop_stm32_common::ip::bxcan::BxCan>,
    usb: Box<Link<Device>>,
    pub(crate) wwdg: mimop_stm32_common::ip::wwdg::Wwdg,
    comp: mimop_stm32_common::ip::comp::Pair,
    dfsdm: Box<mimop_stm32_common::ip::dfsdm::Dfsdm>,
    dac: mimop_stm32_common::ip::dac::Dac,
    adc: crate::adc::Adc,
    pub(crate) pwr: Pwr,
    pub(crate) acr: u32,
    pub(crate) programmer: mimop_stm32_common::ip::flash::DoubleWord,
    watchdog_options: u32,
    dbg: [u32; 4],
    gpio: [GpioPort; 8],
    pub(crate) ascr: [u16; 8],
    pub(crate) syscfg: Syscfg,
    lockup_break: bool,
    break_active: bool,
    pvd: mimop_stm32_common::power::VoltageDetector,
    exti: Exti,
    pub(crate) power: PowerState,
    tim: [Tim; TimId::ALL.len()],
    #[serde(skip)]
    timer_cache: TimerCache,
    timer_requests: TimDmaRequests<{ TimId::ALL.len() }>,
    dma: [ChannelDma<7>; 2],
    cselr: [DmaCselr; 2],
    links: spi_i2c::Links,
    usart: [Usart; 6],
    pin_tx: [[Vec<TxFrame>; 16]; 8],
    #[serde(rename = "unsupported")]
    attention: mimop::op_limits::BusAttention,
    #[serde(skip, default = "Dirty::all")]
    dirty: Dirty,
    #[serde(skip)]
    read_generation: u64,
    #[serde(skip)]
    deadline: Cell<Option<Option<Tick>>>,
    #[serde(skip)]
    usart_rtc_events: Deadlines<7>,
}
/// Each host mutation is a sampling boundary, even between CPU instructions.
pub struct GpioMut<'a> {
    bus: &'a mut Stm32l476Bus,
    index: usize,
    before: u16,
    mux: [u32; 3],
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
        self.bus.route_lptim(self.bus.now);
        // DS10198 WKUP1/2/4/5. WKUP3 (PE6) is unbonded on LQFP64.
        let p = &self.bus.gpio[self.index];
        let levels = mimop_stm32_common::power::wake_levels(p.pad_levels(), p.external_inputs());
        for (line, port, pin) in [
            (0, PortId::A, 0),
            (1, PortId::C, 13),
            (3, PortId::A, 2),
            (4, PortId::C, 5),
        ] {
            if self.index == port.index() && (levels ^ self.before) & (1 << pin) != 0 {
                self.bus.pwr.wake_pin(line, levels & (1 << pin) != 0);
            }
        }
        // A new AF may expose an output whose transitions were previously unobserved.
        self.bus.sync_timers();
        let reroute = self.mux != gpio_mux(self);
        if reroute {
            self.bus.reroute_ports();
            self.bus.rebuild_timer_routes();
        }
        self.bus.route_timers();
        if reroute || levels != self.before || self.bus.usart.iter().any(Usart::modem_enabled) {
            self.bus.serial_flow(false);
        }
        if self.bus.rtc.rtc.watching_pins() {
            self.bus.sample_rtc();
        }
    }
}
fn gpio_mux(port: &GpioPort) -> [u32; 3] {
    use crate::gpio::reg::{AFRH, AFRL, MODER};
    [MODER, AFRL, AFRH].map(|reg| port.config(reg))
}

impl Stm32l476Bus {
    pub(crate) fn dfsdm_parallel(&mut self, ch: u8, samples: &[i16]) -> Result<(), &'static str> {
        if ch >= 8 {
            return Err("invalid DFSDM channel");
        }
        if self.rcc.gate(0x60, 24) {
            for &x in samples {
                self.dfsdm.parallel(ch as usize, x);
                self.service_dma();
                self.analog_breaks();
                self.deadline.set(None);
            }
            self.dirty.adc = true;
        }
        Ok(())
    }
    pub(crate) fn dfsdm_pins(
        &mut self,
        ch: u8,
        clock: bool,
        data: bool,
    ) -> Result<(), &'static str> {
        if ch >= 8 {
            return Err("invalid DFSDM channel");
        }
        if self.rcc.gate(0x60, 24) {
            let divider = u64::from(self.rcc.sysclk_hz() / self.rcc.hclk_hz().max(1));
            self.dfsdm.pins(ch as usize, clock, data, self.now, divider);
            self.service_dma();
            self.analog_breaks();
            self.deadline.set(None);
            self.dirty.adc = true;
        }
        Ok(())
    }
    pub(crate) fn dfsdm_serial(&mut self, ch: u8, samples: &[bool]) -> Result<(), &'static str> {
        if ch >= 8 {
            return Err("invalid DFSDM channel");
        }
        if self.rcc.gate(0x60, 24) {
            for &x in samples {
                self.dfsdm.serial_at(
                    ch as usize,
                    x,
                    self.now,
                    u64::from(self.rcc.sysclk_hz() / self.rcc.hclk_hz().max(1)),
                );
                self.service_dma();
                self.analog_breaks();
                self.deadline.set(None);
            }
            self.dirty.adc = true;
        }
        Ok(())
    }
    fn serial_flow(&mut self, restore: bool) {
        let changed = mimop_stm32_common::ip::usart_v2::route_flow(
            &mut self.usart,
            &mut self.gpio,
            &[
                (0, 0, 11, 7),
                (0, 1, 4, 7),
                (1, 0, 0, 7),
                (2, 0, 6, 7),
                (2, 1, 13, 7),
                (3, 1, 13, 8),
                (4, 1, 7, 8),
                (5, 1, 5, 8),
            ],
            &[
                (0, 0, 12, 7),
                (0, 1, 3, 7),
                (1, 0, 1, 7),
                (2, 1, 1, 7),
                (2, 1, 14, 7),
                (2, 3, 2, 7),
                (3, 1, 12, 8),
                (4, 0, 15, 8),
                (5, 1, 4, 8),
            ],
            self.now,
            restore,
        );
        if changed != 0 {
            self.deadline.set(None);
            for id in UsartId::ALL {
                if changed & (1 << id.index()) != 0 {
                    self.dirty.usart(id);
                }
            }
            self.usart_rtc_events.invalidate(changed);
        }
    }

    pub fn new(lse_present: bool) -> Self {
        Self::with_oscillators(lse_present, None)
    }
    /// A bus with the given crystals.
    pub fn with_oscillators(lse_present: bool, hse_hz: Option<u32>) -> Self {
        let mut rcc = Rcc::new(lse_present);
        rcc.hse_hz = hse_hz;
        let mut bus = Self {
            flash: vec![255; m::FLASH_SIZE as usize],
            sram: vec![0; m::SRAM_SIZE as usize],
            now: Tick(0),
            debug_hold: false,
            last_watchdog_reset: None,
            rtc: Default::default(),
            fmc: Default::default(),
            crc: Default::default(),
            lptim: Default::default(),
            iwdg: mimop_stm32_common::ip::iwdg::Iwdg::new(mimop_stm32_common::ip::iwdg::L4),
            can: Box::new(mimop_stm32_common::ip::bxcan::BxCan::new(1)),
            usb: Box::new(Link::new(Device::new(Instance::L476Fs), false)),
            wwdg: mimop_stm32_common::ip::wwdg::Wwdg::new(mimop_stm32_common::ip::wwdg::L4),
            rcc,
            pwr: Pwr::default(),
            acr: 0x600,
            programmer: mimop_stm32_common::ip::flash::DoubleWord::new(true),
            watchdog_options: 3 << 17,
            dbg: [0; 4],
            gpio: PortId::ALL.map(GpioPort::new),
            ascr: [0; 8],
            syscfg: Syscfg::default(),
            lockup_break: false,
            break_active: false,
            pvd: Default::default(),
            exti: Exti::default(),
            power: PowerState::Run,
            comp: Default::default(),
            dfsdm: Default::default(),
            dac: Default::default(),
            adc: Default::default(),
            tim: TimId::ALL.map(Tim::new),
            timer_cache: TimerCache::default(),
            timer_requests: TimDmaRequests::default(),
            dma: std::array::from_fn(|_| ChannelDma::new()),
            cselr: [DmaCselr::new(); 2],
            links: spi_i2c::Links::new(),
            usart: UsartId::ALL.map(Usart::new),
            pin_tx: Default::default(),
            attention: Default::default(),
            dirty: Dirty::all(),
            read_generation: 0,
            deadline: Cell::new(None),
            usart_rtc_events: Default::default(),
        };
        bus.adc.set_clock(false, bus.now);
        bus.refresh_serial();
        bus.sample_exti(true);
        bus
    }
    pub(crate) fn clock_failed(&self) -> bool {
        self.rcc.clock_failed()
    }
    pub(crate) fn inherit_analog(&mut self, old: &Self) {
        self.adc.internal = old.adc.internal;
        self.comp.pads = old.comp.pads;
        self.pvd.set_vdd_mv(old.pvd.vdd_mv());
        self.adc.inputs = old.adc.inputs;
    }
    pub(crate) fn auxiliary_voltage(&self, ch: u8) -> Option<u32> {
        if (200..205).contains(&ch) {
            return self.comp.pads[(ch - 200) as usize];
        }
        self.adc.internal.get(ch)
    }
    pub(crate) fn rebuilt_for_reset(
        &mut self,
        lse_present: bool,
        now: Tick,
        cause: mimop_stm32_common::ip::ResetCause,
    ) -> Self {
        let mut bus = Self::with_oscillators(lse_present, self.rcc.hse_hz);
        bus.watchdog_options = self.watchdog_options;
        bus.adc.reset(now);
        bus.inherit_analog(self);
        bus.inherit_cables(self);
        bus.rcc.inherit(&self.rcc, cause);
        if self.power.shutdown() {
            bus.rcc.power_on_flags();
        }
        std::mem::swap(&mut bus.dbg, &mut self.dbg);
        bus.programmer = self
            .programmer
            .reset(self.programmer.launch || self.power.shutdown());
        bus.flash = std::mem::take(&mut self.flash);
        bus.programmer.swapped = self.programmer.swapped;
        let swap = bus.programmer.options() & (1 << 20) != 0;
        bus.remap_flash(swap);
        bus.syscfg.write(0, u32::from(swap) << 8, !0);
        bus.sram = std::mem::take(&mut self.sram);
        if self.power.resets() {
            bus.sram[..m::SRAM1_SIZE as usize].fill(0);
            if self.power.shutdown()
                || self.pwr.read(crate::pwr::reg::CR3) & crate::pwr::bit::RRS == 0
            {
                bus.sram[m::SRAM1_SIZE as usize..].fill(0);
            }
            if !self.power.shutdown() {
                bus.pwr.standby_flags(&self.pwr);
            }
        }
        bus.links.inherit_ports(&mut self.links);
        bus.refresh_links();
        bus.pin_tx = std::mem::take(&mut self.pin_tx);
        for (g, old) in bus.gpio.iter_mut().zip(&self.gpio) {
            for (pin, level) in old.external_inputs().into_iter().enumerate() {
                g.set_external(pin, level);
            }
        }
        bus.sample_exti(true);
        bus.sync(now);
        self.rtc.advance(now, !self.power.stopped());
        bus.rtc = std::mem::take(&mut self.rtc);
        bus.rtc.rtc.system_reset();
        bus.bind_rtc();
        for (u, old) in bus.usart.iter_mut().zip(&mut self.usart) {
            u.inherit_wire_input(old);
        }
        let optr = bus.programmer.options();
        if (optr ^ self.programmer.options()) & 0x0100_0700 != 0 {
            bus.attention.push_op_limit((
                "FLASH_OPTR BOR and uninitialized SRAM2 parity effects unavailable".into(),
                format!("OPTR={optr:#010x}"),
            ));
        }
        if self.programmer.launch || self.power.shutdown() {
            bus.watchdog_options = optr;
        }
        if optr & (1 << 25) == 0 {
            bus.sram[m::SRAM1_SIZE as usize..].fill(0);
        }
        if optr & (1 << 16) == 0 {
            bus.write_iwdg(0, 0xcccc, !0);
        }
        if optr & (1 << 19) == 0 {
            bus.wwdg.write(0, 255, !0);
            bus.sync_watchdogs(now);
        }
        bus
    }
    pub fn analog_output_millivolts(&self, pin: u8) -> Option<u32> {
        match pin {
            4 | 5 => self.dac.voltage(usize::from(pin - 4), false, 3300),
            _ => None,
        }
    }
    pub fn set_analog_input(&mut self, channel: u8, millivolts: Option<u32>) {
        self.adc.sync(self.now);
        if (200..205).contains(&channel) {
            self.comp.pads[(channel - 200) as usize] = millivolts.map(|v| v.min(3300));
            self.update_pvd();
        } else if channel >= 250 {
            self.adc.internal.set(channel, millivolts);
        } else if let 1..=16 = channel {
            self.adc.inputs[channel as usize - 1] = millivolts.map(|mv| mv.min(3300));
        }
        self.update_comp();
    }
    fn adc_enabled(&self) -> bool {
        self.rcc.gate(AHB2ENR, 13)
    }
    fn remap_flash(&mut self, swap: bool) {
        if self.programmer.swapped != swap {
            self.flash.rotate_left(0x80000);
            self.programmer.swapped = swap;
            self.programmer.changed = true;
        }
    }
    pub(crate) fn mark_flash_irq(&mut self) {
        self.dirty.flash = true;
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
            before: mimop_stm32_common::power::wake_levels(
                self.gpio(id).pad_levels(),
                self.gpio(id).external_inputs(),
            ),
            mux: gpio_mux(self.gpio(id)),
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
        self.usart_rtc_events.invalidate(1 << id.index());
        self.dirty.usart(id);
        let u = &mut self.usart[id.index()];
        u.sync(self.now);
        u
    }
    pub fn take_unsupported(&mut self) -> Option<String> {
        self.attention.take_unsupported()
    }
    pub fn now(&self) -> Tick {
        self.now
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.deadline
            .get()
            .unwrap_or_else(|| self.refresh_event_cache())
    }
    #[inline(never)]
    fn refresh_event_cache(&self) -> Option<Tick> {
        if self.power.stopped() {
            let next = self.stop_deadline();
            self.deadline.set(Some(next));
            return next;
        }
        self.usart_rtc_events.refresh(|i| {
            if i == self.usart.len() {
                self.rtc.clock.next
            } else {
                self.usart[i].next_event()
            }
        });
        let deadline = self
            .rcc
            .next_event()
            .into_iter()
            .chain(self.programmer.deadline())
            .chain(self.iwdg.deadline().map(Tick))
            .chain(self.lptim.deadline())
            .chain(self.usb.due)
            .chain(self.can.due())
            .chain(self.wwdg.deadline().map(Tick))
            .chain(self.pwr.next_event())
            .chain(self.blanking().1)
            .chain(if self.rcc.gate(APB1ENR1, 29) {
                self.dac.deadline()
            } else {
                None
            })
            .chain(if self.rcc.gate(0x60, 24) {
                self.dfsdm.deadline()
            } else {
                None
            })
            .chain(self.adc.next_event())
            .chain(self.dma_deadline())
            .chain(self.timer_deadline())
            .chain(self.timer_requests.clock_deadline())
            .chain(self.usart_rtc_events.next())
            .chain(self.links.deadline())
            .min();
        self.deadline.set(Some(deadline));
        deadline
    }
    pub fn set_now(&mut self, now: Tick) {
        self.advance_to(now);
    }
    #[inline(always)]
    pub(crate) fn advance_to(&mut self, now: Tick) -> bool {
        if now < self.now {
            return false;
        }
        if self.power.stopped() {
            return self.advance_stop(now);
        }
        let due = self.next_event().is_some_and(|t| t <= now);
        if due {
            self.service_due_events(now);
        }
        self.now = now;
        due
    }

    fn service_due_events(&mut self, now: Tick) {
        while let Some(t) = self.next_event().filter(|&t| t <= now) {
            let flash_due = self.programmer.deadline() == Some(t);
            let dma_due = self.dma_deadline() == Some(t) || flash_due;
            self.now = t;
            if self.can.due() == Some(t) {
                self.can.service(t.0);
                self.can_changed();
            }
            if self.usb.due == Some(t) {
                if self.usb.step_with_sof() && self.timer_requests.usb_sof(&mut self.tim, t) {
                    self.invalidate_linked_timers();
                }
                self.schedule_usb();
            }
            if flash_due {
                self.programmer.complete(t, &mut self.flash);
                self.dirty.flash = true;
            }
            self.sync_timers();
            self.sync_signal_clocks();
            if (self.comp.csr[0] | self.comp.csr[1]) & 0x1c0000 != 0 {
                self.update_comp();
            }
            self.deadline.set(None);
            // A frame ending on a PWM edge belongs to the old selection.
            self.sync_due_links();
            if self.timer_cache.has_outputs {
                self.route_timers();
            }
            if self.rcc.gate(APB1ENR1, 29) && self.dac.deadline() == Some(t) {
                self.dac.sync(t);
                self.adc.connect_dac(&self.dac);
                self.update_comp();
            }
            if self.rcc.gate(0x60, 24) && self.dfsdm.deadline() == Some(t) {
                self.dfsdm.sync(t);
                self.analog_breaks();
                self.dirty.adc = true;
                self.service_dma();
            }
            if self.adc.next_event() == Some(t) {
                self.adc.sync(t);
                self.route_watchdogs();
                self.dirty.adc = true;
            }
            let clocks = self.clocks();
            let clock_event = self.rcc.next_event() == Some(t);
            if clock_event || self.rtc.clock.next == Some(t) {
                self.sync_rtc();
            }
            self.rcc.sync(t);
            if clock_event {
                self.bind_rtc();
            }
            self.sync_watchdogs(t);
            self.pwr.sync(t);
            if self.usart_rtc_events.next() == Some(t) {
                for (i, u) in self.usart.iter_mut().enumerate() {
                    if self.usart_rtc_events.at(i) == Some(t) {
                        self.usart_rtc_events.invalidate(1 << i);
                        self.dirty.usart(u.id());
                        u.sync(t);
                    }
                }
                self.route_tx();
                if self.usart.iter().any(Usart::modem_enabled) {
                    self.serial_flow(false);
                }
            }
            if dma_due || self.timer_requests.pending() {
                self.service_dma();
            }
            if clock_event {
                self.bind_signal_clocks();
                self.schedule_usb();
                self.schedule_can();
                self.dirty.rcc = true;
                self.refresh_serial();
                if self.clocks() != clocks {
                    self.check_limits();
                }
            }
        }
    }
    pub fn sync(&mut self, now: Tick) {
        self.set_now(now);
        if self.power.stopped() {
            return;
        }
        self.sync_timers();
        self.rcc.sync(self.now);
        for u in &mut self.usart {
            u.sync(self.now);
        }
        self.route_tx();
        if self.usart.iter().any(Usart::modem_enabled) {
            self.serial_flow(false);
        }
        self.deadline.set(None);
    }
    fn sample_exti(&mut self, rebase: bool) {
        let levels = self.gpio.each_ref().map(GpioPort::pad_levels);
        self.refresh_cs();
        let pending = self.exti.read(crate::exti::reg::PR1);
        let old = self.exti.adc_lines();
        let high = self.exti.dac_line();
        self.exti.sample(self.syscfg.levels(levels), rebase);
        if !rebase && !self.power.stopped() && !high && self.exti.dac_line() {
            if let Err(e) = self.dac.signal(
                mimop_stm32_common::ip::dac::Trigger::Exti9,
                self.now,
                self.rcc.hclk_hz() / self.rcc.pclk1_hz().max(1),
            ) {
                self.attention.set_unsupported(e.into());
            }
            self.deadline.set(None);
        }
        if !rebase && !self.power.stopped() && old != self.exti.adc_lines() {
            use mimop_stm32_common::ip::tim::trgo::{Source, pad_edge};
            let new = self.exti.adc_lines();
            if self.rcc.gate(0x60, 24) {
                self.dfsdm.edges(|_, sel| match sel {
                    6 => pad_edge(old[0], new[0]),
                    7 => pad_edge(old[1], new[1]),
                    _ => 0,
                });
            }
            self.adc.trigger(self.now, |s, inj| {
                if s == Source::Exti11 {
                    pad_edge(old[inj as usize], new[inj as usize])
                } else {
                    0
                }
            });
            self.deadline.set(None);
        }
        self.dirty.exti |= pending != self.exti.read(crate::exti::reg::PR1);
    }
    fn refresh_serial(&mut self) {
        self.bind_serial_clocks(true);
        self.bind_links();
    }
    fn clocks(&self) -> (u32, u32) {
        (self.rcc.sysclk_hz(), self.rcc.hclk_hz())
    }
    fn check_limits(&mut self) {
        let (sys, hclk) = self.clocks();
        match self.pwr.check(sys, hclk, self.acr) {
            Ok(violations) => {
                for reason in violations {
                    self.attention.push_op_limit((
                        reason.into(),
                        format!(
                            "SYSCLK {sys} Hz, HCLK {hclk} Hz, FLASH_ACR.LATENCY {}",
                            self.acr & 7
                        ),
                    ));
                }
            }
            Err(reason) => self
                .attention
                .set_unsupported(format!("unsupported: {reason}")),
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
    /// Configure FLASH_OPTR.IWDG_STOP and IWDG_STDBY before entering deep sleep.
    pub fn set_watchdog_options(&mut self, stop: bool, standby: bool) {
        self.watchdog_options = (u32::from(stop) << 17) | (u32::from(standby) << 18);
    }
    fn wwdg_enabled(&self) -> bool {
        const WWDGEN: u32 = 1 << 11;
        self.rcc.read(crate::rcc::reg::APB1ENR1) & WWDGEN != 0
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
    }
    pub(crate) fn low_power_reset(&self) -> bool {
        self.programmer.low_power_reset(self.pwr.read(0) & 7)
    }
    pub(crate) fn debug_memory(&self, addr: u32, n: usize) -> bool {
        (0..n).all(|j| {
            addr.checked_add(j as u32).is_some_and(|a| {
                let i = (a & !0x08000000) as usize;
                i >= self.flash.len()
                    || self.programmer.options() & 255 == 0xaa && !self.programmer.code_only(i)
            })
        })
    }
    pub(crate) fn debug_visible(&self) -> bool {
        if self.programmer.options() & 255 == 0xcc {
            return false;
        }
        !self.power.stopped()
            || (!self.power.shutdown()
                && self.dbg[0] & (if self.power.resets() { 4 } else { 2 }) != 0)
    }
    pub(crate) fn debug_watchdogs(&mut self, at: Tick, hold: bool) {
        self.debug_hold = hold;
        self.schedule_can();
        self.sync_watchdogs(at);
    }
    fn route_lptim(&mut self, at: Tick) {
        if !self.lptim.configured() {
            return;
        }
        let mut levels = [[false; 3]; 5];
        let mut outputs = [false; 5];
        for (port, pin, af, i, signal) in [
            (PortId::B, 2, 1, 0, 3),
            (PortId::B, 5, 1, 0, 0),
            (PortId::B, 6, 1, 0, 2),
            (PortId::B, 7, 1, 0, 1),
            (PortId::C, 0, 1, 0, 0),
            (PortId::C, 1, 1, 0, 3),
            (PortId::C, 2, 1, 0, 1),
            (PortId::C, 3, 1, 0, 2),
            (PortId::A, 4, 14, 1, 3),
            (PortId::A, 5, 14, 1, 2),
            (PortId::A, 8, 14, 1, 3),
            (PortId::B, 1, 14, 1, 0),
            (PortId::C, 0, 14, 1, 0),
            (PortId::C, 3, 14, 1, 2),
        ] {
            let index = port.index();
            if self.alternate(port, pin, af) {
                if signal == 3 {
                    outputs[i] = true;
                    self.gpio[index].set_af_output(pin, self.lptim.output(i));
                } else {
                    levels[i][signal] |= self.gpio[index].pad_levels() & (1 << pin) != 0;
                }
            }
        }
        self.lptim.comparators(self.comp.value, at);
        for (i, pins) in levels.into_iter().enumerate().take(2) {
            self.lptim.route(i, outputs[i]);
            for (pin, high) in pins.into_iter().enumerate() {
                self.lptim.input(i, pin, high, at);
            }
        }
        self.deadline.set(None);
    }
    fn sync_lptim(&mut self, at: Tick) {
        use crate::rcc::reg::*;
        for (i, (en, rst, bit)) in [(APB1ENR1, APB1RSTR1, 31), (APB1ENR2, APB1RSTR2, 5)]
            .into_iter()
            .enumerate()
        {
            let gate = self.rcc.gate(en, bit);
            let reset = self.rcc.read(rst) & (1 << bit) != 0;
            let rate = match self.rcc.read(CCIPR) >> (18 + i * 2) & 3 {
                0 if !self.power.stopped() => self.rcc.pclk1_hz(),
                1 if self.rcc.read(CSR) & 2 != 0 => 32000,
                2 if !self.power.stopped() => 16000000,
                3 if self.rcc.read(BDCR) & 2 != 0 => 32768,
                _ => 0,
            };
            self.lptim.clock(
                i,
                at,
                self.rcc.hclk_hz(),
                if gate { rate } else { 0 },
                gate,
                reset,
            );
        }
        self.deadline.set(None);
        self.route_lptim(at);
    }
    fn write_lptim(&mut self, i: usize, off: u32, v: u32, lanes: u32) {
        self.sync_lptim(self.now);
        let v = if off == 16 { v & 7 } else { v };
        let lanes = if i == 0 {
            lanes
        } else {
            lanes & mimop_stm32_common::ip::lptim::without_encoder(off)
        };
        if let Err(reason) = self.lptim.write(i, off, v, lanes, self.now) {
            self.attention.set_unsupported(reason.into());
        }
        self.route_lptim(self.now);
    }
    fn sync_watchdogs(&mut self, at: Tick) {
        if self.lptim.configured() {
            self.sync_lptim(at);
        }
        const DBG_IWDG_STOP: u32 = 1 << 12;
        const DBG_WWDG_STOP: u32 = 1 << 11;
        let mut freeze_i = self.debug_hold && self.dbg[1] & DBG_IWDG_STOP != 0;
        let freeze_w = self.debug_hold && self.dbg[1] & DBG_WWDG_STOP != 0 || self.power.stopped();
        if self.power.stopped() {
            const IWDG_STOP: u32 = 1 << 17;
            const IWDG_STDBY: u32 = 1 << 18;
            let bit = if matches!(
                self.power,
                PowerState::Stop {
                    mode: crate::sleep::StopMode::Standby
                }
            ) {
                IWDG_STDBY
            } else {
                IWDG_STOP
            };
            freeze_i |= self.power.shutdown() || self.watchdog_options & bit == 0;
        }

        let pclk = if !freeze_w && self.wwdg_enabled() {
            self.rcc.pclk1_hz()
        } else {
            0
        };
        self.wwdg.clock(at.0, self.rcc.hclk_hz(), pclk);

        if self.iwdg.running || self.iwdg.read(mimop_stm32_common::ip::iwdg::SR) != 0 {
            self.iwdg
                .clock(at.0, if freeze_i { 0 } else { self.rcc.hclk_hz() });
        }
        if self.iwdg.running {
            self.rcc.force_lsi();
        }
        self.deadline.set(None);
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

    fn check_dac_clock(&mut self) {
        if let Err(reason) = self
            .dac
            .check_hold_clock(self.rcc.read(crate::rcc::reg::CSR) & 2 != 0)
        {
            self.attention.set_unsupported(reason.into());
        }
    }
    // RM0351 §6.4.28. A routed external driver can be in either clock phase.
    fn sai_clock_lanes(&mut self, value: u32, mut lanes: u32) -> u32 {
        let old = self.rcc.read(CCIPR);
        for (shift, signal) in [(22, "SAI1_EXTCLK"), (24, "SAI2_EXTCLK")] {
            let mask = 3 << shift;
            if old & mask != mask || (old ^ value) & lanes & mask == 0 {
                continue;
            }
            let connected = crate::pin_functions::SIGNALS
                .iter()
                .any(|&(key, af, names)| {
                    if !names.contains(&signal) {
                        return false;
                    }
                    let port = &self.gpio[usize::from(key / 16)];
                    let n = usize::from(key % 16);
                    let [mode, low, high] = gpio_mux(port);
                    let afr = if n < 8 { low } else { high };
                    port.external_inputs()[n].is_some()
                        && mode >> (2 * n) & 3 == 2
                        && afr >> (4 * (n % 8)) & 15 == u32::from(af)
                });
            if !connected {
                lanes &= !mask;
                self.attention.set_unsupported_if_absent(|| {
                    format!("STM32L476 cannot switch away from disconnected {signal}")
                });
            }
        }
        lanes
    }

    fn write_rcc(&mut self, off: u32, v: u32, lanes: u32) {
        self.rcc.sync(self.now);
        let clocks = self.clocks();
        self.dirty.rcc = true;
        if matches!(off, AHB1ENR | AHB1RSTR) {
            self.dirty.dma = 3;
        }
        let adc_enabled = self.adc_enabled();
        if off == BDCR && self.pwr.read(0) & 256 == 0 {
            return;
        }
        self.sync_rtc();
        if off == AHB3RSTR && v & lanes & 1 != 0 {
            self.fmc = Default::default();
        }
        let lanes = if off == CCIPR {
            self.sai_clock_lanes(v, lanes)
        } else {
            lanes
        };
        self.rcc.write(off, v, lanes);
        if off == crate::rcc::reg::CSR {
            self.check_dac_clock();
        }
        if off == APB2RSTR && self.rcc.read(off) & (1 << 24) != 0 {
            *self.dfsdm = Default::default();
        }
        if matches!(off, APB2ENR | APB2RSTR) {
            self.dfsdm.gate(self.rcc.gate(0x60, 24), self.now);
            self.refresh_filter_sources();
            self.dirty.adc = true;
        }
        if off == APB1RSTR1 && self.rcc.read(off) & (1 << 30) != 0 {
            self.adc.opamp = Default::default();
        }
        if off == APB1RSTR1 && self.rcc.read(off) & (1 << 29) != 0 {
            self.dac = Default::default();
            self.adc.connect_dac(&self.dac);
            self.update_comp();
        }
        self.dac.enabled(self.rcc.gate(APB1ENR1, 29), self.now);
        if off == BDCR && self.rcc.read(BDCR) & 65536 != 0 {
            let old = self.rtc_lines();
            *self.rtc = Default::default();
            self.rtc.advance(self.now, true);
            self.update_rtc(old);
        }
        self.bind_rtc();
        self.sync_watchdogs(self.now);
        if let Some(reason) = self.rcc.take_error() {
            self.attention.set_unsupported(reason.into());
            return;
        }
        let reset = self.rcc.read(off);
        self.reset_links(off, reset);
        match off {
            AHB1RSTR => {
                if reset & 4096 != 0 {
                    self.crc = Default::default();
                }
                for d in 0..2 {
                    if reset & (1 << d) != 0 {
                        self.dma[d] = ChannelDma::new();
                        self.cselr[d] = DmaCselr::new();
                    }
                }
            }
            AHB2RSTR => {
                if reset & 8192 != 0 {
                    self.adc.reset(self.now);
                    self.route_watchdogs();
                }
                for id in PortId::ALL {
                    if reset & (1 << id.index()) != 0 {
                        self.gpio[id.index()].reset_registers(id);
                        self.reroute_ports();
                        self.ascr[id.index()] = 0;
                    }
                }
                self.sample_exti(false);
            }
            APB1RSTR1 if reset & (1 << crate::rcc::bit::PWREN) != 0 => {
                self.pwr = Pwr::default();
                self.update_pvd();
                self.check_limits();
            }
            APB2RSTR if reset & (1 << crate::rcc::bit::SYSCFGEN) != 0 => {
                let locks = self.syscfg.read(0x1c) & 15;
                self.syscfg = Syscfg::default();
                self.comp.csr = [0; 2];
                self.update_comp();
                self.syscfg.write(0x1c, locks, !0);
                self.remap_flash(false);
                self.sample_exti(true);
            }
            _ => {}
        }
        if self.adc_enabled() != adc_enabled {
            // Discard timer events from the interval in which ADC was gated.
            if self.adc_enabled() {
                self.sync_timers();
            }
            self.adc.set_clock(self.adc_enabled(), self.now);
            self.dirty.adc = true;
        }
        if matches!(off, APB1RSTR1 | APB2RSTR) {
            for id in TimId::ALL {
                let (en, bit) = id.gate();
                if off + (AHB1ENR - AHB1RSTR) == en && reset & (1 << bit) != 0 {
                    self.tim[id.index()].reset(self.now);
                    self.timer_requests.reset(id.index());
                }
            }
            self.rebuild_timer_inputs();
        }
        if matches!(off, APB1ENR1 | APB2ENR | APB1RSTR1 | APB2RSTR | CFGR) {
            self.refresh_timers();
            self.update_breaks();
        } else if off == CICR {
            self.update_breaks();
        }
        if matches!(off, AHB2RSTR | APB1ENR1 | APB2ENR | APB1RSTR1 | APB2RSTR) {
            self.rebuild_timer_routes();
            self.route_timers();
        }
        for u in &mut self.usart {
            let (en, bit) = u.id().gate();
            if off + (AHB1ENR - AHB1RSTR) == en && reset & (1 << bit) != 0 {
                self.dirty.usart(u.id());
                self.usart_rtc_events.invalidate(1 << u.id().index());
                u.reset();
            }
        }
        self.refresh_serial();
        self.bind_signal_clocks();
        if self.clocks() != clocks {
            self.check_limits();
        }
    }
}
impl RestoreState for Stm32l476Bus {
    fn validate_restored(&self) -> Result<(), StateError> {
        if !self.can.valid(1) {
            return Err(mimop::state::StateError::InvalidState("bxCAN".into()));
        }
        self.usb.host.validate_restored()?;
        if !self.rtc.clock.valid(self.now)
            || !self.rtc.rtc.valid()
            || !self.usb.device.valid_for(Instance::L476Fs)
        {
            return Err(StateError::InvalidState("OTG_FS".into()));
        }
        self.validate_links()?;
        for c in &self.cselr {
            c.validate_restored()?;
        }
        for d in &self.dma {
            d.validate_restored()?;
        }
        if self
            .tim
            .iter()
            .zip(TimId::ALL)
            .any(|(t, id)| !t.valid_saved_state(id))
            || !self.timer_requests.is_valid()
            || self.flash.len() != m::FLASH_SIZE as usize
            || self.sram.len() != m::SRAM_SIZE as usize
            || !self.rcc.valid(self.now)
            || !self.dfsdm.valid_at(self.now, self.rcc.gate(0x60, 24))
            || !self.comp.valid()
            || !self.dac.valid(self.now, dac_trigger)
            || !self.adc.valid(self.now, self.adc_enabled())
            || self.acr & !0x6707 != 0
            || self
                .dbg
                .into_iter()
                .zip(DBG_MASKS)
                .any(|(v, m)| v & !m != 0)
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
                let (_, enabled) = self.serial_clock(id);
                u.id() != id || !u.valid_kernel_state(self.now, enabled)
            })
        {
            return Err(StateError::InvalidState("STM32L476 bus state".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        for t in &mut self.tim {
            t.rebuild_caches();
        }
        self.timer_requests.rebuild_inputs(&self.tim);
        self.rtc.schedule(!self.power.stopped());
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.clock.next);
        self.invalidate_lines();
        self.deadline.set(None);
        self.usb.host.rebuild_caches();
        self.schedule_usb();
        self.can_changed();
        self.links.rebuild_port_caches();
        self.refresh_links();
        self.rebuild_timer_cache();
        self.bind_serial_clocks(false);
        self.serial_flow(true);
        self.bind_links();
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

impl Stm32l476Bus {
    fn blanking(&self) -> (u32, Option<Tick>, u16) {
        use crate::tim::TimId::*;
        let cfg = self.comp.csr;
        let mut blocked = 0;
        let mut due = None;
        let mut watched = 0;
        if (cfg[0] | cfg[1]) & 0x1c0000 != 0 {
            for (i, c) in cfg.into_iter().enumerate() {
                if c & 1 == 0 {
                    continue;
                }
                let sel = (c & 0x1c0000) >> 18;
                for (n, (id, ch)) in [(One, 4), (Two, 2), (Fifteen, 0)].into_iter().enumerate() {
                    if sel == 1 << n {
                        let (high, next) = self.tim[id.index()].blanking(ch);
                        watched |= 1 << id.index();
                        blocked |= u32::from(high) << i;
                        due = due.into_iter().chain(next).min();
                    }
                }
            }
        }
        (blocked, due, watched)
    }
    pub(super) fn analog_breaks(&mut self) {
        use crate::tim::TimId::*;
        let df = self.dfsdm.breaks();
        for (id, shift) in [
            (One, 0),
            (Eight, 2),
            (Fifteen, 0),
            (Sixteen, 1),
            (Seventeen, 2),
        ] {
            let i = id.index();
            if self.tim[i].analog_break(
                self.comp.value,
                (df >> shift) & if matches!(shift, 0 | 2) { 3 } else { 1 },
                self.now,
            ) {
                self.dirty.tim.insert(id);
                self.timer_cache.events.invalidate(1 << i);
                self.deadline.set(None);
                if self.timer_cache.has_outputs {
                    self.route_timers();
                }
            }
        }
    }
    fn update_comp(&mut self) {
        let old = self.comp.value;
        let cfg = self.comp.csr;
        if old == 0 && (cfg[0] | cfg[1]) & 1 == 0 {
            return;
        }
        let [pb2, pb3, pb4, pb6, pb7] = self.comp.pads.map(|x| x.unwrap_or(0));
        let vref = self.adc.internal.reference.unwrap_or(1212);
        let input = |ch: usize| self.adc.inputs[ch - 1].unwrap_or(0);
        let minus = [[input(16), input(13)], [pb3, pb7]];
        let pos = [
            if cfg[0] & 128 == 0 { input(14) } else { pb2 },
            if cfg[1] & 128 == 0 { pb4 } else { pb6 },
        ];
        let mut raw = 0;
        for (i, c) in cfg.into_iter().enumerate() {
            let sel = (c >> 4) & 7;
            let neg = match sel {
                0..=3 if (cfg[0] | cfg[1]) & (1 << 23) == 0 => 0,
                0..=3 if (cfg[0] | cfg[1]) & (1 << 22) == 0 => vref,
                0..=3 => vref * (sel + 1) / 4,
                4 | 5 => self
                    .dac
                    .voltage((sel - 4) as usize, true, 3300)
                    .unwrap_or(0),
                _ => minus[i]
                    .get((sel - 6) as usize)
                    .copied()
                    .unwrap_or(vref / 4),
            };
            let source = if c & (1 << 9) != 0 { 1 - i } else { i };
            let h = [0, 8, 15, 27][(c >> 16 & 3) as usize];
            raw |= u32::from(self.comp.sample(i, pos[source], neg, h, c & (1 << 15) != 0)) << i;
        }
        raw &= !self.blanking().0;
        self.comp.value = raw;
        if old != self.comp.value {
            self.drive_signals(signal::COMP1 | signal::COMP2, self.comp.value);
            self.lptim.comparators(self.comp.value, self.now);
            self.deadline.set(None);
            self.analog_breaks();
        }
        self.exti.internal(old << 21, raw << 21);
        self.dirty.exti |= old != raw;
    }
}
