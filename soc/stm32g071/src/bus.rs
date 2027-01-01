//! STM32G071 memory and strict MMIO routing (RM0444 memory map).
mod power;
mod rtc;
mod spi_i2c;
use crate::{
    adc::Adc,
    exti::Exti,
    gpio::{GpioPort, GpioPortInstance, PortId},
    memory_map as m,
    rcc::{self, Rcc},
    tim::{Tim, TimId},
    usart::{Usart, UsartId},
};
use mimop::{
    bus::{AccessWidth, BusAccessKind, BusAccessor, BusError},
    op_limits::BusAttention,
    time::Tick,
};
use mimop_stm32_common::ip::serial::TxFrame;
use mimop_stm32_common::ip::{
    dma_channel::{self, ChannelDma, ChannelDmaPort, DmaPortError, DmaStart},
    dmamux::Dmamux,
};
use spi_i2c::SerialBuses;

// Only calibration and flash-size halfwords are decoded; intervening system memory stays unmapped.
const FACTORY_CAL_BYTES: [u8; 58] = {
    let mut bytes = [0; 58];
    bytes[56] = 128;
    bytes[0] = 0xbf;
    bytes[1] = 0x03;
    bytes[2] = 0xe0;
    bytes[3] = 0x05;
    bytes[34] = 0xb7;
    bytes[35] = 0x04;
    bytes
};

// Keep conformance assertions anchored to the same decisions as pad dispatch.
const CTS_ROUTES: &[(usize, usize, usize, u32)] = &[
    (0, 0, 11, 1),
    (0, 1, 4, 4),
    (1, 0, 0, 1),
    (1, 3, 3, 0),
    (2, 0, 6, 6),
    (2, 1, 13, 1),
    (3, 0, 6, 4),
    (3, 1, 13, 4),
    (4, 1, 7, 4),
];
const RTS_ROUTES: &[(usize, usize, usize, u32)] = &[
    (0, 0, 12, 1),
    (0, 1, 3, 4),
    (1, 0, 1, 1),
    (1, 3, 4, 0),
    (2, 1, 1, 6),
    (2, 1, 12, 1),
    (3, 0, 15, 5),
    (3, 1, 1, 4),
    (3, 1, 14, 4),
    (3, 3, 2, 0),
    (4, 0, 15, 4),
];
const USART_TX_ROUTES: &[(usize, PortId, usize, u32)] = &[
    (0, PortId::A, 9, 1),
    (0, PortId::B, 6, 0),
    (1, PortId::A, 2, 1),
    (2, PortId::A, 2, 6),
    (3, PortId::A, 5, 4),
    (3, PortId::B, 10, 4),
    (3, PortId::B, 2, 4),
    (3, PortId::B, 8, 4),
    (3, PortId::C, 10, 0),
    (3, PortId::C, 4, 0),
    (3, PortId::D, 8, 0),
    (4, PortId::A, 0, 4),
    (4, PortId::C, 10, 1),
];
const USART_RX_ROUTES: &[(usize, PortId, usize, u32)] = &[
    (0, PortId::A, 10, 1),
    (0, PortId::B, 7, 0),
    (1, PortId::A, 3, 1),
    (2, PortId::A, 3, 6),
    (3, PortId::B, 0, 4),
    (3, PortId::B, 11, 4),
    (3, PortId::B, 9, 4),
    (3, PortId::C, 11, 0),
    (3, PortId::C, 5, 0),
    (3, PortId::D, 9, 0),
    (4, PortId::A, 1, 4),
    (4, PortId::C, 11, 1),
];

#[derive(Clone, Copy)]
enum Target {
    Flash(usize),
    Sram(usize),
    Rcc(u32),
    Gpio(usize, u32),
    Serial(crate::dma_map::Serial, u32),
    Usart(usize, u32),
    Tim(usize, u32),
    Dma(u32),
    Dmamux(u32),
    FlashIf(u32),
    Pwr(u32),
    Syscfg(u32),
    Rtc,
    Crc,
    Iwdg(u32),
    Lptim(usize, u32),
    Wwdg(u32),
    Dbg(u32),
    Comp(u32),
    Dac(u32),
    Adc(u32),
    Factory(u32),
    Exti(u32),
    Unimplemented(&'static str),
}
use mimop_stm32_common::bus::Register;
impl Target {
    fn register(&self, address: u32) -> Register {
        use Register::*;
        use Target::*;
        let off = address & 0x3fc;
        match self {
            // RM0444 §§4.4, 10.6, 11.6, 13.5, 21–30, 32.9, 33.8, 35.9.
            Dma(_) => WordOnly,
            Gpio(..) => Register::gpio(address),
            Crc => Register::crc(address),
            Serial(crate::dma_map::Serial::Spi(_), _) if off == 12 => Native,
            Serial(crate::dma_map::Serial::Spi(_), _) | Iwdg(_) | Wwdg(_) | Tim(..) | Pwr(_) => {
                ApbHalf
            }
            Serial(..) | Usart(..) if matches!(off, 36 | 40) => Native,
            Serial(..) | Usart(..) | Rtc | Syscfg(_) | Comp(_) | Dac(_) | Adc(_) | Lptim(..) => Apb,
            _ => Native,
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Stm32g071Bus {
    flash: Vec<u8>,
    sram: Vec<u8>,
    pub rcc: Rcc,
    #[serde(skip)]
    debug_hold: bool,
    #[serde(skip)]
    pub(crate) last_watchdog_reset: Option<(&'static str, Tick)>,
    rtc: Box<rtc::Backup>,
    crc: mimop_stm32_common::ip::crc::Crc,
    pub(crate) lptim: mimop_stm32_common::ip::lptim::Lptim,
    pub(crate) iwdg: mimop_stm32_common::ip::iwdg::Iwdg,
    pub(crate) wwdg: mimop_stm32_common::ip::wwdg::Wwdg,
    pub gpio: [GpioPort; 5],
    serial: SerialBuses,
    pub usart: [Usart; 5],
    pub tim: [Tim; 9],
    timer_requests: mimop_stm32_common::ip::tim::TimDmaRequests<9>,
    tim_extra: [[u32; 7]; 9],
    #[serde(skip)]
    timer_pads_configured: bool,
    pub dma: ChannelDma<7>,
    pub dmamux: Dmamux<7, 4>,
    comp: mimop_stm32_common::ip::comp::Pair,
    dac: mimop_stm32_common::ip::dac::Dac,
    pub adc: Adc,
    pub exti: Exti,
    pin_tx: [[Vec<TxFrame>; 16]; 5],
    #[serde(with = "mimop::state::array")]
    flash_if: [u32; 33],
    pub(crate) programmer: mimop_stm32_common::ip::flash::DoubleWord,

    pub(crate) stopped: bool,
    pwr: [u32; 20],
    syscfg: u32,
    vref: mimop_stm32_common::ip::vrefbuf::Vrefbuf,
    syscfg2: u32,
    lockup_break: bool,
    dbgmcu: [u32; 4],
    #[serde(rename = "halt")]
    attention: BusAttention,
    tick: Tick,
    dma_last_tick: u64,
    #[serde(skip)]
    code_epoch: u64,
    #[serde(skip)]
    sram_writes: Option<(u32, u32)>,
    #[serde(skip)]
    next_due: std::cell::Cell<Option<Option<Tick>>>,
    #[serde(skip)]
    pad_dirty: bool,
    #[serde(skip)]
    tim_events: mimop_stm32_common::boundary::Deadlines<9>,
    #[serde(skip)]
    usart_rtc_events: mimop_stm32_common::boundary::Deadlines<6>,
    #[serde(skip)]
    irq_dirty: u16,
    #[serde(skip)]
    irq_levels: u32,
}

pub struct GpioMut<'a> {
    before: u16,
    bus: &'a mut Stm32g071Bus,
    port: PortId,
}

impl GpioMut<'_> {
    pub fn set_external(&mut self, pin: usize, level: Option<bool>) {
        self.bus.set_external(self.port, pin, level);
    }
}
impl std::ops::Deref for GpioMut<'_> {
    type Target = GpioPort;
    fn deref(&self) -> &Self::Target {
        &self.bus.gpio[self.port.index()]
    }
}

impl std::ops::DerefMut for GpioMut<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.bus.gpio[self.port.index()]
    }
}

// Mirrors `set_external`: pad changes must reach timers, EXTI and SPI CS.
impl Drop for GpioMut<'_> {
    fn drop(&mut self) {
        let bus = &mut *self.bus;
        bus.sample_wkup(self.port, self.before);
        bus.next_due.set(None);
        bus.pad_dirty = true;
        bus.serial.select_port(&bus.gpio, self.port.index());
        bus.sample_pad_inputs();
        bus.sample_exti_edges();
    }
}
impl Stm32g071Bus {
    fn serial_flow(&mut self, restore: bool) {
        if restore || self.usart.iter().any(Usart::modem_enabled) {
            self.route_modem(restore);
        }
    }
    fn route_modem(&mut self, restore: bool) {
        let changed = mimop_stm32_common::ip::usart_v2::route_flow(
            &mut self.usart,
            &mut self.gpio,
            CTS_ROUTES,
            RTS_ROUTES,
            self.tick,
            restore,
        );
        if changed != 0 {
            self.next_due.set(None);
            self.irq_dirty |= ((changed & 3) | (u16::from(changed >= 4) << 2)) << 10;
            self.usart_rtc_events.invalidate(changed);
        }
    }

    pub(crate) fn canonicalize_state(&mut self) {
        for gpio in &mut self.gpio {
            for pin in 0..16 {
                gpio.set_af_output(pin, None);
            }
        }
    }
    pub(crate) fn valid_saved_state(&self) -> bool {
        (!self.stopped || matches!(self.pwr[0] & 7, 0 | 1 | 3 | 4))
            && self.pwr[4] & !0x13b == 0
            && self.flash.len() == m::FLASH_SIZE
            && self.sram.len() == m::SRAM_SIZE
            && self
                .gpio
                .iter()
                .zip(PortId::ALL)
                .all(|(gpio, id)| gpio.valid_saved_state(id))
            && self.serial.valid()
            && self.usart.iter().all(Usart::valid_saved_state)
            && self
                .tim
                .iter()
                .zip(TimId::ALL)
                .all(|(tim, id)| tim.valid_saved_state(id))
            && self.dma.valid_saved_state()
            && self.dmamux.valid_saved_state()
            && self.comp.valid()
            && self.dac.valid(self.tick, dac_trigger)
            && self.vref.valid(self.tick, 4)
            && self.adc.reference == self.vref.millivolts()
            && self.timer_requests.valid_for(TimId::ALL)
            && self.timer_requests.is_valid()
            && self.rtc.domain.clock.valid(self.tick)
            && self.rtc.domain.rtc.valid()
            && self.adc.valid_saved_state()
    }
    pub(crate) fn restore_caches(&mut self) {
        self.timer_requests.rebuild_inputs(&self.tim);
        self.update_rtc();
        self.invalidate_event_cache();
        self.serial.rebuild_caches();
        self.refresh_links();
        for tim in &mut self.tim {
            mimop::state::RestoreState::rebuild_caches(tim);
        }
        self.serial_clocks(true);
        self.serial_flow(true);
        self.update_timer_pads_configured();
        self.route_timer_outputs();
        self.serial.select(&self.gpio);
        self.next_due.set(None);
        self.pad_dirty = true;
        self.sram_writes = None;
    }
    fn memory_offset(address: u32, base: u32, len: usize, size: usize) -> Option<usize> {
        let offset = address.wrapping_sub(base);
        (offset <= (len - size) as u32 && address & (size as u32 - 1) == 0)
            .then_some(offset as usize)
    }

    #[inline]
    pub(crate) fn read_memory_fast(&self, address: u32, size: usize) -> Option<u32> {
        if address & (size as u32 - 1) != 0 {
            return None;
        }
        let i = (address & !m::FLASH_BASE) as usize;
        let (bytes, offset) = if i < m::FLASH_SIZE {
            (&self.flash[..], i)
        } else {
            let i = address.wrapping_sub(m::SRAM_BASE) as usize;
            if i >= m::SRAM_SIZE {
                return None;
            }
            (&self.sram[..], i)
        };
        Some(match size {
            1 => u32::from(bytes[offset]),
            2 => u32::from(u16::from_le_bytes(bytes.as_chunks::<2>().0[offset / 2])),
            4 => u32::from_le_bytes(bytes.as_chunks::<4>().0[offset / 4]),
            _ => unreachable!(),
        })
    }

    pub(crate) fn write_sram_fast(&mut self, address: u32, size: usize, value: u32) -> bool {
        let Some(offset) = Self::memory_offset(address, m::SRAM_BASE, m::SRAM_SIZE, size) else {
            return false;
        };
        let bytes = value.to_le_bytes();
        self.sram[offset] = bytes[0];
        if size >= 2 {
            self.sram[offset + 1] = bytes[1];
        }
        if size == 4 {
            self.sram[offset + 2] = bytes[2];
            self.sram[offset + 3] = bytes[3];
        }
        let end = address + size as u32;
        self.sram_writes = Some(match self.sram_writes {
            Some((start, old_end)) => (start.min(address), old_end.max(end)),
            None => (address, end),
        });
        true
    }

    pub const fn syscfg_writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0x01ff_07fb,
            0x18 => 0x10f,
            _ => 0,
        }
    }
    pub const fn dbg_writable_mask(offset: u32) -> u32 {
        match offset {
            4 => 6,
            8 => 0xc020_1c33,
            12 => 0x0007_8800,
            _ => 0,
        }
    }
    pub const fn flash_writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0x0005_0b07,
            8 | 12 => u32::MAX,
            0x10 => 0x0005_c3fb,
            0x14 => 0xff07_bfff,
            0x18 | 0x1c => 0xc100_0000,
            0x20 => 0x3f4f_ffff,
            _ => 0,
        }
    }
    fn fresh_flash_if() -> [u32; 33] {
        let mut regs = [0; 33];
        regs[0] = 0x600;
        regs[5] = 0xc000_0000;
        regs[8..=14].fill(0xf000_0000);
        regs[8] |= 3 << 17;
        regs[32] = 0xf000_0000;
        regs
    }
    /// PWR field masks from the STM32G071 SVD.
    pub const fn pwr_writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0x473f,
            4 => 0x7f,
            8 => 0x873b,
            12 => 0x33b,
            0x18 => 0x13b,
            0x20..=0x34 if offset & 3 == 0 => 0xffff,
            0x38 | 0x3c => 0x37f,
            0x40 | 0x44 => 0xffff,
            0x48 | 0x4c => 7,
            _ => 0,
        }
    }
    pub fn new(hse_hz: Option<u32>) -> Self {
        let flash_if = Self::fresh_flash_if();
        let mut pwr = [0; 20];
        pwr[0] = 0x200;
        pwr[2] = 0x8000;
        let mut bus = Self {
            flash: vec![0xff; m::FLASH_SIZE],
            sram: vec![0; m::SRAM_SIZE],
            debug_hold: false,
            last_watchdog_reset: None,
            rtc: Default::default(),
            crc: Default::default(),
            lptim: Default::default(),
            iwdg: mimop_stm32_common::ip::iwdg::Iwdg::new(mimop_stm32_common::ip::iwdg::G0),
            wwdg: mimop_stm32_common::ip::wwdg::Wwdg::new(mimop_stm32_common::ip::wwdg::G0),
            rcc: Rcc::new(hse_hz),
            gpio: PortId::ALL.map(GpioPort::new),
            serial: SerialBuses::new(),
            usart: UsartId::ALL.map(Usart::new),
            tim: TimId::ALL.map(Tim::new),
            timer_requests: Default::default(),
            tim_extra: {
                let mut extras = [[0; 7]; 9];
                for i in [0, 6] {
                    extras[i][4] = 1;
                }
                extras[0][5] = 1;
                extras
            },
            timer_pads_configured: false,
            dma: ChannelDma::new(),
            dmamux: Dmamux::new(),
            comp: Default::default(),
            dac: Default::default(),
            adc: Adc::new(),
            exti: Exti::new(),
            pin_tx: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
            flash_if,
            programmer: mimop_stm32_common::ip::flash::DoubleWord::new(false),

            stopped: false,
            pwr,
            syscfg: 0,
            vref: Default::default(),
            syscfg2: 0,
            lockup_break: false,
            dbgmcu: [0x460, 0, 0, 0],
            attention: BusAttention::default(),
            tick: Tick(0),
            dma_last_tick: 0,
            code_epoch: 0,
            sram_writes: None,
            next_due: std::cell::Cell::new(None),
            pad_dirty: true,
            tim_events: Default::default(),
            usart_rtc_events: Default::default(),
            irq_dirty: u16::MAX,
            irq_levels: 0,
        };
        bus.serial_clocks(true);
        bus.tim[6].write(crate::tim::reg::ARR, 0xffff, u32::MAX, Tick(0));
        bus
    }
    pub fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.flash[offset..offset + bytes.len()].copy_from_slice(bytes);
        self.code_epoch = self.code_epoch.wrapping_add(1);
    }
    pub fn load_sram(&mut self, offset: usize, bytes: &[u8]) {
        self.sram[offset..offset + bytes.len()].copy_from_slice(bytes);
        self.code_epoch = self.code_epoch.wrapping_add(1);
    }
    pub(crate) fn code_epoch(&self) -> u64 {
        self.code_epoch
    }
    pub(crate) fn take_sram_writes(&mut self) -> Option<(u32, u32)> {
        self.sram_writes.take()
    }
    pub(crate) fn invalidate_event_cache(&mut self) {
        self.tim_events.invalidate_all();
        self.usart_rtc_events.invalidate_all();
        self.irq_dirty = u16::MAX;
        self.next_due.set(None);
    }
    pub(crate) fn inherit_analog(&mut self, old: &Self) {
        self.comp.pads = old.comp.pads;
        self.adc.inherit_voltages(&old.adc);
    }
    pub(crate) fn auxiliary_voltage(&self, ch: u8) -> Option<u32> {
        if (200..205).contains(&ch) {
            return self.comp.pads[(ch - 200) as usize];
        }
        self.adc.internal.get(ch)
    }
    /// SRAM and externally driven wires survive SYSRESETREQ (RM0444 reset domain).
    pub(crate) fn rebuilt_for_reset(
        &mut self,
        hse_hz: Option<u32>,
        now: Tick,
        cause: mimop_stm32_common::ip::ResetCause,
    ) -> Self {
        let mut fresh = Self::new(hse_hz);
        fresh.flash_if[8] = self.flash_if[8];
        fresh.rcc.inherit(&self.rcc, cause);
        std::mem::swap(&mut fresh.dbgmcu, &mut self.dbgmcu);
        fresh.programmer = self
            .programmer
            .reset(self.programmer.launch || self.shutdown());
        fresh.flash = std::mem::take(&mut self.flash);
        if !self.resets() {
            fresh.sram = std::mem::take(&mut self.sram);
        } else if self.shutdown() {
            fresh.rcc.power_on();
        } else {
            if self.pwr[2] & 256 != 0 {
                fresh.sram = std::mem::take(&mut self.sram);
            }
            fresh.pwr[4] = self.pwr[4] | 256;
        }
        fresh.pin_tx = std::mem::take(&mut self.pin_tx);
        fresh.inherit_analog(self);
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
        fresh.tick = now;
        self.rtc.domain.advance(now, !self.stopped);
        fresh.rtc = std::mem::take(&mut self.rtc);
        fresh.rtc.domain.rtc.system_reset();
        fresh.bind_rtc();
        fresh.serial.inherit(&mut self.serial, now);
        fresh.refresh_links();
        fresh.serial.select(&fresh.gpio);
        for timer in &mut fresh.tim {
            timer.set_clock(false, 1, now);
        }
        fresh.dma_last_tick = now.0;
        fresh.code_epoch = self.code_epoch.wrapping_add(1);
        fresh
            .exti
            .set_previous(fresh.gpio.each_ref().map(GpioPort::pad_levels));
        let optr = fresh.programmer.options();
        if (optr ^ self.programmer.options()) & 0x3840_1f00 != 0 {
            fresh.attention.push_op_limit((
                "FLASH_OPTR BOR, RAM parity and reset pin effects unavailable".into(),
                format!("OPTR={optr:#010x}"),
            ));
        }
        if self.programmer.launch || self.shutdown() {
            fresh.flash_if[8] = optr;
        }
        if optr & (1 << 16) == 0 {
            fresh.write_iwdg(0, 0xcccc, !0);
        }
        if optr & (1 << 19) == 0 {
            fresh.wwdg.write(0, 255, !0);
            fresh.sync_watchdogs(now);
        }
        fresh
    }
    pub fn set_external(&mut self, port: PortId, pin: usize, level: Option<bool>) {
        let before = self.wake_levels(port);
        let changed = pin < 16 && self.gpio[port.index()].external_inputs()[pin] != level;
        self.gpio[port.index()].set_external(pin, level);
        if changed && let Some(i) = self.routed_rx(port, pin) {
            let high = self.gpio[port.index()].pad_levels() & (1 << pin) != 0;
            self.invalidate_usart(i);
            self.usart[i].rx_pad(high, self.tick);
        }
        if changed {
            self.spi_external(port.index() * 16 + pin);
            self.slave_input(port, pin);
        }
        self.sample_wkup(port, before);
        self.next_due.set(None);
        self.pad_dirty = true;
        self.serial.select_port(&self.gpio, port.index());
        self.sample_pad_inputs();
        self.sample_exti_edges();
    }
    pub fn gpio_mut(&mut self, port: PortId) -> GpioMut<'_> {
        GpioMut {
            before: self.wake_levels(port),
            bus: self,
            port,
        }
    }
    pub fn analog_output_millivolts(&self, pin: u8) -> Option<u32> {
        match pin {
            4 | 5 => self
                .dac
                .voltage(usize::from(pin - 4), false, self.adc.reference),
            _ => None,
        }
    }
    pub fn set_analog_input(&mut self, channel: u8, millivolts: Option<u32>) {
        if (200..205).contains(&channel) {
            self.comp.pads[(channel - 200) as usize] = millivolts.map(|v| v.min(3300));
        } else {
            self.adc.set_voltage(channel, millivolts);
        }
        self.update_comp();
    }
    pub fn sample_exti_edges(&mut self) {
        if !self.pad_dirty {
            return;
        }
        self.pad_dirty = false;
        if self.rtc.domain.rtc.watching_pins() {
            self.sample_rtc();
        }
        let edge = self.exti.sample_with_edges(
            self.gpio.each_ref().map(GpioPort::pad_levels),
            |line, high| {
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dmamux.edge(Some(line), Some(line), high);
                    self.irq_dirty |= 1 << 15;
                    self.next_due.set(None);
                }
            },
        );
        if edge & 4 != 0 {
            self.dac_input(mimop_stm32_common::ip::dac::Trigger::Exti9, self.tick);
        }
        let edge = edge & 3;
        if edge != 0
            && self.adc.trigger() == Some(mimop_stm32_common::ip::tim::trgo::Source::Exti11)
        {
            self.adc_edge(edge);
        }
    }
    pub fn exti_irq_lines(&self) -> [bool; 3] {
        self.exti.irq_lines()
    }
    pub fn take_exti_event(&mut self) -> bool {
        self.exti.take_event()
    }
    // RM0444 §33.5.14. CK shares RTS and NSS shares CTS.
    fn slave_input(&mut self, port: PortId, pin: usize) {
        use crate::usart::{bit, reg};
        let selected = |p: usize, n: usize, af: u32| {
            let g = &self.gpio[p];
            (g.config(0) >> (n * 2)) & 3 == 2
                && (g.config(32 + 4 * (n / 8) as u32) >> (4 * (n % 8))) & 15 == af
        };
        let Some(&(i, p, n, _)) = RTS_ROUTES.iter().chain(CTS_ROUTES).find(|&&(i, p, n, af)| {
            port.index() == p
                && pin == n
                && selected(p, n, af)
                && self.usart[i].config(reg::CR2).unwrap_or(0) & bit::CR2_SLVEN != 0
        }) else {
            return;
        };
        let level = |p: usize, n: usize| self.gpio[p].pad_levels() & (1 << n) != 0;
        let nss = CTS_ROUTES
            .iter()
            .any(|&(j, p, n, af)| i == j && selected(p, n, af) && level(p, n));
        if (!nss || self.usart[i].config(reg::CR2).unwrap_or(0) & bit::CR2_DIS_NSS != 0)
            && !RTS_ROUTES
                .iter()
                .any(|&(j, q, m, _)| (i, p, n) == (j, q, m))
        {
            return;
        }
        let data = if self.usart[i].swapped() {
            USART_TX_ROUTES
        } else {
            USART_RX_ROUTES
        };
        let rx = data
            .iter()
            .any(|&(j, p, n, af)| i == j && selected(p.index(), n, af) && level(p.index(), n));
        let ck = level(p, n);
        self.invalidate_usart(i);
        self.usart[i].slave_edge(self.tick, nss, ck, rx);
    }
    pub(crate) fn serial_output(&self, port: PortId, pin: usize) -> Option<bool> {
        let gpio = &self.gpio[port.index()];
        let af = gpio.config(32 + 4 * (pin / 8) as u32) >> (4 * (pin % 8)) & 15;
        if af == 7
            && let Some(i) = match (port.index(), pin) {
                (0, 0 | 6 | 11) | (1, 0 | 10) => Some(0),
                (0, 2 | 7 | 12) | (1, 5 | 11) => Some(1),
                _ => None,
            }
        {
            return (self.comp.csr[i] & 1 != 0).then_some(self.comp.value & (1 << i) != 0);
        }
        for &(i, p, n, f) in RTS_ROUTES {
            if (p, n, f) == (port.index(), pin, af) {
                let u = &self.usart[i];
                return u.rts_high().or_else(|| u.clock_level());
            }
        }
        for (i, u) in self.usart.iter().enumerate() {
            let routes = if u.swapped() {
                USART_RX_ROUTES
            } else {
                USART_TX_ROUTES
            };
            if routes.contains(&(i, port, pin, af)) {
                use crate::usart::{bit, reg};
                if u.config(reg::CR2).unwrap_or_default() & bit::CR2_SLVEN != 0 {
                    let nss = CTS_ROUTES.iter().any(|&(j, p, n, f)| {
                        let g = &self.gpio[p];
                        i == j
                            && g.config(0) >> (n * 2) & 3 == 2
                            && g.config(32 + 4 * (n / 8) as u32) >> (4 * (n % 8)) & 15 == f
                            && g.pad_levels() & (1 << n) != 0
                    });
                    return u.slave_pad(nss);
                }
                return u.tx_pad_at(self.tick);
            }
        }
        None
    }
    fn routed_rx(&self, port: PortId, pin: usize) -> Option<usize> {
        if pin >= 16 {
            return None;
        }
        let gpio = &self.gpio[port.index()];
        if (gpio.config(0) >> (pin * 2)) & 3 != 2 {
            return None;
        }
        let afr = gpio.config(if pin < 8 { 0x20 } else { 0x24 });
        let selected_af = (afr >> ((pin % 8) * 4)) & 15;
        self.usart.iter().enumerate().find_map(|(i, u)| {
            let routes = if u.swapped() ^ u.single_wire() {
                USART_TX_ROUTES
            } else {
                USART_RX_ROUTES
            };
            routes.contains(&(i, port, pin, selected_af)).then_some(i)
        })
    }
    pub fn inject_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, now: Tick) -> bool {
        let Some(i) = self.routed_rx(port, pin) else {
            return false;
        };
        self.invalidate_usart(i);
        self.usart[i].inject_rx(data, now);
        self.next_due.set(None);
        true
    }
    pub fn push_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, at: Tick) -> bool {
        let Some(i) = self.routed_rx(port, pin) else {
            return false;
        };
        self.next_due.set(None);
        self.invalidate_usart(i);
        self.usart[i].push_rx(data, at)
    }
    pub fn push_rx_error_on_pin(
        &mut self,
        port: PortId,
        pin: usize,
        data: u16,
        error: mimop::fault::UartLineError,
        at: Tick,
    ) -> bool {
        let Some(i) = self.routed_rx(port, pin) else {
            return false;
        };
        self.next_due.set(None);
        self.invalidate_usart(i);
        self.usart[i].push_rx_error(data, error, at)
    }
    fn wwdg_enabled(&self) -> bool {
        const WWDGEN: u32 = 1 << 11;
        self.rcc.read(crate::rcc::reg::APBENR1) & WWDGEN != 0
    }
    fn read_wwdg(&self, off: u32) -> u32 {
        if !self.wwdg_enabled() {
            return 0;
        }
        let mut w = self.wwdg;
        w.sync(self.tick.0);
        w.read(off)
    }
    fn write_wwdg(&mut self, off: u32, v: u32, lanes: u32) {
        if !self.wwdg_enabled() {
            return;
        }

        self.sync_watchdogs(self.tick);
        self.wwdg.write(off, v, lanes);
    }
    pub(crate) fn low_power_reset(&self) -> bool {
        self.programmer.low_power_reset(self.pwr[0] & 7)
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
        !self.stopped
            || (!self.shutdown() && self.dbgmcu[1] & (if self.resets() { 4 } else { 2 }) != 0)
    }
    pub(crate) fn debug_watchdogs(&mut self, at: Tick, hold: bool) {
        self.debug_hold = hold;
        self.sync_watchdogs(at);
    }
    /// Set FLASH_OPTR.IWDG_STOP and IWDG_STDBY before sleep (RM0444 §3.7.8).
    pub fn set_watchdog_options(&mut self, stop: bool, standby: bool) {
        self.flash_if[8] =
            (self.flash_if[8] & !(3 << 17)) | (u32::from(stop) << 17) | (u32::from(standby) << 18);
    }
    fn route_lptim(&mut self, at: Tick) {
        if !self.lptim.configured() {
            return;
        }
        let mut levels = [[false; 3]; 5];
        let mut outputs = [false; 5];
        for (port, pin, af, i, signal) in [
            (PortId::A, 0, 5, 0, 3),
            (PortId::B, 0, 5, 0, 3),
            (PortId::B, 2, 5, 0, 3),
            (PortId::B, 5, 5, 0, 0),
            (PortId::B, 6, 5, 0, 2),
            (PortId::B, 7, 5, 0, 1),
            (PortId::C, 0, 0, 0, 0),
            (PortId::C, 1, 0, 0, 3),
            (PortId::C, 12, 0, 0, 0),
            (PortId::C, 2, 0, 0, 1),
            (PortId::C, 3, 0, 0, 2),
            (PortId::D, 8, 2, 0, 3),
            (PortId::A, 4, 5, 1, 3),
            (PortId::A, 5, 5, 1, 2),
            (PortId::A, 8, 5, 1, 3),
            (PortId::B, 1, 5, 1, 0),
            (PortId::C, 0, 2, 1, 0),
            (PortId::C, 3, 2, 1, 2),
            (PortId::D, 6, 2, 1, 3),
        ] {
            let index = port.index();
            if self.gpio[index].config(0) >> (pin * 2) & 3 == 2
                && self.gpio[index].config(if pin < 8 { 32 } else { 36 }) >> (pin % 8 * 4) & 15
                    == af
            {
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
            self.lptim.route(
                i,
                outputs[i]
                    || self.dmamux.listens(Some(20 + i as u8), Some(20 + i as u8))
                    || self
                        .dac
                        .watches(mimop_stm32_common::ip::dac::Trigger::Lptim(i)),
            );
            for (pin, high) in pins.into_iter().enumerate() {
                self.lptim.input(i, pin, high, at);
            }
        }
        self.irq_dirty |= 0x30;
        self.next_due.set(None);
    }
    fn sync_lptim(&mut self, at: Tick) {
        let old = [self.lptim.output(0), self.lptim.output(1)];
        use crate::rcc::reg::*;
        for (i, (en, rst, bit)) in [(APBENR1, APBRSTR1, 31), (APBENR1, APBRSTR1, 30)]
            .into_iter()
            .enumerate()
        {
            let gate = self.rcc.gate(en, bit);
            let reset = self.rcc.read(rst) & (1 << bit) != 0;
            let rate = match self.rcc.read(CCIPR) >> (18 + i * 2) & 3 {
                0 if !self.stopped => self.rcc.pclk_hz(),
                1 if self.rcc.read(CSR) & 2 != 0 => 32000,
                2 if !self.stopped => 16000000,
                3 if self.rcc.read(BDCR) & 2 != 0 => 32768,
                _ => 0,
            };
            let old = self.lptim.output(i);
            self.lptim.clock(
                i,
                at,
                self.rcc.hclk_hz(),
                if gate { rate } else { 0 },
                gate,
                reset,
            );
            if old == Some(false) && self.lptim.output(i) == Some(true) {
                self.dac_input(mimop_stm32_common::ip::dac::Trigger::Lptim(i), at);
            }
        }
        self.irq_dirty |= 0x30;
        self.next_due.set(None);
        self.route_lptim(at);
        for (i, prev) in old.into_iter().enumerate() {
            let high = self.lptim.output(i) == Some(true);
            if high != (prev == Some(true)) && self.rcc.gate(AHBENR, 0) {
                let input = Some(20 + i as u8);
                self.dmamux.edge(input, input, high);
                self.irq_dirty |= 1 << 15;
            }
        }
    }
    fn write_lptim(&mut self, i: usize, off: u32, v: u32, lanes: u32) {
        self.sync_lptim(self.tick);
        if let Err(reason) = self.lptim.write(
            i,
            off,
            v,
            if i == 1 && off == 36 {
                lanes & 3
            } else {
                lanes
            },
            self.tick,
        ) {
            self.attention.set_unsupported(reason.into());
        }
        self.route_lptim(self.tick);
    }
    fn sync_watchdogs(&mut self, at: Tick) {
        if self.lptim.configured() {
            self.sync_lptim(at);
        }
        const DBG_IWDG_STOP: u32 = 1 << 12;
        const DBG_WWDG_STOP: u32 = 1 << 11;
        let run_bit = if self.resets() { 18 } else { 17 };
        let freeze_i = self.shutdown()
            || self.stopped && self.flash_if[8] & (1 << run_bit) == 0
            || self.debug_hold && self.dbgmcu[2] & DBG_IWDG_STOP != 0;
        let freeze_w = self.stopped || self.debug_hold && self.dbgmcu[2] & DBG_WWDG_STOP != 0;

        let pclk = if !freeze_w && self.wwdg_enabled() {
            self.rcc.pclk_hz()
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
        self.next_due.set(None);
    }
    fn write_iwdg(&mut self, off: u32, v: u32, lanes: u32) {
        self.iwdg.sync(self.tick.0);
        self.iwdg.write(off, v, lanes);
        self.sync_watchdogs(self.tick);
    }
    #[inline]
    pub(crate) fn attention_pending(&self) -> bool {
        self.attention.pending()
    }
    pub fn halt_reason(&self) -> Option<&str> {
        self.attention.unsupported()
    }
    pub fn take_halt_reason(&mut self) -> Option<String> {
        self.attention.take_unsupported()
    }
    pub fn has_op_limits(&self) -> bool {
        self.attention.has_op_limits()
    }
    pub fn take_op_limits(&mut self) -> Vec<(String, String)> {
        self.attention.take_op_limits()
    }
    pub fn current_tick(&self) -> Tick {
        self.tick
    }
    fn adc_edge(&mut self, edges: u32) {
        if edges == 0 || !self.rcc.gate(rcc::reg::APBENR2, 20) {
            return;
        }
        self.adc.external(
            edges,
            self.tick.0,
            self.rcc.hclk_hz(),
            self.rcc.pclk_hz(),
            self.rcc.sysclk_hz(),
            self.rcc.read(rcc::reg::CCIPR) >> 30,
        );
        self.next_due.set(None);
        if let Some(reason) = self.adc.unsupported() {
            self.attention
                .set_unsupported(format!("unsupported STM32G071 {reason}"));
        }
    }
    fn adc_timer(&self) -> Option<(usize, Option<usize>)> {
        self.adc
            .trigger()?
            .timer()
            .filter(|_| self.rcc.gate(rcc::reg::APBENR2, 20))
    }
    /// Move to `now` inside a batch, which ends no later than the next event.
    pub(crate) fn set_quiet_tick(&mut self, now: Tick) {
        self.tick = now;
    }
    pub fn set_tick(&mut self, now: Tick) {
        let due = self.next_event();
        self.tick = now;
        if due.is_none_or(|due| due > now) {
            return;
        }
        if self.timer_requests.linked()
            || self.adc.trigger().is_some()
            || self.rcc.gate(rcc::reg::APBENR1, 29)
                && (self.dac.deadline().is_some() || self.dac.timers().next().is_some())
            || self.adc.watching()
            || self.vref.deadline().is_some()
        {
            let mut next = due;
            while let Some(t) = next.filter(|t| *t <= now) {
                self.tick = t;
                self.service_due(t);
                next = self.next_event();
            }
            self.tick = now;
        } else {
            self.service_due(now);
        }
    }
    fn reference_scale(csr: u32) -> u32 {
        if csr & 4 == 0 { 2048 } else { 2500 }
    }
    fn check_dac_clock(&mut self) {
        if let Err(reason) = self
            .dac
            .check_hold_clock(self.rcc.read(crate::rcc::reg::CSR) & 2 != 0)
        {
            self.attention.set_unsupported(reason.into());
        }
    }
    fn dac_edge(&mut self, i: usize, now: Tick) {
        self.dac_input(mimop_stm32_common::ip::dac::Trigger::Timer(i), now);
    }
    fn dac_input(&mut self, source: mimop_stm32_common::ip::dac::Trigger, now: Tick) {
        self.irq_dirty |= 16;
        self.next_due.set(None);
        if let Err(reason) =
            self.dac
                .signal(source, now, self.rcc.hclk_hz() / self.rcc.pclk_hz().max(1))
        {
            self.attention.set_unsupported(reason.into());
        }
    }
    fn service_due(&mut self, now: Tick) {
        if self.vref.deadline().is_some_and(|t| t <= now) {
            self.vref.sync(now, Self::reference_scale);
            self.adc.reference = self.vref.millivolts();
            self.adc.connect_dac(&self.dac);
            self.update_comp();
        }
        if self.rtc.domain.clock.next.is_some_and(|t| t <= now) {
            self.sync_rtc();
        }
        if self.programmer.deadline().is_some_and(|due| due <= now) {
            self.programmer.complete(now, &mut self.flash);
        }
        self.sync_watchdogs(now);
        if self.rcc.gate(rcc::reg::APBENR1, 29) && self.dac.deadline() == Some(now) {
            self.dac.sync(now);
            self.adc.connect_dac(&self.dac);
            self.update_comp();
        }
        if let Some(src) = self.adc.trigger()
            && let Some((i, _)) = src.timer()
        {
            self.invalidate_timer(i);
            let (_, edges) = self.timer_requests.sync_edges(i, &mut self.tim[i], now);
            self.adc_edge(src.edges(i, edges));
            if edges.trgo() & 1 != 0 {
                self.dac_edge(i, now);
            }
        }
        let oc = self.tim14_oc();
        // A disabled timer is rebased when its RCC gate opens.
        if self.rcc.read(rcc::reg::APBENR1) & 0x33 != 0
            || self.rcc.read(rcc::reg::APBENR2) & 0x78800 != 0
        {
            for i in 0..self.tim.len() {
                let changed =
                    if self.rcc.gate(rcc::reg::APBENR1, 29) && self.dac.timers().any(|t| t == i) {
                        let (changed, e) = self.timer_requests.sync_edges(i, &mut self.tim[i], now);
                        if e.trgo() & 1 != 0 {
                            self.dac_edge(i, now);
                        }
                        changed
                    } else {
                        self.timer_requests.sync(i, &mut self.tim[i], now)
                    };
                if changed || self.tim_events.at(i).is_some_and(|t| t <= now) {
                    self.invalidate_timer(i);
                }
            }
            if self.timer_requests.propagate(&mut self.tim, now) {
                self.invalidate_event_cache();
            }
        }
        if (self.comp.csr[0] | self.comp.csr[1]) & 0x1f00000 != 0 {
            self.update_comp();
        }
        self.route_tim14_oc(oc);
        // A frame ending on a PWM edge belongs to the old selection.
        self.serial.sync(now);
        self.serial.spi[0].drive_i2s(&mut self.gpio);
        for spi in &mut self.serial.spi {
            spi.drive_spi(&mut self.gpio);
        }
        if self.timer_pads_configured {
            self.route_timer_outputs();
        }
        self.pad_dirty = true;
        self.serial.select(&self.gpio);
        if self.timer_pads_configured {
            self.sample_timer_inputs();
        }
        if self.adc.trigger() == Some(mimop_stm32_common::ip::tim::trgo::Source::Exti11) {
            self.sample_exti_edges();
        }
        let mut serial_changed = false;
        for i in 0..self.usart.len() {
            if self.usart[i].sync_with_events(now)
                || self.usart_rtc_events.at(i).is_some_and(|t| t <= now)
            {
                self.invalidate_usart(i);
                serial_changed = true;
            }
        }
        if self.rcc.gate(rcc::reg::APBENR2, 20) {
            let previous = self.adc.watchdog_levels();
            self.adc.sync(
                now.0,
                self.rcc.hclk_hz(),
                self.rcc.pclk_hz(),
                self.rcc.sysclk_hz(),
                (self.rcc.read(rcc::reg::CCIPR) >> 30) & 3,
            );
            if previous != self.adc.watchdog_levels() {
                self.route_watchdog();
            }
        }
        if self.usart.iter().any(Usart::has_tx) {
            self.route_tx();
        }
        if now.0 > self.dma_last_tick {
            self.dma_last_tick = now.0;
            dma_channel::service(self, 0);
            self.timer_requests.clear();
        }
        if serial_changed {
            self.serial_flow(false);
        }
        self.next_due.set(None);
    }
    fn route_tx(&mut self) {
        for i in 0..self.usart.len() {
            for f in self.usart[i].take_tx() {
                for &(_, port, pin, af) in (if self.usart[i].swapped() {
                    USART_RX_ROUTES
                } else {
                    USART_TX_ROUTES
                })
                .iter()
                .filter(|(index, _, _, _)| *index == i)
                {
                    let p = port.index();
                    let moder = self.gpio[p].config(0);
                    let afr = self.gpio[p].config(if pin < 8 { 0x20 } else { 0x24 });
                    if (moder >> (pin * 2)) & 3 == 2 && (afr >> ((pin % 8) * 4)) & 15 == af {
                        self.pin_tx[p][pin].push(f)
                    }
                }
            }
        }
    }
    /// Keeps pin-data conformance checks tied to the routes used by pad dispatch.
    pub fn default_af_routes() -> Vec<(String, String)> {
        let mut routes = Vec::new();
        for (table, direction) in [(USART_TX_ROUTES, "TX"), (USART_RX_ROUTES, "RX")] {
            for &(index, port, pin, _) in table {
                routes.push((
                    format!("P{}{pin}", port.letter()),
                    format!("{}_{}", UsartId::ALL[index].name(), direction),
                ));
            }
        }
        for port in PortId::ALL {
            for pin in 0..16 {
                if port.capabilities().pads & (1 << pin) == 0 {
                    continue;
                }
                for af in 0..16 {
                    if let Some((timer, channel)) = Self::timer_route(port, pin, af) {
                        routes.push((
                            format!("P{}{pin}", port.letter()),
                            format!(
                                "{}_CH{}{}",
                                TimId::ALL[timer].name(),
                                channel % 4 + 1,
                                if channel >= 4 { "N" } else { "" }
                            ),
                        ));
                    }
                }
            }
        }
        routes
    }
    fn tim14_oc(&self) -> bool {
        self.rcc.gate(rcc::reg::APBENR2, 15)
            && self.tim[TimId::Fourteen as usize].output(0) == Some(true)
    }
    fn route_tim14_oc(&mut self, old: bool) {
        let high = self.tim14_oc();
        if high != old && self.rcc.gate(rcc::reg::AHBENR, 0) {
            self.dmamux.edge(Some(22), Some(22), high);
            self.irq_dirty |= 1 << 15;
            self.next_due.set(None);
        }
    }
    fn timer_route(port: PortId, pin: usize, af: u32) -> Option<(usize, usize)> {
        // RM0444 timer channels on the STM32G071RB LQFP64 alternate-function table
        // (cross-checked against stm32-metapac 21.0.0 STM32G071RB pin metadata).
        match (port, pin, af) {
            (PortId::A, 7, 2) => Some((0, 4)),
            (PortId::B, 0, 2) => Some((0, 5)),
            (PortId::B, 1, 2) => Some((0, 6)),
            (PortId::B, 13, 2) => Some((0, 4)),
            (PortId::B, 14, 2) => Some((0, 5)),
            (PortId::B, 15, 2) => Some((0, 6)),
            (PortId::D, 2, 2) => Some((0, 4)),
            (PortId::D, 3, 2) => Some((0, 5)),
            (PortId::D, 4, 2) => Some((0, 6)),
            (PortId::A, 2, 5) | (PortId::B, 14, 5) | (PortId::C, 1, 2) => Some((6, 0)),
            (PortId::A, 3, 5) | (PortId::B, 15, 5) | (PortId::C, 2, 2) => Some((6, 1)),
            (PortId::A, 1, 5) => Some((6, 4)),
            (PortId::B, 13, 5) => Some((6, 4)),
            (PortId::B, 15, 4) => Some((6, 4)),
            (PortId::F, 1, 2) => Some((6, 4)),
            (PortId::B, 6, 2) => Some((7, 4)),
            (PortId::B, 7, 2) => Some((8, 4)),
            (PortId::A, 8, 2) | (PortId::C, 8, 2) => Some((0, 0)),
            (PortId::A, 9, 2) | (PortId::B, 3, 1) | (PortId::C, 9, 2) => Some((0, 1)),
            (PortId::A, 10, 2) | (PortId::B, 6, 1) | (PortId::C, 10, 2) => Some((0, 2)),
            (PortId::A, 11, 2) | (PortId::C, 11, 2) => Some((0, 3)),
            (PortId::A, 0 | 5 | 15, 2) | (PortId::C, 4, 2) => Some((1, 0)),
            (PortId::A, 1, 2) | (PortId::B, 3, 2) | (PortId::C, 5, 2) => Some((1, 1)),
            (PortId::A, 2, 2) | (PortId::B, 10, 2) | (PortId::C, 6, 2) => Some((1, 2)),
            (PortId::A, 3, 2) | (PortId::B, 11, 2) | (PortId::C, 7, 2) => Some((1, 3)),
            (PortId::A, 6, 1) | (PortId::B, 4, 1) | (PortId::C, 6, 1) => Some((2, 0)),
            (PortId::A, 7, 1) | (PortId::B, 5, 1) | (PortId::C, 7, 1) => Some((2, 1)),
            (PortId::B, 0, 1) | (PortId::C, 8, 1) => Some((2, 2)),
            (PortId::B, 1, 1) | (PortId::C, 9, 1) => Some((2, 3)),
            (PortId::A, 4 | 7, 4) | (PortId::B, 1, 0) | (PortId::C, 12, 2) | (PortId::F, 0, 2) => {
                Some((5, 0))
            }
            (PortId::A, 6, 5) | (PortId::B, 8, 2) | (PortId::D, 0, 2) => Some((7, 0)),
            (PortId::A, 7, 5) | (PortId::B, 9, 2) | (PortId::D, 1, 2) => Some((8, 0)),
            _ => None,
        }
    }
    fn route_timer_outputs(&mut self) {
        if !self.timer_pads_configured {
            return;
        }
        for port in PortId::ALL {
            let i = port.index();
            for pin in 0..16 {
                let gpio = &self.gpio[i];
                let af = gpio.config(if pin < 8 { 0x20 } else { 0x24 }) >> ((pin % 8) * 4) & 15;
                if let Some((timer, channel)) = Self::timer_route(port, pin, af) {
                    let mode = gpio.config(0) >> (pin * 2) & 3;
                    let (g, b) = TimId::ALL[timer].gate();
                    let level = if mode == 2 && self.rcc.gate(g, b) {
                        self.tim[timer].output(channel)
                    } else {
                        None
                    };
                    self.gpio[i].set_af_output(pin, level);
                }
            }
        }
    }
    fn route_watchdog(&mut self) {
        let i = TimId::One.index();
        let selection = self.tim[i].peek(0x60) >> 14;
        if (3..=5).contains(&selection) {
            let high = self.adc.watchdog_levels() & (1 << (selection - 3)) != 0;
            if self
                .timer_requests
                .auxiliary(i, &mut self.tim[i], 0, high, self.tick)
            {
                self.invalidate_timer(i);
                self.next_due.set(None);
            }
        }
    }
    fn timer_aux(&mut self) {
        for (port, pin, af, id, signal) in [
            (PortId::A, 12, 2, TimId::One, 0),
            (PortId::A, 0, 2, TimId::Two, 0),
            (PortId::A, 15, 2, TimId::Two, 0),
            (PortId::A, 5, 2, TimId::Two, 0),
            (PortId::C, 4, 2, TimId::Two, 0),
            (PortId::D, 2, 1, TimId::Three, 0),
            (PortId::A, 11, 5, TimId::One, 2),
            (PortId::A, 6, 2, TimId::One, 1),
            (PortId::B, 12, 2, TimId::One, 1),
            (PortId::C, 13, 2, TimId::One, 1),
            (PortId::C, 14, 2, TimId::One, 2),
            (PortId::D, 5, 2, TimId::One, 1),
            (PortId::D, 9, 2, TimId::One, 2),
            (PortId::A, 9, 5, TimId::Fifteen, 1),
            (PortId::B, 12, 5, TimId::Fifteen, 1),
            (PortId::B, 8, 5, TimId::Fifteen, 1),
            (PortId::C, 15, 2, TimId::Fifteen, 1),
            (PortId::B, 5, 2, TimId::Sixteen, 1),
            (PortId::A, 10, 5, TimId::Seventeen, 1),
            (PortId::B, 4, 5, TimId::Seventeen, 1),
        ] {
            let index = port.index();
            let i = id.index();
            if self.gpio[index].config(0) >> (pin * 2) & 3 == 2
                && self.gpio[index].config(if pin < 8 { 32 } else { 36 }) >> (pin % 8 * 4) & 15
                    == af
            {
                let open_drain = signal != 0 && self.gpio[index].config(4) & (1 << pin) != 0;
                if signal != 0 {
                    let low = open_drain && self.tim[i].drives_break(signal);
                    self.gpio[index].set_af_output(pin, low.then_some(false));
                }
                if !self.tim[i].uses_aux(signal) {
                    continue;
                }
                let high = self.gpio[index].pad_levels() & (1 << pin) != 0;
                if self
                    .timer_requests
                    .auxiliary(i, &mut self.tim[i], signal, high, self.tick)
                {
                    if open_drain && self.tim[i].drives_break(signal) {
                        self.gpio[index].set_af_output(pin, Some(false));
                    }
                    self.invalidate_timer(i);
                    self.next_due.set(None);
                }
            }
        }
    }
    fn sample_pad_inputs(&mut self) {
        if self.timer_requests.auxiliary_inputs() {
            self.timer_aux();
        }
        if self.lptim.configured() {
            self.route_lptim(self.tick);
        }
        self.serial_flow(false);
        if self.timer_pads_configured || self.timer_requests.linked() {
            self.sample_timer_inputs();
        }
    }
    fn sample_timer_inputs(&mut self) {
        if !self.timer_pads_configured && !self.timer_requests.linked() {
            return;
        }
        for port in PortId::ALL {
            let i = port.index();
            let levels = self.gpio[i].pad_levels();
            for pin in 0..16 {
                let af =
                    self.gpio[i].config(if pin < 8 { 0x20 } else { 0x24 }) >> ((pin % 8) * 4) & 15;
                if let Some((timer, source)) = Self::timer_route(port, pin, af)
                    && self.gpio[i].config(0) >> (pin * 2) & 3 == 2
                    && self.tim[timer].uses_input(source)
                {
                    self.invalidate_timer(timer);
                    let high = levels & (1 << pin) != 0;
                    if let Some(src) = self.adc.trigger()
                        && src.timer().is_some_and(|(t, _)| t == timer)
                    {
                        let e = self.tim[timer].input_edges(source, high, self.tick);
                        self.adc_edge(src.edges(timer, e));
                    } else {
                        self.timer_requests.capture(
                            timer,
                            &mut self.tim[timer],
                            source,
                            high,
                            self.tick,
                        );
                    }
                }
            }
        }
        if self.timer_requests.propagate(&mut self.tim, self.tick) {
            self.invalidate_event_cache();
        }
    }
    fn update_timer_pads_configured(&mut self) {
        self.timer_pads_configured = PortId::ALL.into_iter().any(|port| {
            let gpio = &self.gpio[port.index()];
            (0..16).any(|pin| {
                if gpio.config(0) >> (pin * 2) & 3 != 2 {
                    return false;
                }
                let af = gpio.config(if pin < 8 { 0x20 } else { 0x24 }) >> ((pin % 8) * 4) & 15;
                Self::timer_route(port, pin, af).is_some()
            })
        });
    }
    pub fn take_tx_on_pin(&mut self, port: PortId, pin: usize) -> Vec<TxFrame> {
        if pin >= 16 {
            return Vec::new();
        }
        std::mem::take(&mut self.pin_tx[port.index()][pin])
    }
    pub fn hclk_hz(&self) -> u32 {
        self.rcc.hclk_hz()
    }
    pub fn pclk_hz(&self) -> u32 {
        self.rcc.pclk_hz()
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.next_due
            .get()
            .unwrap_or_else(|| self.refresh_event_cache())
    }
    #[inline(never)]
    fn refresh_event_cache(&self) -> Option<Tick> {
        if self.stopped {
            return self.stop_deadline();
        }
        let dma_due = self.rcc.gate(rcc::reg::AHBENR, 0) && (0..7).any(|i| self.ready(0, i));
        let dma_due = (dma_due || self.timer_requests.pending()).then_some(Tick(self.tick.0 + 1));
        self.tim_events.refresh(|i| {
            let t = &self.tim[i];
            if !t.scheduled() {
                return None;
            }
            mimop_stm32_common::boundary::earliest(
                self.timer_requests.next_event(i, t),
                t.output_deadline(&[true; 4]),
            )
        });
        self.usart_rtc_events.refresh(|i| {
            if i == self.usart.len() {
                self.rtc.domain.clock.next
            } else {
                self.usart[i].next_event()
            }
        });
        let next = self
            .usart_rtc_events
            .next()
            .into_iter()
            .chain(self.tim_events.next())
            .chain(self.blanking().1)
            .chain(if self.rcc.gate(rcc::reg::APBENR1, 29) {
                self.dac
                    .deadline()
                    .into_iter()
                    .chain(
                        self.dac
                            .timers()
                            .filter_map(|i| self.tim[i].trigger_deadline(None)),
                    )
                    .min()
            } else {
                None
            })
            .chain(self.vref.deadline())
            .chain(self.programmer.deadline())
            .chain(self.iwdg.deadline().map(Tick))
            .chain(self.lptim.deadline())
            .chain(self.wwdg.deadline().map(Tick))
            .chain(self.serial.events.next())
            .chain(dma_due)
            .chain(
                self.adc_timer()
                    .and_then(|(i, ch)| self.tim[i].trigger_deadline(ch)),
            )
            .chain(
                self.rcc
                    .gate(rcc::reg::APBENR2, 20)
                    .then(|| self.adc.next_event())
                    .flatten()
                    .map(Tick),
            )
            .min();
        self.next_due.set(Some(next));
        next
    }
    pub fn snapshot_bytes(&self) -> (Vec<u8>, Vec<u8>) {
        (self.flash.clone(), self.sram.clone())
    }
    pub fn snapshot_peripherals(&self) -> (Vec<u32>, Vec<u32>, Vec<TxFrame>) {
        let dma = (0..=0x90).step_by(4).map(|o| self.dma.read(o)).collect();
        let dmamux = (0..=0x144)
            .step_by(4)
            .map(|o| self.dmamux.read(o))
            .collect();
        let frames = self
            .pin_tx
            .iter()
            .flat_map(|pins| pins.iter().flat_map(|v| v.iter().copied()))
            .collect();
        (dma, dmamux, frames)
    }
    pub fn snapshot_state(&self) -> String {
        format!(
            "serial={:?};gpio={:?};usart={:?};tim={:?};tim_extra={:?};dma={:?};dmamux={:?};adc={:?};exti={:?};flash_if={:?};pwr={:?};syscfg={};syscfg2={};lockup_break={};dbgmcu={:?};pin_tx={:?};programmer={:?};dma_last_tick={}",
            self.serial,
            self.gpio,
            self.usart,
            self.tim,
            self.tim_extra,
            self.dma,
            self.dmamux,
            self.adc,
            self.exti,
            self.flash_if,
            self.pwr,
            self.syscfg,
            self.syscfg2,
            self.lockup_break,
            self.dbgmcu,
            self.pin_tx,
            self.programmer,
            self.dma_last_tick
        )
    }
    pub fn irq_lines(&self) -> [bool; 3] {
        [
            self.usart[0].irq_line(),
            self.usart[1].irq_line(),
            self.usart[2..].iter().any(Usart::irq_line),
        ]
    }
    pub(crate) fn core_lockup(&mut self, now: Tick) {
        if self.syscfg2 & 1 == 0 {
            return;
        }
        self.lockup_break = true;
        self.system_break(true, now);
    }
    pub(crate) fn flash_break(&mut self, now: Tick) {
        if self.syscfg2 & 8 != 0 {
            self.system_break(self.programmer.read(24) & (1 << 31) != 0, now);
        }
    }
    fn system_break(&mut self, memory_fault: bool, now: Tick) {
        // Clearing an ECC flag must not release a break that lockup still holds.
        let active = memory_fault || self.lockup_break;
        for id in [TimId::One, TimId::Fifteen, TimId::Sixteen, TimId::Seventeen] {
            self.tim[id.index()].system_break(active, now);
            self.invalidate_timer(id.index());
        }
        self.route_timer_outputs();
        self.timer_aux();
        self.next_due.set(None);
    }
    fn invalidate_timer(&mut self, i: usize) {
        self.tim_events.invalidate(1 << i);
        self.irq_dirty |= if i == 0 { 3 } else { 2 << i };
    }
    fn invalidate_usart(&mut self, i: usize) {
        self.usart_rtc_events.invalidate(1 << i);
        self.irq_dirty |= 1 << (10 + i.min(2));
    }
    fn timer_irq(&self, i: usize) -> bool {
        match i {
            0 => {
                self.tim[0].break_irq()
                    || self.tim[0].update_irq()
                    || self.tim[0].trigger_commutation_irq()
            }
            1 => self.tim[0].compare_irq(),
            4 | 5 => {
                self.tim[i - 1].irq()
                    || self.lptim.irq(i - 4)
                    || i == 4 && self.rcc.gate(rcc::reg::APBENR1, 29) && self.dac.irq()
            }
            _ => self.tim[i - 1].irq(),
        }
    }
    pub fn timer_irq_lines(&self) -> [bool; 10] {
        std::array::from_fn(|i| self.timer_irq(i))
    }
    // ARMv6-M needs all asserted levels again after a pending bit is cleared.
    pub(crate) fn interrupt_levels(&mut self) -> u32 {
        let dirty = std::mem::take(&mut self.irq_dirty);
        if dirty != 0 {
            let mut levels = self.irq_levels;
            mimop_stm32_common::boundary::sample_lines(
                &[
                    13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 27, 28, 29, 9, 10, 11,
                ],
                dirty,
                0,
                |i| match i {
                    0..=9 => self.timer_irq(i),
                    10..=12 => {
                        let u = &self.usart[i - 10];
                        (!self.stopped
                            && (u.irq_line()
                                || i == 12 && self.usart[3..].iter().any(Usart::irq_line)))
                            || (u.wake_irq()
                                && self.exti.read(0x80) & (1 << [25, 26, 28][i - 10]) != 0)
                    }
                    13 => self.dma.irq(0),
                    14 => self.dma.irq(1) || self.dma.irq(2),
                    _ => self.dmamux.irq() || (3..7).any(|ch| self.dma.irq(ch)),
                },
                |irq, high| levels = (levels & !(1 << irq)) | (u32::from(high) << irq),
            );
            self.irq_levels = levels;
        }
        self.irq_levels | self.serial_irq_levels()
    }
    fn tim_read(&mut self, i: usize, off: u32) -> u32 {
        if off == 0x50 {
            self.tim_extra[i][((off - 0x50) / 4) as usize]
        } else {
            // Counter polling preserves absolute deadlines until a phase or flag changes.
            let (value, changed) = self.tim[i].read_with_change(off, self.tick);
            if changed {
                self.invalidate_timer(i);
                self.next_due.set(None);
            }
            value
        }
    }
    fn tim_peek(&self, i: usize, off: u32) -> u32 {
        if off == 0x50 {
            self.tim_extra[i][((off - 0x50) / 4) as usize]
        } else {
            self.tim[i].peek(off)
        }
    }
    fn refresh_tim_clocks(&mut self) {
        let apb_div = self.rcc.hclk_hz() / self.rcc.pclk_hz();
        let divider = if apb_div == 1 {
            1
        } else {
            (apb_div / 2) as u64
        };
        for (i, id) in TimId::ALL.iter().copied().enumerate() {
            let (g, b) = id.gate();
            self.tim[i].set_clock(self.rcc.gate(g, b), divider, self.tick);
        }
    }
    fn decode(address: u32, size: usize) -> Option<Target> {
        let range = |base: u32, len: u32| {
            address
                .checked_sub(base)
                .filter(|&o| o < len && (o as usize) + size <= len as usize)
        };
        if let Some(o) =
            range(0, m::FLASH_SIZE as u32).or_else(|| range(m::FLASH_BASE, m::FLASH_SIZE as u32))
        {
            return Some(Target::Flash(o as usize));
        }
        if let Some(o) = range(m::SRAM_BASE, m::SRAM_SIZE as u32) {
            return Some(Target::Sram(o as usize));
        }
        if let Some(id) = SerialBuses::decode(address & !0x3ff) {
            return Some(Target::Serial(id, address & 0x3ff));
        }
        if let Some(o) = range(0x1fff_75a8, 4) {
            return Some(Target::Factory(o));
        }
        // RM0444, device electronic signature (KiB).
        if let Some(o) = range(0x1fff_75e0, 2) {
            return Some(Target::Factory(o + 56));
        }
        if let Some(o) = range(0x1fff_75ca, 2) {
            return Some(Target::Factory(o + 0x22));
        }
        if let Some(o) = range(m::RCC_BASE, 0x64) {
            return Some(Target::Rcc(o));
        }
        if let Some(o) = range(m::EXTI_BASE, 0x400) {
            return Some(Target::Exti(o));
        }
        if let Some(o) = range(m::DMA1_BASE, 0x94) {
            return Some(Target::Dma(o));
        }
        if let Some(o) = range(m::DMAMUX_BASE, 0x400) {
            return Some(Target::Dmamux(o));
        }
        if let Some(o) = range(0x40007400, 0x50) {
            return Some(Target::Dac(o));
        }
        if let Some(o) = range(m::ADC_BASE, 0x30c) {
            return Some(Target::Adc(o));
        }
        for (i, p) in PortId::ALL.iter().copied().enumerate() {
            if let Some(o) = range(p.base(), 0x2c) {
                return Some(Target::Gpio(i, o));
            }
        }
        let offset = address & 0x3ff;
        if offset < 0x30 {
            let id = match address & !0x3ff {
                m::USART1_BASE => Some(UsartId::Usart1),
                m::USART2_BASE => Some(UsartId::Usart2),
                m::USART3_BASE => Some(UsartId::Usart3),
                m::USART4_BASE => Some(UsartId::Usart4),
                m::LPUART1_BASE => Some(UsartId::Lpuart1),
                _ => None,
            };
            if let Some(id) = id {
                return Some(Target::Usart(id.index(), offset));
            }
        }
        for (i, id) in TimId::ALL.iter().copied().enumerate() {
            if let Some(o) = range(id.base(), 0x6c) {
                return Some(Target::Tim(i, o));
            }
        }
        const WWDG: u32 = 0x4000_2c00;
        if address.wrapping_sub(WWDG) < 12 {
            return Some(Target::Wwdg(address - WWDG));
        }
        if matches!(address & !1023, 0x4000_7c00 | 0x4000_9400)
            && (address & 1023 < 32 || (36..40).contains(&(address & 1023)))
        {
            return Some(Target::Lptim(
                usize::from(address >= 0x4000_9400),
                address & 1023,
            ));
        }
        const IWDG: u32 = 0x4000_3000;
        if address.wrapping_sub(IWDG) < 20 {
            return Some(Target::Iwdg(address - IWDG));
        }
        if let Some(o) = range(m::FLASH_IF_BASE, 0x84) {
            return Some(Target::FlashIf(o));
        }
        if let Some(o) = range(m::PWR_BASE, 0x50) {
            return Some(Target::Pwr(o));
        }
        if let Some(o) = range(0x40010200, 8) {
            return Some(Target::Comp(o));
        }
        if let Some(o) = range(m::SYSCFG_BASE, 0x100) {
            return Some(Target::Syscfg(o));
        }
        if let Some(o) = range(m::DBGMCU_BASE, 0x10) {
            return Some(Target::Dbg(o));
        }
        if matches!(address & !1023, 0x4000_2800 | 0x4000_b000) {
            return Some(Target::Rtc);
        }
        if address & !1023 == 0x4002_3000 {
            return Some(Target::Crc);
        }
        for &(name, base) in m::UNIMPLEMENTED {
            if range(base, 0x400).is_some() {
                return Some(Target::Unimplemented(name));
            }
        }
        None
    }
    fn check(address: u32, size: usize, kind: BusAccessKind) -> Result<Target, BusError> {
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        if !address.is_multiple_of(size as u32) {
            return Err(BusError::Alignment { address, width });
        }
        let t = Self::decode(address, size).ok_or(BusError::Unmapped { address })?;
        if matches!(t, Target::Flash(_)) && matches!(kind, BusAccessKind::Write) {
            return Ok(t);
        }
        Ok(t)
    }
    fn read_access(&mut self, address: u32, size: usize) -> Result<u32, BusError> {
        let i = (address & !0x08000000) as usize;
        if i < self.flash.len() && self.programmer.data_blocked(i) {
            return Ok(0);
        }
        if let Some(value) = self.read_memory_fast(address, size) {
            return Ok(value);
        }
        let target = Self::check(address, size, BusAccessKind::Read)?;
        if matches!(
            target,
            Target::Serial(..) | Target::Usart(..) | Target::Adc(..)
        ) {
            self.next_due.set(None);
        }
        if size != 4
            && Register::lanes(
                address,
                lane_mask(address, size),
                &mut self.attention,
                || target.register(address),
            )
            .is_none()
        {
            return Ok(0);
        }
        let (word, shift) = match target {
            Target::Serial(id, o) => (
                self.serial_access(id, o, lane_mask(o, size), None),
                (o & 3) * 8,
            ),
            Target::Flash(o) => return Ok(read_bytes(&self.flash, o, size)),
            Target::Sram(o) => return Ok(read_bytes(&self.sram, o, size)),
            Target::Factory(o) => return Ok(read_bytes(&FACTORY_CAL_BYTES, o as usize, size)),
            Target::Rcc(o) => (self.rcc.read(o & !3), (o & 3) * 8),
            Target::Exti(o) => (self.exti.read(o & !3), (o & 3) * 8),
            Target::Comp(o) => (
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    self.comp.read((o / 4) as usize)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Dac(o) => (
                if self.rcc.gate(rcc::reg::APBENR1, 29) {
                    self.dac.read(o & !3)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Adc(o) => (
                if self.rcc.gate(rcc::reg::APBENR2, 20) {
                    self.adc.read(
                        o & !3,
                        self.tick.0,
                        self.rcc.hclk_hz(),
                        self.rcc.pclk_hz(),
                        self.rcc.sysclk_hz(),
                        (self.rcc.read(rcc::reg::CCIPR) >> 30) & 3,
                    )
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Gpio(i, o) => {
                let p = PortId::ALL[i];
                let v = if self
                    .rcc
                    .gate(rcc::reg::IOPENR, p.index() as u8 + u8::from(p == PortId::F))
                {
                    self.gpio[i].read_lanes(o & !3, lane_mask(o, size))
                } else {
                    0
                };
                (v, (o & 3) * 8)
            }
            Target::Usart(i, o) => {
                let u = UsartId::ALL[i];
                let (gate, bit) = u.gate();
                let v = if self.rcc.gate(gate, bit) {
                    self.invalidate_usart(i);
                    {
                        let v = self.usart[i].read(o & !3, self.tick);
                        self.serial_flow(false);
                        v
                    }
                } else {
                    0
                };
                (v, (o & 3) * 8)
            }
            Target::Tim(i, o) => {
                let (g, b) = TimId::ALL[i].gate();
                let v = if self.rcc.gate(g, b) {
                    self.tim_read(i, o & !3)
                } else {
                    0
                };
                (v, (o & 3) * 8)
            }
            Target::Dma(o) => (
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dma.read(o & !3)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Dmamux(o) => (
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dmamux.read(o & !3)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::FlashIf(o) => (
                if !matches!(o & !3, 0 | 8 | 12 | 16 | 20 | 24 | 32..=56) {
                    let name = match o & !3 {
                        12 => "OPTKEYR",
                        24 | 28 => "ECCR",
                        36..=56 => "PCROP/WRP",
                        _ => "register",
                    };
                    self.attention
                        .set_unsupported(format!("unsupported FLASH {name} at +{o:#x}"));
                    0
                } else if matches!(o & !3, 16 | 20 | 24 | 32..=56) {
                    self.programmer.read(o & !3)
                } else {
                    self.flash_if.get((o / 4) as usize).copied().unwrap_or(0)
                },
                (o & 3) * 8,
            ),
            Target::Pwr(o) => (
                if self.rcc.gate(rcc::reg::APBENR1, 28) {
                    self.read_power(o)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Syscfg(o) => (
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    if o & !3 == 0 {
                        self.syscfg
                    } else if matches!(o & !3, 0x30 | 0x34) {
                        self.vref.read((o & !3) - 0x30)
                    } else if o & !3 == 0x18 {
                        self.syscfg2
                    } else {
                        0
                    }
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Rtc => (self.rtc_access(address & !3, None), (address & 3) * 8),
            Target::Crc => (
                if self.rcc.gate(rcc::reg::AHBENR, 12) {
                    self.crc
                        .read(mimop_stm32_common::ip::crc::Version::G0H7, address & 0x3fc)
                        .unwrap_or_else(|reason| {
                            self.attention.set_unsupported(format!(
                                "unsupported STM32G071 {reason} at {address:#x}"
                            ));
                            0
                        })
                } else {
                    0
                },
                (address & 3) * 8,
            ),
            Target::Lptim(i, o) => (
                {
                    if !self.lptim.configured() {
                        self.sync_lptim(self.tick);
                    }
                    if o & !3 == 28 {
                        self.next_due.set(None);
                    }
                    self.lptim.read_apb(i, o & !3, self.tick)
                },
                (o & 3) * 8,
            ),
            Target::Iwdg(o) => (self.iwdg.read(o & !3), (o & 3) * 8),
            Target::Wwdg(o) => (self.read_wwdg(o & !3), (o & 3) * 8),
            Target::Dbg(o) => (self.dbgmcu[(o / 4) as usize], (o & 3) * 8),
            Target::Unimplemented(name) => {
                self.attention
                    .set_unsupported(format!("unimplemented STM32G071 peripheral {name}"));
                return Ok(0);
            }
        };
        Ok((word >> shift) & low_mask(size))
    }
    fn write_access(&mut self, address: u32, size: usize, value: u32) -> Result<(), BusError> {
        if self.write_sram_fast(address, size, value) {
            return Ok(());
        }
        let target = Self::check(address, size, BusAccessKind::Write)?;
        if !matches!(target, Target::Flash(_) | Target::Sram(_)) {
            self.next_due.set(None);
        }
        if matches!(target, Target::Gpio(..) | Target::Rcc(..) | Target::Tim(..)) {
            self.pad_dirty = true;
        }
        let lanes = lane_mask(address, size);
        let Some((shifted, lanes)) =
            Register::write(address, value, lanes, &mut self.attention, || {
                target.register(address)
            })
        else {
            return Ok(());
        };
        match target {
            Target::Serial(id, o) => {
                self.serial_access(id, o, lanes, Some(shifted));
            }
            Target::Flash(i) => {
                self.programmer.store(
                    i,
                    size,
                    value,
                    self.tick,
                    self.rcc.hclk_hz(),
                    &mut self.flash,
                );
                self.next_due.set(None);
            }
            Target::Sram(o) => {
                self.sram[o..o + size].copy_from_slice(&value.to_le_bytes()[..size]);
                let end = address + size as u32;
                self.sram_writes = Some(match self.sram_writes {
                    Some((start, old_end)) => (start.min(address), old_end.max(end)),
                    None => (address, end),
                });
            }
            Target::Factory(_) => self
                .attention
                .set_unsupported("unsupported STM32G071 factory calibration write".into()),
            Target::Exti(o) => {
                self.exti.write(o & !3, shifted, lanes);
                if o & !3 == 0x80 {
                    self.update_rtc();
                }
            }
            Target::Comp(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    {
                        if shifted & 0x1f00000 != 0 {
                            for t in &mut self.tim {
                                t.sync(self.tick);
                            }
                        }
                        self.next_due.set(None);
                        self.comp
                            .write((o / 4) as usize, shifted, lanes, 0x81ffcbf1);
                        self.update_comp();
                    }
                }
            }
            Target::Dac(o) => {
                if self.rcc.gate(rcc::reg::APBENR1, 29) {
                    let div = self.rcc.hclk_hz() / self.rcc.pclk_hz().max(1);
                    if let Err(reason) = self.dac.write(
                        o & !3,
                        shifted,
                        self.tick,
                        div,
                        0x7fff7fff,
                        self.rcc.hclk_hz(),
                        dac_trigger,
                    ) {
                        self.attention.set_unsupported(reason.into());
                    }
                    if o & !3 == 0 {
                        self.check_dac_clock();
                    }
                    self.irq_dirty |= 16;
                    self.route_lptim(self.tick);
                    for i in self.dac.timers() {
                        self.tim[i].sync(self.tick);
                    }
                    self.adc.connect_dac(&self.dac);
                    self.update_comp();
                    self.invalidate_event_cache();
                }
            }
            Target::Adc(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 20) {
                    let old = self.adc_timer();
                    let previous = self.adc.watchdog_levels();
                    self.adc.write(
                        o & !3,
                        shifted,
                        lanes,
                        self.tick.0,
                        self.rcc.hclk_hz(),
                        self.rcc.pclk_hz(),
                        self.rcc.sysclk_hz(),
                        (self.rcc.read(rcc::reg::CCIPR) >> 30) & 3,
                    );
                    if previous != self.adc.watchdog_levels() {
                        self.route_watchdog();
                    }
                    if let Some((i, ch)) = self.adc_timer()
                        && old != Some((i, ch))
                    {
                        self.invalidate_timer(i);
                        self.tim[i].sync(self.tick);
                    }
                    if let Some(reason) = self.adc.unsupported() {
                        self.attention
                            .set_unsupported(format!("unsupported STM32G071 {reason}"));
                    }
                }
            }
            Target::Rcc(o) => {
                self.invalidate_event_cache();
                self.serial.sync(self.tick);
                let old = self.rcc.read(o & !3);
                if o & !3 == crate::rcc::reg::AHBRSTR && shifted & lanes & 4096 != 0 {
                    self.crc = Default::default();
                }
                if o & !3 == rcc::reg::BDCR && self.pwr[0] & 256 == 0 {
                    return Ok(());
                }
                self.sync_rtc();
                self.rcc.write(o & !3, shifted, lanes);
                if o & !3 == crate::rcc::reg::CSR {
                    self.check_dac_clock();
                }
                if o & !3 == rcc::reg::APBRSTR1 && self.rcc.read(o & !3) & (1 << 29) != 0 {
                    self.dac = Default::default();
                    self.adc.connect_dac(&self.dac);
                    self.update_comp();
                }
                self.dac
                    .enabled(self.rcc.gate(rcc::reg::APBENR1, 29), self.tick);
                if o & !3 == rcc::reg::BDCR && self.rcc.read(rcc::reg::BDCR) & 65536 != 0 {
                    *self.rtc = Default::default();
                    self.rtc.domain.advance(self.tick, true);
                }
                self.bind_rtc();
                self.sync_watchdogs(self.tick);
                if matches!(
                    o & !3,
                    rcc::reg::IOPRSTR | rcc::reg::AHBRSTR | rcc::reg::APBRSTR1 | rcc::reg::APBRSTR2
                ) {
                    let new = self.rcc.read(o & !3);
                    let asserted = new & !old;
                    if o & !3 == rcc::reg::IOPRSTR {
                        for (i, p) in PortId::ALL.iter().copied().enumerate() {
                            let bit = i + usize::from(p == PortId::F);
                            if asserted & (1 << bit) != 0 {
                                self.gpio[i].reset_registers(p);
                                self.reroute_ports();
                            }
                        }
                    }
                    if o & !3 == rcc::reg::AHBRSTR && asserted & 1 != 0 {
                        self.dma = ChannelDma::new();
                        self.dmamux = Dmamux::new()
                    }
                    if o & !3 == rcc::reg::AHBRSTR && asserted & (1 << 8) != 0 {
                        let options = self.flash_if[8];
                        self.flash_if = Self::fresh_flash_if();
                        self.flash_if[8] = options;
                        self.programmer = self.programmer.reset(false);
                    }
                    if o & !3 == rcc::reg::APBRSTR1 {
                        for (i, id) in TimId::ALL.iter().copied().enumerate() {
                            let (g, b) = id.gate();
                            if g == rcc::reg::APBENR1 && asserted & (1 << b) != 0 {
                                self.tim[i].reset(self.tick);
                                self.timer_requests.reset(i);
                                self.tim_extra[i] = [0; 7];
                            }
                        }
                        for (id, usart) in UsartId::ALL.iter().zip(&mut self.usart).skip(1) {
                            let (g, b) = id.gate();
                            if g == rcc::reg::APBENR1 && asserted & (1 << b) != 0 {
                                usart.reset()
                            }
                        }
                    }
                    if o & !3 == rcc::reg::APBRSTR2 && asserted & (1 << 14) != 0 {
                        self.usart[0].reset()
                    }
                    if o & !3 == rcc::reg::APBRSTR2 && asserted & (1 << 20) != 0 {
                        let mut reset = Adc::new();
                        reset.inherit_voltages(&self.adc);
                        self.adc = reset;
                        self.adc.connect_dac(&self.dac);
                        self.update_comp();
                        self.adc.reference = self.vref.millivolts();
                        self.adc.connect_dac(&self.dac);
                        self.update_comp();
                        self.route_watchdog();
                    }
                    if o & !3 == rcc::reg::APBRSTR2 {
                        for (i, id) in TimId::ALL.iter().copied().enumerate() {
                            let (g, b) = id.gate();
                            if g == rcc::reg::APBENR2 && asserted & (1 << b) != 0 {
                                self.tim[i].reset(self.tick);
                                self.timer_requests.reset(i);
                                self.tim_extra[i] = [0; 7];
                                if id == TimId::Fifteen {
                                    self.tim[i].write(
                                        crate::tim::reg::ARR,
                                        0xffff,
                                        u32::MAX,
                                        self.tick,
                                    );
                                }
                                if matches!(id, TimId::One | TimId::Fifteen) {
                                    self.tim_extra[i][4] = 1;
                                }
                                if id == TimId::One {
                                    self.tim_extra[i][5] = 1;
                                }
                            }
                        }
                    }
                    if o & !3 == rcc::reg::APBRSTR1 && asserted & (1 << 28) != 0 {
                        self.pwr = [0; 20];
                        self.pwr[0] = 0x200;
                        self.pwr[2] = 0x8000;
                    }
                    if o & !3 == rcc::reg::APBRSTR2 && asserted & 1 != 0 {
                        self.syscfg = 0;
                        self.comp.csr = [0; 2];
                        self.update_comp();
                        self.vref = Default::default();
                        self.adc.reference = 3300;
                        self.syscfg2 &= 0xf;
                    }
                }
                if let Some(s) = self.rcc.unsupported() {
                    self.attention
                        .set_unsupported(format!("unsupported STM32G071 {s}"))
                }
                if o & !3 == rcc::reg::CCIPR
                    && self.rcc.read(rcc::reg::CCIPR) & ((1 << 22) | (1 << 24)) != 0
                {
                    self.attention.set_unsupported(
                        "unsupported STM32G071 TIM1/TIM15 kernel clock selection".into(),
                    );
                }
                self.serial.clocks(&self.rcc, self.tick);
                self.serial.select(&self.gpio);
                self.refresh_tim_clocks();
                self.flash_break(self.tick);
                if self.rcc.hclk_hz() > 24_000_000 && self.flash_if[0] & 7 == 0
                    || self.rcc.hclk_hz() > 48_000_000 && self.flash_if[0] & 7 < 2
                {
                    self.attention.push_op_limit((
                        "STM32G071 FLASH latency for HCLK".into(),
                        format!(
                            "HCLK {} Hz, latency {}",
                            self.rcc.hclk_hz(),
                            self.flash_if[0] & 7
                        ),
                    ))
                }
                if (self.pwr[0] >> 9) & 3 == 2 && self.rcc.hclk_hz() > 16_000_000 {
                    self.attention.push_op_limit((
                        "STM32G071 VOS range for HCLK".into(),
                        format!(
                            "HCLK {} Hz, VOS {}",
                            self.rcc.hclk_hz(),
                            (self.pwr[0] >> 9) & 3
                        ),
                    ))
                }
                self.serial_clocks(false);
            }
            Target::Gpio(i, o) => {
                let p = PortId::ALL[i];
                if self
                    .rcc
                    .gate(rcc::reg::IOPENR, p.index() as u8 + u8::from(p == PortId::F))
                {
                    use crate::gpio::reg::{AFRH, AFRL, MODER};
                    let offset = o & !3;
                    let before = (self.serial.has_routes && matches!(offset, MODER | AFRL | AFRH))
                        .then(|| self.gpio[i].config(offset));
                    self.gpio[i].write(offset, shifted, lanes);
                    if matches!(offset & !3, 0 | 32 | 36) && self.serial.spi[0].i2s_selected() {
                        self.serial.spi[0].route_i2s(
                            0,
                            &mut self.gpio,
                            crate::pin_functions::SIGNALS,
                        );
                    }
                    if before.is_some_and(|old| old != self.gpio[i].config(offset)) {
                        self.reroute_ports();
                    }
                    if matches!(offset, MODER | AFRL | AFRH) {
                        self.update_timer_pads_configured();
                        self.route_timer_outputs();
                    }
                    self.serial.select_port(&self.gpio, i);
                    self.sample_pad_inputs();
                }
            }
            Target::Usart(i, o) => {
                let u = UsartId::ALL[i];
                let (g, b) = u.gate();
                if self.rcc.gate(g, b) {
                    self.invalidate_usart(i);
                    let modem = o & !3 == crate::usart::reg::CR3;
                    if modem {
                        // Latch CTS before enabling edge detection.
                        self.route_modem(false);
                    }
                    self.usart[i].write(o & !3, shifted, lanes, self.tick);
                    if modem {
                        self.route_modem(false);
                    } else {
                        self.serial_flow(false);
                    }
                    if let Some(s) = self.usart[i].unsupported() {
                        self.attention
                            .set_unsupported(format!("unsupported STM32G071 USART feature {s}"))
                    }
                }
            }
            Target::Tim(i, o) => {
                let oc = self.tim14_oc();
                self.invalidate_timer(i);
                let id = TimId::ALL[i];
                let (g, b) = id.gate();
                if self.rcc.gate(g, b) {
                    let off = o & !3;
                    if off == 0x50 {
                        let old = self.tim_extra[i][0];
                        let n =
                            mimop_stm32_common::ip::merge(old, shifted, lanes, id.extra_mask(off));
                        self.tim_extra[i][0] = n;
                        if n != old && n != 0 {
                            self.attention
                                .set_unsupported(format!("unsupported STM32G071 TIM {id:?} OR1"));
                        }
                    } else {
                        let watch = self
                            .adc
                            .trigger()
                            .filter(|s| s.timer().is_some_and(|(t, _)| t == i));
                        let dac = self
                            .dac
                            .watches(mimop_stm32_common::ip::dac::Trigger::Timer(i));
                        let before = (watch.is_some() || dac).then(|| {
                            self.timer_requests.sync(i, &mut self.tim[i], self.tick);
                            self.tim[i].trigger_levels()
                        });
                        if let Some(reason) = self.timer_requests.write(
                            i,
                            &mut self.tim[i],
                            off,
                            shifted,
                            lanes,
                            self.tick,
                        ) {
                            self.attention.set_unsupported(reason.into());
                        }
                        if self.timer_requests.propagate(&mut self.tim, self.tick)
                            || matches!(off, 8 | 24 | 28 | 32)
                        {
                            self.invalidate_event_cache();
                        }
                        if matches!(off, 8 | 24 | 28 | 68 | 0x60 | 0x64)
                            || off == 20 && shifted & 0x180 != 0
                        {
                            self.timer_aux();
                            if i == TimId::One.index() {
                                self.route_watchdog();
                            }
                        }
                        if matches!(off, 68 | 96 | 100) {
                            self.analog_breaks();
                        }
                        if let Some(levels) = before {
                            let e = self.tim[i].write_edges(levels, off, shifted & lanes);
                            if let Some(s) = watch {
                                self.adc_edge(s.edges(i, e));
                            }
                            if dac && e.trgo() & 1 != 0 {
                                self.dac_edge(i, self.tick);
                            }
                        }
                    }
                }
                self.update_comp();
                self.route_tim14_oc(oc);
                self.route_timer_outputs();
                self.serial.select(&self.gpio);
            }
            Target::Dma(o) => {
                self.dma_irq_dirty();
                if self.rcc.gate(rcc::reg::AHBENR, 0)
                    && let Some(ch) = self.dma.write(o & !3, shifted, lanes)
                {
                    match dma_channel::validate_start(self, 0, ch) {
                        DmaStart::Valid => {}
                        DmaStart::Unsupported(s) => self
                            .attention
                            .set_unsupported(format!("unsupported STM32G071 {s}")),
                    };
                    self.validate_mux(ch);
                }
            }
            Target::Dmamux(o) => {
                self.irq_dirty |= 1 << 15;
                if self.rcc.gate(rcc::reg::AHBENR, 0)
                    && let Some(s) = self.dmamux.write(o & !3, shifted, lanes)
                {
                    self.attention
                        .set_unsupported(format!("unsupported STM32G071 {s}"))
                }
                if self.lptim.configured() {
                    self.route_lptim(self.tick);
                }
                if self.rcc.gate(rcc::reg::AHBENR, 0) && o < 28 {
                    let ch = (o / 4) as usize;
                    if self.dma.read(8 + ch as u32 * 20) & 1 != 0 {
                        self.validate_mux(ch);
                    }
                }
            }
            Target::FlashIf(o) => {
                if o & !3 == 0 {
                    let old = self.flash_if[0];
                    self.flash_if[0] = mimop_stm32_common::ip::merge(
                        old,
                        shifted,
                        lanes,
                        Self::flash_writable_mask(0),
                    );
                    if self.rcc.hclk_hz() > 24_000_000 && self.flash_if[0] & 7 == 0
                        || self.rcc.hclk_hz() > 48_000_000 && self.flash_if[0] & 7 < 2
                    {
                        self.attention.push_op_limit((
                            "STM32G071 FLASH latency for HCLK".into(),
                            format!(
                                "HCLK {} Hz, latency {}",
                                self.rcc.hclk_hz(),
                                self.flash_if[0] & 7
                            ),
                        ))
                    }
                } else if let Some(reason) = self.programmer.write(
                    o & !3,
                    shifted,
                    lanes,
                    self.tick,
                    self.rcc.hclk_hz(),
                    self.flash.len(),
                ) {
                    self.attention.set_unsupported(reason.into());
                }
                if o & !3 == 24 {
                    self.flash_break(self.tick);
                }
            }
            Target::Pwr(o) => {
                if self.rcc.gate(rcc::reg::APBENR1, 28) && (o / 4) < 20 {
                    let idx = (o / 4) as usize;
                    if idx == 6 {
                        self.pwr[4] &= !(shifted & lanes & 0x13b);
                        return Ok(());
                    }
                    if idx == 1 && self.syscfg2 & 4 != 0 {
                        return Ok(());
                    }
                    self.pwr[idx] = mimop_stm32_common::ip::merge(
                        self.pwr[idx],
                        shifted,
                        lanes,
                        Self::pwr_writable_mask(o & !3),
                    );
                    if idx == 0 {
                        self.pwr[5] = if self.pwr[0] & (1 << 14) != 0 {
                            0x300
                        } else {
                            0
                        };
                    }
                    if o == 0 && (self.pwr[0] >> 9) & 3 == 2 && self.rcc.hclk_hz() > 16_000_000 {
                        self.attention.push_op_limit((
                            "STM32G071 VOS range for HCLK".into(),
                            format!(
                                "HCLK {} Hz, VOS {}",
                                self.rcc.hclk_hz(),
                                (self.pwr[0] >> 9) & 3
                            ),
                        ))
                    }
                }
            }
            Target::Syscfg(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    if o & !3 == 0 {
                        self.syscfg = mimop_stm32_common::ip::merge(
                            self.syscfg,
                            shifted,
                            lanes,
                            Self::syscfg_writable_mask(0),
                        );
                        if self.syscfg & 3 != 0 {
                            self.attention.set_unsupported(
                                "unsupported STM32G071 SYSCFG memory remap".into(),
                            );
                        }
                    } else if matches!(o & !3, 0x30 | 0x34) {
                        if let Err(reason) = self.vref.write(
                            (o & !3) - 0x30,
                            shifted,
                            lanes,
                            self.tick,
                            self.rcc.hclk_hz(),
                            4,
                            Self::reference_scale,
                        ) {
                            self.attention.set_unsupported(reason.into());
                        }
                        self.adc.reference = self.vref.millivolts();
                        self.adc.connect_dac(&self.dac);
                        self.update_comp();
                        self.next_due.set(None);
                    } else if o & !3 == 0x18 {
                        self.syscfg2 |= shifted & lanes & 15;
                        self.syscfg2 &= !(shifted & lanes & 0x100);
                        self.flash_break(self.tick);
                    }
                }
            }
            Target::Rtc => {
                self.rtc_access(address & !3, Some(shifted));
            }
            Target::Crc => {
                if self.rcc.gate(rcc::reg::AHBENR, 12)
                    && let Err(reason) = self.crc.write(
                        mimop_stm32_common::ip::crc::Version::G0H7,
                        address & 0x3fc,
                        shifted,
                        lanes,
                    )
                {
                    self.attention
                        .set_unsupported(format!("unsupported STM32G071 {reason} at {address:#x}"));
                }
            }
            Target::Lptim(i, o) => self.write_lptim(i, o & !3, shifted, lanes),
            Target::Iwdg(o) => self.write_iwdg(o & !3, shifted, lanes),
            Target::Wwdg(o) => self.write_wwdg(o & !3, shifted, lanes),
            Target::Dbg(o) => {
                let i = (o / 4) as usize;
                self.dbgmcu[i] = mimop_stm32_common::ip::merge(
                    self.dbgmcu[i],
                    shifted,
                    lanes,
                    Self::dbg_writable_mask(o & !3),
                );
            }
            Target::Unimplemented(name) => self
                .attention
                .set_unsupported(format!("unimplemented STM32G071 peripheral {name}")),
        }
        Ok(())
    }
    pub(crate) fn debug_patch(&mut self, a: u32, byte: u8) -> bool {
        match Self::decode(a, 1) {
            Some(Target::Flash(i)) => self.load_flash(i, &[byte]),
            Some(Target::Sram(i)) => self.load_sram(i, &[byte]),
            _ => return false,
        }
        true
    }
    pub fn peek(&self, address: u32, size: usize) -> Option<u32> {
        if !matches!(size, 1 | 2 | 4) {
            return None;
        }
        let target = Self::check(address, size, BusAccessKind::Read).ok()?;
        let word = match target {
            Target::Serial(id, o) => {
                if id.enabled(&self.rcc) {
                    self.serial.peek(id, o, lane_mask(o, size), self.tick)
                } else {
                    0
                }
            }
            Target::Flash(o) => return Some(read_bytes(&self.flash, o, size)),
            Target::Sram(o) => return Some(read_bytes(&self.sram, o, size)),
            Target::Factory(o) => return Some(read_bytes(&FACTORY_CAL_BYTES, o as usize, size)),
            Target::Rcc(o) => self.rcc.read(o & !3),
            Target::Exti(o) => self.exti.read(o & !3),
            Target::Comp(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    self.comp.read((o / 4) as usize)
                } else {
                    0
                }
            }
            Target::Dac(o) => {
                if self.rcc.gate(rcc::reg::APBENR1, 29) {
                    self.dac.read(o & !3)
                } else {
                    0
                }
            }
            Target::Adc(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 20) {
                    self.adc.peek(o & !3)
                } else {
                    0
                }
            }
            Target::Gpio(i, o) => {
                let p = PortId::ALL[i];
                if !self
                    .rcc
                    .gate(rcc::reg::IOPENR, p.index() as u8 + u8::from(p == PortId::F))
                {
                    0
                } else if o & !3 == 0x10 {
                    self.gpio[i].pad_levels() as u32
                } else if matches!(o & !3, 0x18 | 0x28) {
                    0
                } else {
                    self.gpio[i].config(o & !3)
                }
            }
            Target::Usart(i, o) => {
                let (g, b) = UsartId::ALL[i].gate();
                if self.rcc.gate(g, b) {
                    self.usart[i].peek(o & !3).unwrap_or(0)
                } else {
                    0
                }
            }
            Target::Tim(i, o) => {
                let (g, b) = TimId::ALL[i].gate();
                if self.rcc.gate(g, b) {
                    self.tim_peek(i, o & !3)
                } else {
                    0
                }
            }
            Target::Dma(o) => {
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dma.read(o & !3)
                } else {
                    0
                }
            }
            Target::Dmamux(o) => {
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dmamux.read(o & !3)
                } else {
                    0
                }
            }
            Target::FlashIf(o) => {
                if matches!(o & !3, 16 | 20 | 24 | 32..=56) {
                    self.programmer.read(o & !3)
                } else {
                    self.flash_if.get((o / 4) as usize).copied().unwrap_or(0)
                }
            }
            Target::Pwr(o) => {
                if self.rcc.gate(rcc::reg::APBENR1, 28) {
                    self.read_power(o)
                } else {
                    0
                }
            }
            Target::Syscfg(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    if o & !3 == 0 {
                        self.syscfg
                    } else if matches!(o & !3, 0x30 | 0x34) {
                        self.vref.read((o & !3) - 0x30)
                    } else if o & !3 == 0x18 {
                        self.syscfg2
                    } else {
                        0
                    }
                } else {
                    0
                }
            }
            Target::Rtc => self.rtc_peek(address)?,
            Target::Crc => {
                if self.rcc.gate(rcc::reg::AHBENR, 12) {
                    self.crc
                        .read(mimop_stm32_common::ip::crc::Version::G0H7, address & 0x3fc)
                        .ok()?
                } else {
                    0
                }
            }
            Target::Lptim(i, o) => self.lptim.read(i, o & !3, self.tick),
            Target::Iwdg(o) => self.iwdg.read(o & !3),
            Target::Wwdg(o) => self.read_wwdg(o & !3),
            Target::Dbg(o) => self.dbgmcu[(o / 4) as usize],
            Target::Unimplemented(_) => 0,
        };
        Some((word >> ((address & 3) * 8)) & low_mask(size))
    }
}
fn low_mask(size: usize) -> u32 {
    if size == 4 {
        u32::MAX
    } else {
        (1u32 << (size * 8)) - 1
    }
}
fn lane_mask(address: u32, size: usize) -> u32 {
    low_mask(size) << ((address & 3) * 8)
}
fn read_bytes(bytes: &[u8], o: usize, size: usize) -> u32 {
    let mut b = [0; 4];
    b[..size].copy_from_slice(&bytes[o..o + size]);
    u32::from_le_bytes(b)
}
impl BusAccessor<()> for Stm32g071Bus {
    fn probe(
        &self,
        _: &(),
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        let size = match width {
            AccessWidth::Byte => 1,
            AccessWidth::HalfWord => 2,
            AccessWidth::Word => 4,
        };
        if match kind {
            BusAccessKind::Read => self.read_memory_fast(address, size).is_some(),
            BusAccessKind::Write => {
                Self::memory_offset(address, m::SRAM_BASE, m::SRAM_SIZE, size).is_some()
            }
        } {
            return Ok(());
        }
        Self::check(address, size, kind).map(|_| ())
    }
    fn read8(&mut self, _: &(), address: u32) -> Result<u8, BusError> {
        self.read_access(address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        self.read_access(address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
        self.read_access(address, 4)
    }
    fn write8(&mut self, _: &(), address: u32, value: u8) -> Result<(), BusError> {
        self.write_access(address, 1, value as u32)
    }
    fn write16(&mut self, _: &(), address: u32, value: u16) -> Result<(), BusError> {
        self.write_access(address, 2, value as u32)
    }
    fn write32(&mut self, _: &(), address: u32, value: u32) -> Result<(), BusError> {
        self.write_access(address, 4, value)
    }
}
impl ChannelDmaPort<7> for Stm32g071Bus {
    fn source_busy(&self, a: u32) -> bool {
        self.programmer.waits(a, self.flash.len())
    }

    fn timer_burst(&self, address: u32) -> Option<(u32, u32)> {
        crate::tim::TimId::ALL
            .into_iter()
            .zip(&self.tim)
            .find(|(id, _)| id.base() + 0x4c == address)
            .map(|(id, t)| t.dma_window(id.base()))
    }
    fn dma(&self, _: usize) -> &ChannelDma<7> {
        &self.dma
    }
    fn dma_mut(&mut self, _: usize) -> &mut ChannelDma<7> {
        &mut self.dma
    }
    fn controller_clocked(&self, _: usize) -> bool {
        self.rcc.gate(rcc::reg::AHBENR, 0)
    }
    fn request(&self, _: usize, ch: usize) -> bool {
        let Some(id) = self.dmamux.selected_request(ch) else {
            return false;
        };
        if !self.dmamux.open(ch) {
            return false;
        }
        if id <= 4 {
            return self.dmamux.generated(id);
        }
        if let Some((spi_i2c, tx)) = crate::dma_map::serial_request(id) {
            return self.serial_dma(spi_i2c, tx);
        }
        if (8..=9).contains(&id) {
            return self.rcc.gate(rcc::reg::APBENR1, 29)
                && self.dac.dma.request(usize::from(id - 8));
        }
        if id == 5 {
            return self.adc.dma_request();
        }
        if let Some((i, tx)) = crate::dma_map::usart_request(id) {
            return if tx {
                self.usart[i].tx_dma_request()
            } else {
                self.usart[i].rx_dma_request()
            };
        }
        crate::dma_map::timer_request(id)
            .is_some_and(|(timer, mask)| self.timer_requests.is_requested(timer, mask))
    }
    fn read(&mut self, address: u32, width: usize) -> Result<u32, DmaPortError> {
        self.read_access(address, width).map_err(|_| DmaPortError)
    }
    fn write(&mut self, address: u32, width: usize, value: u32) -> Result<(), DmaPortError> {
        self.write_access(address, width, value)
            .map_err(|_| DmaPortError)
    }
    fn item_transferred(&mut self, _: usize, ch: usize) {
        if self.dma.read(8 + 20 * ch as u32) & (1 << 14) == 0 {
            self.dmamux.acknowledge(ch);
            self.irq_dirty |= 1 << 15;
        }
    }
    fn dma_irq_dirty(&mut self) {
        self.irq_dirty |= 7 << 13;
    }
    fn transfer_complete(&mut self, _: usize, ch: usize) {
        use mimop_stm32_common::ip::dma_channel::{
            bit::{DIR, MEM2MEM},
            reg::{CHANNEL_BASE, CHANNEL_STRIDE},
        };
        let base = CHANNEL_BASE + CHANNEL_STRIDE * ch as u32;
        let config = self.dma.read(base);
        if config & MEM2MEM == 0 {
            self.spi_dma_complete(self.dma.read(base + 8), config & DIR != 0);
        }
    }
}

fn dac_trigger(cr: u32) -> Option<mimop_stm32_common::ip::dac::Trigger> {
    use crate::tim::TimId::*;
    use mimop_stm32_common::ip::dac::Trigger::*;
    if cr & 2 == 0 {
        return Some(Direct);
    }
    Some(match cr >> 2 & 15 {
        0 => Software,
        1 => Timer(One as usize),
        2 => Timer(Two as usize),
        3 => Timer(Three as usize),
        5 => Timer(Six as usize),
        6 => Timer(Seven as usize),
        8 => Timer(Fifteen as usize),
        11 | 12 => Lptim(((cr >> 2 & 15) - 11) as usize),
        13 => Exti9,
        _ => return None,
    })
}

impl Stm32g071Bus {
    fn blanking(&self) -> (u32, Option<Tick>, u16) {
        use crate::tim::TimId::*;
        let cfg = self.comp.csr;
        let mut blocked = 0;
        let mut due = None;
        let mut watched = 0;
        if (cfg[0] | cfg[1]) & 0x1f00000 != 0 {
            for (i, c) in cfg.into_iter().enumerate() {
                if c & 1 == 0 {
                    continue;
                }
                let sel = (c & 0x1f00000) >> 20;
                for (n, (id, ch)) in [(One, 3), (One, 4), (Two, 2), (Three, 2), (Fifteen, 1)]
                    .into_iter()
                    .enumerate()
                {
                    if sel & (1 << n) != 0 {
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
        let df = 0u32;
        for (id, shift) in [(One, 0), (Fifteen, 0), (Sixteen, 0), (Seventeen, 0)] {
            let i = id.index();
            if self.tim[i].analog_break(
                self.comp.value,
                (df >> shift) & if matches!(shift, 0 | 2) { 3 } else { 1 },
                self.tick,
            ) {
                self.invalidate_timer(i);
                self.next_due.set(None);
            }
        }
    }
    fn update_comp(&mut self) {
        let old = self.comp.value;
        let cfg = self.comp.csr;
        if old == 0 && (cfg[0] | cfg[1]) & 1 == 0 {
            return;
        }
        let [_, pb3, pb4, pb6, pb7] = self.comp.pads.map(|x| x.unwrap_or(0));
        let vref = self.adc.internal.reference.unwrap_or(1212);
        let input = |ch| self.adc.external_voltage(ch).unwrap_or(0);
        let plus = [
            [
                input(18),
                self.comp.pads[0].unwrap_or_else(|| input(10)),
                input(1),
                0,
            ],
            [pb4, pb6, input(3), 0],
        ];
        let minus = [[input(9), input(17), input(0)], [pb3, pb7, input(2)]];
        let pos = [0, 1].map(|i| plus[i][(cfg[i] >> 8 & 3) as usize]);

        let mut raw = 0;
        for (i, c) in cfg.into_iter().enumerate() {
            let sel = (c >> 4) & 15;
            let neg = match sel {
                0..=3 => vref * (sel + 1) / 4,
                4 | 5 => self
                    .dac
                    .voltage((sel - 4) as usize, true, self.adc.reference)
                    .unwrap_or(0),
                _ => minus[i]
                    .get((sel - 6) as usize)
                    .copied()
                    .unwrap_or(vref / 4),
            };
            let source = if c & (1 << 11) != 0 { 1 - i } else { i };
            let h = [0, 10, 20, 30][(c >> 16 & 3) as usize];
            raw |= u32::from(self.comp.sample(i, pos[source], neg, h, c & (1 << 15) != 0)) << i;
        }
        raw &= !self.blanking().0;
        self.comp.value = raw;
        for (i, c) in cfg.into_iter().enumerate() {
            if c & 0x4001 == 0x4001 {
                self.comp.value ^= ((raw >> (1 - i)) & 1) << i;
            }
        }
        if old != self.comp.value {
            use crate::tim::TimId::*;
            for (id, ch) in [
                (One, 0),
                (One, 1),
                (Two, 0),
                (Two, 1),
                (Three, 0),
                (Three, 1),
            ] {
                let i = id.index();
                if let Some(level) = self.tim[i].comparator_input(ch, self.comp.value) {
                    let captured =
                        self.timer_requests
                            .capture(i, &mut self.tim[i], ch, level, self.tick);
                    self.invalidate_timer(i);
                    if let Some(src) = self.adc.trigger() {
                        self.adc_edge(src.edges(i, self.tim[i].capture_edges(captured)));
                    }
                }
            }
            self.lptim.comparators(self.comp.value, self.tick);
            self.next_due.set(None);
            self.irq_dirty |= 0x30;
            self.analog_breaks();
        }
        self.exti.comparator(old << 17, self.comp.value << 17);
    }
    pub(crate) fn comp_irq(&self) -> bool {
        self.exti.comp_irq()
    }
}

#[cfg(test)]
mod memory_fast_path_contract {
    use super::*;

    #[test]
    fn sram_write_range_covers_disjoint_stores_and_resets_on_take() {
        let mut bus = Stm32g071Bus::new(None);
        assert_eq!(bus.take_sram_writes(), None);
        bus.write32(&(), m::SRAM_BASE + 0x100, 0x1234_5678).unwrap();
        bus.write8(&(), m::SRAM_BASE + 0x10, 0xaa).unwrap();
        bus.write16(&(), m::SRAM_BASE + 0x180, 0xbbcc).unwrap();
        assert_eq!(
            bus.take_sram_writes(),
            Some((m::SRAM_BASE + 0x10, m::SRAM_BASE + 0x182))
        );
        assert_eq!(bus.take_sram_writes(), None);
        bus.write8(&(), m::SRAM_BASE + 0x20, 0xdd).unwrap();
        assert_eq!(
            bus.take_sram_writes(),
            Some((m::SRAM_BASE + 0x20, m::SRAM_BASE + 0x21))
        );
    }
}

// STM32_open_pin_data STM32G071RBTx, alternate function mapping.
#[test]
fn timer_channels_match_st_pin_data() {
    for &(pad, af, signals) in crate::pin_functions::SIGNALS {
        for &name in signals {
            if !name.starts_with("TIM") || !name.contains("_CH") {
                continue;
            }
            let port = if pad / 16 == 5 {
                PortId::F
            } else {
                PortId::ALL[usize::from(pad / 16)]
            };
            let (id, ch) = Stm32g071Bus::timer_route(port, usize::from(pad % 16), af.into())
                .unwrap_or_else(|| panic!("{name} on {pad} AF{af}"));
            let suffix = if ch >= 4 { "N" } else { "" };
            assert_eq!(
                name,
                format!("{}_CH{}{suffix}", TimId::ALL[id].name(), ch % 4 + 1)
            );
        }
    }
}
