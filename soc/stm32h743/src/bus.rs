//! RM0433 §2.3. Raw transfers are naturally aligned. The Mainline CPU
//! view can split unaligned accesses only inside one Normal window.
mod adc;
mod cache;
mod ramecc;
pub use ramecc::RamError;
mod bdma;
mod decode;
mod usb;
use decode::Block;
pub(crate) mod dma;
mod dma2d;
pub mod eth;
pub mod fmc;
pub use fmc::ExternalMemory;
mod mdma;
pub mod rng;
use mimop_stm32_common::ip::{dma::Dma, dmamux::Dmamux};
mod flash;
mod lifecycle;
use crate::flash_interface::Write as FlashWrite;
mod power;
use crate::sleep::PowerState;
mod fdcan;
mod mainline;
pub mod quadspi;
pub use quadspi::QspiWiring;
mod security;
mod signature;
use security::*;
mod rtc;
mod spi_i2c;
mod timers;
use crate::{
    dbgmcu::Dbgmcu,
    exti::Exti,
    flash_interface::FlashInterface,
    gpio::{GpioPort, PortId, reg as gpio_reg},
    memory_map as m,
    pwr::Pwr,
    rcc::Rcc,
    syscfg,
    tim::{self, Tim, TimId},
    usart::{self, Usart, UsartId},
};
use crate::{i2c::I2cId, spi::SpiId};
use decode::FDCAN_RAM;
use mimop::{
    bus::{AccessWidth, BusAccessKind, BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::v7m::bus::PollBus;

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

#[cfg_attr(test, derive(Debug))]
enum Target {
    Adc(crate::adc::Block),
    Memory,
    Eth(u32),
    Usb(usize, u32),
    Dma(usize),
    Mux,
    Bdma,
    Mdma,
    Dma2d,
    Mux2,
    Fmc,
    Rng,
    Opamp,
    Comp,
    Vref,
    Dfsdm,
    Dac,
    Hrtim,
    Rtc,
    Ramecc(usize),
    QuadSpi,
    Security(u32),
    Rcc,
    Pwr,
    Flash,
    Iwdg,
    Lptim(usize),
    Wwdg,
    Dbg,
    Axi(crate::axi::Register),
    Signature(&'static [u8]),
    Syscfg,
    Exti,
    Tim(TimId),
    Gpio(usize),
    Sai(usize),
    Spdif,
    Spi(SpiId),
    I2c(I2cId),
    Usart(UsartId),
    Crc,
    Fdcan(usize),
    FdcanRam,
}
use mimop_stm32_common::bus::Register;
impl Target {
    fn register(&self, address: u32) -> Register {
        use Register::*;
        use Target::*;
        let off = address & 0x3fc;
        match self {
            // RM0433 §§6.8, 14.5–17.6, 20.6, 38–46, 47.9, 48.8, 50.11.8–9.
            Dma(_) | Bdma | Exti => WordOnly,
            Gpio(_) => Register::gpio(address),
            Crc => Register::crc(address),
            Spi(_) if matches!(off, 0x20 | 0x30) => Native,
            Iwdg | Wwdg | Tim(_) => ApbHalf,
            I2c(_) | Usart(_) if matches!(off, 36 | 40) => Native,
            Sai(_) | Spdif | I2c(_) | Usart(_) | Spi(_) | Rtc | Opamp | Comp | Vref | Dfsdm
            | Dac | Hrtim | Syscfg | Lptim(_) | Fdcan(_) | FdcanRam => Apb,
            _ => Native,
        }
    }
}

/// Keeps a table that every fetch and data access reads at a fixed offset within a host cache line.
/// Without it, each peripheral added to the bus moves the table (DESIGN.md §12.1).
#[derive(Clone, Debug)]
#[repr(align(64))]
struct CacheAligned<T>(T);

impl<T> std::ops::Deref for CacheAligned<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::DerefMut for CacheAligned<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Stm32h743Bus {
    adc: Box<adc::Port>,
    qspi: Box<quadspi::Port>,
    can: Box<fdcan::Port>,
    // The Option tag is the part discriminator (H743=0, H753=1).
    security: Option<Box<Security>>,
    package: crate::Package,
    #[serde(with = "memory_state")]
    memory: CacheAligned<[Box<[u8]>; m::WINDOWS.len()]>,
    pub(crate) dma: [Dma; 2],
    dma2d: Option<Box<dma2d::Engine>>,
    pub(crate) mdma: mdma::Mdma,
    pub(crate) bdma: bdma::Bdma,
    pub(crate) mux2: Dmamux<8, 8>,
    #[serde(skip)]
    servicing_bdma: bool,
    #[serde(skip)]
    mux2_inputs: Option<u32>,
    pub(crate) mux: Dmamux<16, 8>,
    sdram: [Option<Vec<u8>>; 2],
    sd: mimop_stm32_common::ip::fmc::Sdram,
    nand: Option<Box<fmc::NandDevice>>,
    external: [Option<ExternalMemory>; 4],
    #[serde(skip)]
    pub(crate) fmc_line_dirty: bool,
    #[serde(skip)]
    pub(crate) precise_memory: bool,
    pub(crate) fmc: fmc::Fmc,
    pub(crate) rng: rng::Rng,
    pub(crate) hrtim: Option<Box<crate::hrtim::Hrtim>>,
    pub(crate) caches: Option<Box<cache::Caches>>,
    pub(crate) ram_checks: std::collections::BTreeMap<u32, u8>,
    ramecc: Box<[ramecc::Ramecc; 3]>,
    pub(crate) ramecc_irq: bool,
    rcc: Rcc,
    #[serde(skip)]
    debug_hold: bool,
    #[serde(skip)]
    pub(crate) last_watchdog_reset: Option<(&'static str, Tick)>,
    #[serde(skip)]
    pub(crate) reload_tick: Option<Tick>,
    crc: mimop_stm32_common::ip::crc::Crc,
    pub(crate) lptim: mimop_stm32_common::ip::lptim::Lptim,
    pub(crate) iwdg: mimop_stm32_common::ip::iwdg::Iwdg,
    pub(crate) wwdg: mimop_stm32_common::ip::wwdg::Wwdg,
    pwr: Pwr,
    rtc: rtc::Domain,
    pub(crate) power: PowerState,
    break_locks: u32,
    lockup_break: bool,
    break_active: bool,
    pvd: mimop_stm32_common::power::VoltageDetector,
    pvd_in_mv: u32,
    cccsr: u32,
    pub(crate) exticr: [u32; 4],
    pub(crate) exti: Exti,
    #[serde(skip)]
    dma_servicing: bool,
    pub(crate) tim: [Tim; 14],
    timer_requests: mimop_stm32_common::ip::tim::TimDmaRequests<14>,
    #[serde(skip)]
    routes: timers::Routes,
    #[serde(skip)]
    dirty_ports: u16,
    #[serde(skip)]
    pub(crate) lines_dirty: bool,
    // Timer-only syncs invalidate lines_dirty even when every serial port is idle.
    #[serde(skip)]
    pub(crate) usart_lines_dirty: u16,
    #[serde(skip)]
    usart_events: mimop_stm32_common::boundary::Deadlines<9>,
    #[serde(skip)]
    timer_events: mimop_stm32_common::boundary::Deadlines<14>,
    #[serde(skip)]
    pub(crate) dma_lines_dirty: u16,
    #[serde(skip)]
    pub(crate) bdma_lines_dirty: bool,
    #[serde(skip)]
    pub(crate) timer_lines_dirty: u32,
    #[serde(skip)]
    pub(crate) exti_lines_dirty: bool,
    #[serde(skip)]
    pub(crate) usb_lines_dirty: bool,
    #[serde(skip)]
    pub(crate) eth_line_dirty: bool,
    #[serde(skip)]
    links_dirty: bool,
    links: spi_i2c::Links,
    pub(crate) flash_if: FlashInterface,
    dbg: Dbgmcu,
    pub(crate) axi: crate::axi::Axi,
    pub(crate) pmcr: u32,
    gpio: [GpioPort; 11],
    usart: [Usart; 9],
    eth: Box<eth::Ethernet>,
    usb: Box<[usb::Port; 2]>,
    pd8_tx: Option<Vec<usart::TxFrame>>,
    now: Tick,
    #[serde(rename = "unsupported")]
    attention: mimop::op_limits::BusAttention,
    #[serde(skip)]
    deadline: std::cell::Cell<Option<Option<Tick>>>,
}

pub struct GpioMut<'a> {
    bus: &'a mut Stm32h743Bus,
    index: usize,
    mux: Option<[u32; 3]>,
}
impl GpioMut<'_> {
    // External levels cannot change the mux. General mutations can create the
    // first timer, NSS or USART route even without devices or an enabled MAC.
    pub fn set_external(&mut self, pin: usize, level: Option<bool>) {
        let changed = pin < 16 && self.bus.gpio[self.index].external_inputs()[pin] != level;
        if changed
            && level.is_some()
            && self.bus.routes.spi_ports & (1 << self.index) != 0
            && self.bus.gpio[self.index].external_inputs()[pin].is_none()
        {
            self.bus.observe_new_spi_input(self.index, pin);
        }
        self.bus.gpio[self.index].set_external(pin, level);
        if changed {
            // Preserve distinct external NSS and clock edges within a CPU tick.
            if self.bus.routes.spi_ports & (1 << self.index) != 0 {
                self.bus.dirty_ports |= 1 << self.index;
                self.bus.sample_ports();
            }
            self.bus.audio_pad(self.index, pin);
            self.bus.slave_input(self.index, pin);
        }
        if changed && let Some(id) = self.bus.routed_rx(PortId::ALL[self.index], pin) {
            // The receiver combines the peer with its own TX on each edge.
            // A release must survive a simultaneous low from this transmitter.
            let mut peer = self.bus.gpio[self.index].clone();
            if self.bus.usart(id).single_wire() {
                peer.set_af_output(pin, None);
            }
            let high = peer.pad_levels() & (1 << pin) != 0;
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
        let port = &mut self.bus.gpio[self.index];
        self.mux.get_or_insert_with(|| gpio_mux(port));
        port
    }
}
impl Drop for GpioMut<'_> {
    fn drop(&mut self) {
        self.bus.route_lptim(self.bus.now);
        self.bus.timer_aux();
        if self.bus.rtc_pins() || self.bus.adc.pads || self.bus.adc.watched != 0 {
            self.bus.sample_ports()
        }
        if let Some(old) = self.mux {
            self.remux(old);
        }
    }
}
impl GpioMut<'_> {
    #[cold]
    fn remux(&mut self, old: [u32; 3]) {
        if old != gpio_mux(self) {
            self.bus.refresh_eth();
            self.bus.reroute_ports();
            self.bus.rebuild_routes();
            self.bus.sample_ports();
        }
    }
}
fn gpio_mux(port: &GpioPort) -> [u32; 3] {
    use crate::gpio::reg::{AFRH, AFRL, MODER};
    [MODER, AFRL, AFRH].map(|reg| port.config(reg))
}

impl Stm32h743Bus {
    pub(crate) fn dfsdm_parallel(&mut self, ch: u8, samples: &[i16]) -> Result<(), &'static str> {
        if ch >= 8 {
            return Err("invalid DFSDM channel");
        }
        if self.rcc.dfsdm_enabled() {
            for &x in samples {
                self.adc.model.dfsdm.parallel(ch as usize, x);
                self.service_dma();
            }
            self.adc_changed();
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
        if self.rcc.dfsdm_enabled() {
            let divider = u64::from(self.rcc.clocks().sys_hz / self.rcc.clocks().cpu_hz.max(1));
            self.adc
                .model
                .dfsdm
                .pins(ch as usize, clock, data, self.now, divider);
            self.service_dma();
            self.adc_changed();
        }
        Ok(())
    }
    pub(crate) fn dfsdm_serial(&mut self, ch: u8, samples: &[bool]) -> Result<(), &'static str> {
        if ch >= 8 {
            return Err("invalid DFSDM channel");
        }
        if self.rcc.dfsdm_enabled() {
            for &x in samples {
                self.adc.model.dfsdm.serial_at(
                    ch as usize,
                    x,
                    self.now,
                    u64::from(self.rcc.clocks().sys_hz / self.rcc.clocks().cpu_hz.max(1)),
                );
                self.service_dma();
            }
            self.adc_changed();
        }
        Ok(())
    }
    /// HSE is a board input. UM2407 ST-LINK MCO uses Some(8_000_000), true.
    pub fn new(hse_hz: Option<u32>, bypass: bool) -> Self {
        Self::with_part(crate::Part::H743, hse_hz, bypass)
    }
    pub fn part(&self) -> crate::Part {
        if self.security.is_some() {
            crate::Part::H753
        } else {
            crate::Part::H743
        }
    }
    pub fn with_part(part: crate::Part, hse_hz: Option<u32>, bypass: bool) -> Self {
        Self::with_config(crate::Config {
            part,
            package: crate::Package::Lqfp144,
            hse_hz,
            hse_bypass: bypass,
            lse_hz: None,
        })
    }
    pub fn package(&self) -> crate::Package {
        self.package
    }
    pub fn with_config(config: crate::Config) -> Self {
        let package = config.package;
        let rcc = Rcc::new(config.hse_hz, config.hse_bypass);
        let eth = Box::new(eth::Ethernet::new(rcc.clocks().cpu_hz.into()));
        let mut bus = Self {
            memory: CacheAligned(m::WINDOWS.map(|(base, n)| {
                vec![if base == m::FLASH_BASE { 255 } else { 0 }; n as usize].into_boxed_slice()
            })),
            dma: Default::default(),
            dma2d: None,
            mdma: Default::default(),
            bdma: Default::default(),
            mux2: Default::default(),
            servicing_bdma: false,
            mux2_inputs: None,
            mux: Default::default(),
            sd: Default::default(),
            sdram: Default::default(),
            nand: None,
            external: Default::default(),
            fmc_line_dirty: true,
            precise_memory: false,
            fmc: Default::default(),
            package,
            adc: Box::default(),
            qspi: Box::default(),
            can: Box::default(),
            security: (config.part == crate::Part::H753).then(Box::default),
            rng: Default::default(),
            hrtim: None,
            caches: None,
            ram_checks: Default::default(),
            ramecc: Default::default(),
            ramecc_irq: false,
            debug_hold: false,
            last_watchdog_reset: None,
            reload_tick: None,
            crc: Default::default(),
            lptim: Default::default(),
            iwdg: mimop_stm32_common::ip::iwdg::Iwdg::new(mimop_stm32_common::ip::iwdg::H7),
            wwdg: mimop_stm32_common::ip::wwdg::Wwdg::new(mimop_stm32_common::ip::wwdg::H7),
            rcc,
            pwr: Pwr::default(),
            rtc: Default::default(),
            power: PowerState::Run,
            break_locks: 0,
            lockup_break: false,
            break_active: false,
            pvd: Default::default(),
            pvd_in_mv: 0,
            cccsr: 0,
            exticr: [0; 4],
            exti: Exti::default(),
            timer_requests: Default::default(),
            dma_servicing: false,
            tim: TimId::ALL.map(Tim::new),
            routes: Default::default(),
            dirty_ports: 0x7ff,
            lines_dirty: true,
            usart_lines_dirty: 0x1ff,
            timer_events: Default::default(),
            usart_events: Default::default(),
            dma_lines_dirty: u16::MAX,
            bdma_lines_dirty: true,
            timer_lines_dirty: (1 << tim::IRQS.len()) - 1,
            exti_lines_dirty: true,
            usb_lines_dirty: true,
            eth_line_dirty: false,
            links_dirty: true,
            links: spi_i2c::Links::new(),
            flash_if: FlashInterface::default(),
            dbg: Dbgmcu::default(),
            axi: Default::default(),
            pmcr: syscfg::pmcr_reset(package),
            gpio: PortId::ALL.map(|port| GpioPort::new(package.bond(port))),
            usart: UsartId::ALL.map(|id| {
                let mut u = Usart::new(id.instance());
                u.set_clock_enabled(false, Tick(0));
                u
            }),
            eth,
            usb: usb::ports(),
            pd8_tx: None,
            now: Tick(0),
            attention: Default::default(),
            deadline: Default::default(),
        };
        if let Some(hz) = config.lse_hz {
            bus = bus.with_lse(hz);
        }
        bus.refresh_adc();
        bus.bind_links();
        bus
    }

    pub fn with_lse(mut self, hz: u32) -> Self {
        assert!(hz > 0);
        self.rcc.lse_hz = Some(hz);
        self
    }

    /// Side-effect-free bulk access for host memory scans.
    pub fn memory_slice(&self, addr: u32, len: usize) -> Option<&[u8]> {
        let (i, offset) = m::window(addr, u32::try_from(len).ok()?)?;
        Some(&self.memory[i][offset..offset + len])
    }

    pub(crate) fn flash_word(&self, address: u32) -> Option<u32> {
        let offset = address.wrapping_sub(m::FLASH_BASE) as usize;
        let bytes = self.memory[0].get(offset..)?.first_chunk::<4>()?;
        Some(u32::from_le_bytes(*bytes))
    }

    pub fn rcc(&self) -> &Rcc {
        &self.rcc
    }

    pub fn pwr(&self) -> &Pwr {
        &self.pwr
    }

    pub fn flash_interface(&self) -> &FlashInterface {
        &self.flash_if
    }

    pub fn gpio(&self, id: PortId) -> &GpioPort {
        &self.gpio[id as usize]
    }

    pub fn gpio_mut(&mut self, id: PortId) -> GpioMut<'_> {
        self.dirty_ports |= 1 << (id as usize);
        GpioMut {
            mux: None,
            bus: self,
            index: id as usize,
        }
    }

    pub fn usart(&self, id: UsartId) -> &Usart {
        &self.usart[id as usize]
    }

    pub fn usart_mut(&mut self, id: UsartId) -> &mut Usart {
        self.deadline.set(None);
        self.usart_lines_dirty |= 1 << id as usize;
        self.usart_events.invalidate(1 << id as usize);
        &mut self.usart[id as usize]
    }

    // Draining completed output cannot affect the shift register or IRQ level.
    pub(crate) fn take_tx(&mut self, id: UsartId) -> Vec<usart::TxFrame> {
        self.usart[id as usize].take_tx()
    }

    pub fn now(&self) -> Tick {
        self.now
    }

    /// DS12110 AF7 on PD8/PD9. The board opts into pad output instead of raw USART3 output.
    pub fn observe_pd8(&mut self) {
        self.pd8_tx.get_or_insert_with(Vec::new);
    }
    pub fn take_pd8_tx(&mut self) -> Vec<usart::TxFrame> {
        self.pd8_tx.as_mut().map(std::mem::take).unwrap_or_default()
    }
    pub fn usart3_routed(&self, pin: usize) -> bool {
        let u = self.usart(UsartId::Usart3);
        matches!(pin, 8 | 9)
            && !u.swapped()
            && (pin == 8 || !u.single_wire())
            && self.alternate(PortId::D, pin, 7)
    }

    /// DS12110 alternate functions, GPIO-STM32H747_gpio_v1_0_Modes.xml.
    pub fn lpuart1_routed(&self, port: PortId, pin: usize) -> bool {
        match (port, pin) {
            (PortId::A, 9 | 10) => self.alternate(port, pin, 3),
            (PortId::B, 6 | 7) => self.alternate(port, pin, 8),
            _ => false,
        }
    }
    fn alternate(&self, port: PortId, pin: usize, af: u32) -> bool {
        Self::pad_alternate(self.gpio(port), pin, af)
    }

    fn pad_alternate(gpio: &GpioPort, pin: usize, af: u32) -> bool {
        let afr = if pin < 8 {
            gpio_reg::AFRL
        } else {
            gpio_reg::AFRH
        };
        gpio.config(gpio_reg::MODER) >> (2 * pin) & 3 == 2
            && gpio.config(afr) >> (4 * (pin % 8)) & 15 == af
    }

    pub fn sync(&mut self, now: Tick) {
        self.sync_inner(now, true);
    }

    // Saving must not acknowledge a GPIO or EGR pulse ahead of its deadline.
    pub(crate) fn canonicalize_state(&mut self, now: Tick) {
        self.sync_inner(now, false);

        self.sync_rtc(now);
    }

    fn sync_inner(&mut self, now: Tick, service: bool) {
        assert!(now >= self.now);
        if self.nand.is_some() {
            self.complete_nand(now);
        }
        if self.power.deep() {
            self.advance_stop(now);
            return;
        }
        self.deadline.set(None);
        if self.rcc.fmc_enabled() && self.sd.deadline(&self.fmc).is_some_and(|t| t <= now.0) {
            self.sd.advance(&mut self.fmc, now.0);
            self.fmc_line_dirty = true;
            self.lines_dirty = true;
        }
        // Bulk advances must retain intermediate PWM edges and drain RXNE/TXE
        // before the following frame. Without DMA the USART can batch its frames.
        let dma = self.rcc.dma_clocks() != 0 || self.rcc.bdma_enabled() || self.audio_observed();
        loop {
            let mut due = self.output_due().unwrap_or(now).min(now);
            if let Some(t) = self.adc_deadline() {
                due = due.min(t)
            }
            if let Some(t) = self.dma2d_due() {
                due = due.min(t);
            }
            if self.adc.lp_mask != 0
                && let Some(t) = self.lptim.deadline()
            {
                due = due.min(t);
            }
            if let Some(t) = self.hrtim.as_ref().and_then(|h| h.deadline()) {
                due = due.min(t);
            }
            let flash_due = self.flash_if.next();
            if let Some(t) = flash_due {
                due = due.min(t);
            }
            if let Some(t) = self.usb[1].due {
                due = due.min(t);
            }
            let eth_due = self.eth.deadline();
            if let Some(t) = eth_due {
                due = due.min(t);
            }
            if dma && let Some(t) = self.usart.iter().filter_map(Usart::next_event).min() {
                due = due.min(t);
            }
            if dma && let Some(t) = self.links.deadline() {
                due = due.min(t);
            }
            if let Some(t) = self.can.due() {
                due = due.min(t);
            }
            if let Some(t) = self.timer_requests.deadline(self.now) {
                due = due.min(t);
            }
            if let Some(t) = self.timer_requests.clock_deadline() {
                due = due.min(t);
            }
            if due > self.now {
                for t in &self.tim {
                    let mask = t.dma_events();
                    if mask != 0
                        && let Some(next) = t.event_deadline(mask)
                    {
                        due = due.min(next);
                    }
                }
            }
            if let Some(t) = self.rtc.next
                && t <= due
            {
                due = t;
                self.sync_rtc(due);
            }
            if let Some(h) = self.hrtim.as_mut() {
                self.lines_dirty |= h.deadline().is_some_and(|t| t <= due);
                h.sync(due);
                let pulses = std::mem::take(&mut h.pulses);
                let dac = std::mem::take(&mut h.dac);
                if dac != 0 {
                    self.hrtim_dac(dac, due);
                }
                if pulses != 0 {
                    self.adc.model.hrtim_edges(pulses, due);
                    self.update_adc_deadlines(due);
                }
            }
            self.sync_watchdogs(due);
            self.advance_adc(due);
            if flash_due == Some(due) {
                self.flash_if.advance(due);
                self.lines_dirty = true;
            }
            self.sync_run_step(
                due,
                eth_due == Some(due),
                service,
                dma || due == now || self.timer_requests.pending(),
            );
            if due == now {
                break;
            }
        }
        // Routing at frame completion makes the transcript independent of host drain cadence.
        if self.pd8_tx.is_some() {
            let frames = self.take_tx(UsartId::Usart3);
            if self.usart3_routed(8)
                && let Some(tx) = &mut self.pd8_tx
            {
                tx.extend(frames);
            }
        }
    }

    fn sync_run_step(&mut self, at: Tick, eth_due: bool, service: bool, serial: bool) {
        self.now = at;
        if self.dma2d_due() == Some(at) {
            self.step_dma2d();
        }
        if self.usb[1].due == Some(at) {
            if self.usb[1].step_with_sof() && self.timer_requests.usb_sof(&mut self.tim, at) {
                self.invalidate_linked_timers();
            }
            self.schedule_usb();
        }
        if eth_due {
            self.sync_eth();
        }
        self.sync_due_links();
        self.sync_timers(at);
        self.sync_signals();
        if self.can.due().is_some_and(|due| due <= at) {
            self.sync_fdcan();
        }
        if serial {
            for (i, u) in self.usart.iter_mut().enumerate() {
                if u.sync_with_events(at) || self.usart_events.at(i).is_some_and(|due| due <= at) {
                    self.usart_lines_dirty |= 1 << i;
                    self.usart_events.invalidate(1 << i);
                }
            }
            self.drive_rts();
            if service {
                self.service_dma();
            }
        }
    }

    pub(super) fn sync_d3_step(&mut self, at: Tick, service: bool) {
        self.now = at;
        self.advance_adc(at);
        if self.links.spi[SpiId::Spi6 as usize]
            .next_event()
            .is_some_and(|due| due <= at)
        {
            self.sync_spi(SpiId::Spi6 as usize);
            if self.drive_nss(SpiId::Spi6 as usize) {
                self.sample_ports();
            }
        }
        if self.links.i2c[I2cId::I2c4 as usize]
            .next_event()
            .is_some_and(|due| due <= at)
        {
            self.sync_i2c(I2cId::I2c4 as usize);
        }
        self.links_dirty = true;
        self.lines_dirty = true;
        let i = UsartId::Lpuart1 as usize;
        if self.usart[i].sync_with_events(at) {
            self.usart_lines_dirty |= 1 << i;
            self.usart_events.invalidate(1 << i);
        }
        if service {
            self.service_bdma();
        }
        self.refresh_link_deadline();
        self.deadline.set(None);
    }

    fn check_dac_clock(&self) -> Result<(), &'static str> {
        self.adc
            .model
            .dac()
            .check_hold_clock(self.rcc.read(crate::rcc::registers::CSR).unwrap_or(0) & 2 != 0)
    }
    fn hrtim_dac(&mut self, mask: u8, at: Tick) {
        if mask & 1 != 0 {
            self.fdcan_hrtim();
        }
        if self.rcc.link_enabled(crate::dac::GATE) {
            for line in 0..2 {
                if mask & (1 << line) != 0 {
                    self.dac_edge(crate::dac::Trigger::Hrtim(line), at);
                }
            }
            self.update_adc_deadlines(at);
        }
    }
    fn hrtim_clock(&self) -> u64 {
        if !self.rcc.link_enabled(crate::hrtim::GATE) {
            0
        } else if self.rcc.read(crate::rcc::registers::CFGR).unwrap() & (1 << 14) != 0 {
            1
        } else {
            self.rcc.timer_divider(true)
        }
    }
    // Rebuild the dispatch hint on restore and changes to memory configuration.
    fn refresh_memory_mode(&mut self) {
        self.precise_memory = self.caches.is_some()
            || !self.ram_checks.is_empty()
            || self.fmc.read(0).unwrap() >> 31 != 0;
    }
    pub(crate) fn fmc_irq(&self) -> bool {
        if !self.rcc.fmc_enabled() {
            return false;
        }
        let sr = self.fmc.read(0x84).unwrap();
        sr & (sr >> 3) & 7 != 0 || self.sd.irq(&self.fmc)
    }

    pub fn irq_line(&self, irq: usize) -> bool {
        self.sai_irq(irq)
            || (irq == 97 && self.spdif_irq())
            || self.adc_irq(irq)
            || ((103..=109).contains(&irq) && self.hrtim.as_ref().is_some_and(|h| h.irq(irq - 103)))
            || (irq == 48 && self.fmc_irq())
            || (irq == 145 && self.ramecc_irq)
            || (irq == 4 && self.flash_if.irq())
            || self.exti.irq(irq)
            || self.tim_irq(irq)
            || [93, 138, 139, 140, 141]
                .into_iter()
                .position(|n| n == irq)
                .is_some_and(|i| self.lptim.irq(i))
            || (matches!(irq, 79 | 80) && self.security_line(irq))
            || (irq == 90 && self.dma2d_irq())
            || (irq == 92 && self.qspi.line())
            || self.can.line(irq)
            || (irq == 61 && self.eth_line())
            || (irq == 77 && self.usb_irq(0))
            || (irq == 101 && self.usb_irq(1))
            || (irq == 102 && self.rcc.dma_clocks() != 0 && self.mux.irq())
            || (irq == 128 && self.rcc.bdma_enabled() && self.mux2.irq())
            || (irq == 122 && self.mdma_line())
            || ((129..=136).contains(&irq) && self.bdma_line(irq - 129))
            || dma::IRQS
                .iter()
                .position(|&i| i == irq)
                .is_some_and(|i| self.dma_line(i))
            || SpiId::ALL.into_iter().any(|id| {
                id.irq() == irq
                    && self.rcc.link_enabled(id.gate())
                    && self.links.spi[id.index()].irq_line()
            })
            || I2cId::ALL.into_iter().any(|id| {
                let i = &self.links.i2c[id.index()];
                self.rcc.link_enabled(id.gate())
                    && ((id.ev_irq() == irq && i.ev_irq_line())
                        || (id.er_irq() == irq && i.er_irq_line()))
            })
            || UsartId::ALL
                .into_iter()
                .any(|id| id.irq() == irq && self.usart_irq(id))
    }

    #[cfg(test)]
    fn take_usart_line_change(&mut self) -> bool {
        std::mem::take(&mut self.usart_lines_dirty) != 0
    }

    pub(crate) fn usart_irq(&self, id: UsartId) -> bool {
        self.rcc.usart_enabled(id)
            && if self.power == PowerState::Stop
                || (self.power == PowerState::StopRunD3 && self.usart(id).stop_mode())
            {
                self.usart(id).wake_irq()
            } else {
                self.usart(id).irq_line()
            }
    }

    pub fn take_unsupported(&mut self) -> Option<String> {
        self.attention.take_unsupported()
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
        const WWDGEN: u32 = 1 << 6;
        self.rcc.read(crate::rcc::registers::APB3ENR).unwrap() & WWDGEN != 0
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
        if off == mimop_stm32_common::ip::wwdg::CR
            && v & lanes & mimop_stm32_common::ip::wwdg::WDGA != 0
            && self.rcc.read(crate::rcc::registers::GCR).unwrap() & crate::rcc::registers::WW1RSC
                == 0
        {
            // RM0433 §8.7.37 does not guarantee the behaviour. Zephyr leaves the
            // bit clear, so the permissive policy keeps the system reset scope.
            self.attention.push_op_limit((
                "WWDG1 enabled without RCC_GCR.WW1RSC".into(),
                "reset scope not guaranteed".into(),
            ));
        }
        self.sync_watchdogs(self.now);
        self.wwdg.write(off, v, lanes);
    }
    pub(crate) fn debug_watchdogs(&mut self, at: Tick, hold: bool) {
        self.debug_hold = hold;
        self.sync_watchdogs(at);
    }
    fn route_lptim(&mut self, at: Tick) {
        if !self.lptim.configured() {
            return;
        }
        let mut levels = [[false; 3]; 5];
        let mut outputs = [false; 5];
        for (port, pin, af, i, signal) in [
            (PortId::D, 12, 1, 0, 0),
            (PortId::D, 13, 1, 0, 3),
            (PortId::E, 0, 1, 0, 2),
            (PortId::E, 1, 1, 0, 1),
            (PortId::G, 11, 1, 0, 1),
            (PortId::G, 12, 1, 0, 0),
            (PortId::G, 13, 1, 0, 3),
            (PortId::G, 14, 1, 0, 2),
            (PortId::B, 10, 3, 1, 0),
            (PortId::B, 11, 3, 1, 2),
            (PortId::B, 13, 3, 1, 3),
            (PortId::D, 11, 3, 1, 1),
            (PortId::D, 12, 3, 1, 0),
            (PortId::E, 0, 4, 1, 2),
            (PortId::A, 1, 3, 2, 3),
            (PortId::A, 2, 3, 3, 3),
            (PortId::A, 3, 3, 4, 3),
        ] {
            let index = port as usize;
            if self.alternate(port, pin, af) {
                if signal == 3 {
                    outputs[i] = true;
                    self.gpio[index].set_af_output(pin, self.lptim.output(i));
                } else {
                    levels[i][signal] |= self.gpio[index].pad_levels() & (1 << pin) != 0;
                }
            }
        }
        self.lptim.comparators(self.read_comp(0) & 3, at);
        for (i, pins) in levels.into_iter().enumerate().take(5) {
            self.lptim.route(
                i,
                outputs[i]
                    || (i < 3 && self.mux.listens(Some(i as u8 + 3), Some(i as u8 + 3)))
                    || ((1..=2).contains(&i)
                        && self.mux2.listens(Some(7 + i as u8), Some(8 + 2 * i as u8)))
                    || self.adc.lp_mask & (1 << i) != 0,
            );
            for (pin, high) in pins.into_iter().enumerate() {
                self.lptim.input(i, pin, high, at);
            }
        }
        self.lptim.cascade(at);
        self.deadline.set(None);
    }
    fn sync_lptim(&mut self, at: Tick) {
        let before: [bool; 3] = std::array::from_fn(|i| self.lptim.output(i) == Some(true));
        for (i, (en, rst, bit, mux, shift)) in [
            (0xe8, 0x90, 9, 0x54, 28),
            (0xf4, 0x9c, 9, 0x58, 10),
            (0xf4, 0x9c, 10, 0x58, 13),
            (0xf4, 0x9c, 11, 0x58, 13),
            (0xf4, 0x9c, 12, 0x58, 13),
        ]
        .into_iter()
        .enumerate()
        {
            let read = |r| self.rcc.read(r).unwrap_or(0);
            let gate = read(en) & (1 << bit) != 0;
            let reset = read(rst) & (1 << bit) != 0;
            let ratio = if gate {
                self.rcc
                    .lptim_ratio(en, read(mux) >> shift & 7, self.power.deep())
                    .unwrap_or_else(|reason| {
                        self.attention.set_unsupported_if_absent(|| reason.into());
                        None
                    })
            } else {
                None
            };
            self.lptim
                .clock_ratio(i, at, ratio.unwrap_or((1, 0)), gate, reset);
        }
        self.deadline.set(None);
        self.route_lptim(at);
        for (i, old) in before.into_iter().enumerate() {
            let high = self.lptim.output(i) == Some(true);
            if old != high {
                if self.rcc.dma_clocks() != 0 {
                    self.mux.edge(Some(i as u8 + 3), Some(i as u8 + 3), high);
                }
                if i != 0 && self.rcc.bdma_enabled() {
                    self.mux2
                        .edge(Some(i as u8 + 7), Some(8 + 2 * i as u8), high);
                }
                self.lines_dirty = true;
            }
            if old != high && self.adc.lp_mask & (1 << i) != 0 {
                self.adc.model.lptim_edge(i, if high { 1 } else { 2 }, at);
                if high
                    && self.adc.model.dac().low_power_mask() & (1 << i) != 0
                    && self.rcc.link_enabled(crate::dac::GATE)
                {
                    self.dac_edge(crate::dac::Trigger::Lptim(i), at);
                }
                self.update_adc_deadlines(at);
            }
        }
    }
    fn write_lptim(&mut self, i: usize, off: u32, v: u32, lanes: u32) {
        self.sync_lptim(self.now);
        let lanes = if i < 2 {
            lanes
        } else {
            lanes & mimop_stm32_common::ip::lptim::without_encoder(off)
        };
        if let Err(reason) = self.lptim.write(i, off, v, lanes, self.now) {
            self.attention.set_unsupported_if_absent(|| reason.into());
        }
        self.route_lptim(self.now);
        self.route_signals();
    }
    fn sync_watchdogs(&mut self, at: Tick) {
        if self.lptim.configured() {
            self.sync_lptim(at);
        }
        const DBG_IWDG_STOP: u32 = 1 << 18;
        const DBG_WWDG_STOP: u32 = 1 << 6;
        let mut freeze_i = self.debug_hold && self.dbg.read(0x54).unwrap() & DBG_IWDG_STOP != 0;
        let freeze_w = self.debug_hold && self.dbg.read(0x34).unwrap() & DBG_WWDG_STOP != 0
            || self.power.deep();
        if self.power.deep() {
            const IWDG_STOP: u32 = 1 << 17;
            const IWDG_STDBY: u32 = 1 << 18;
            let bit = if self.power == PowerState::Standby {
                IWDG_STDBY
            } else {
                IWDG_STOP
            };
            freeze_i |= self.flash_if.watchdog_options() & bit == 0;
        }

        let pclk = if !freeze_w && self.wwdg_enabled() {
            self.rcc.clocks().pclk3_hz
        } else {
            0
        };
        self.wwdg.clock(at.0, self.rcc.clocks().cpu_hz, pclk);

        if self.iwdg.running || self.iwdg.read(mimop_stm32_common::ip::iwdg::SR) != 0 {
            self.iwdg.clock(
                at.0,
                if freeze_i {
                    0
                } else {
                    self.rcc.clocks().cpu_hz
                },
            );
        }
        if self.iwdg.running {
            self.rcc.force_lsi();
        }
        self.deadline.set(None);
    }
    // RM0433 IWDG_KR, IWDG_WINR. After a real reload, another cannot
    // cause early expiry when both counts fit the window and updates have settled.
    pub(crate) fn repeatable_reload(&self, v: u32) -> bool {
        use mimop_stm32_common::ip::iwdg::{RLR, SR, WINR};
        let mut first = self.iwdg;
        first.write(0, v, !0);
        self.iwdg.inactive_reload(v)
            || self.iwdg.running
                && !first.expired
                && v & 0xffff == 0xaaaa
                && self.iwdg.read(SR) == 0
                && self.iwdg.read(RLR) <= self.iwdg.read(WINR)
    }
    pub(crate) fn repeat_reload_at(&mut self, tick: u64) {
        self.iwdg.sync(tick);
        self.iwdg.write(0, 0xaaaa, !0);
        self.deadline.set(None);
    }
    fn write_iwdg(&mut self, off: u32, v: u32, lanes: u32) {
        self.iwdg.sync(self.now.0);
        if off == 0 && v & lanes & 0xffff == 0xaaaa {
            self.reload_tick = Some(self.now);
        }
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

    #[inline(never)]
    fn crc_access(&mut self, address: u32, write: Option<(u32, u32)>) -> u32 {
        use mimop_stm32_common::ip::crc::Version::G0H7;
        if !self.rcc.link_enabled((crate::rcc::registers::AHB4ENR, 19)) {
            return 0;
        }
        let offset = address & 0x3fc;
        match write {
            Some((value, lanes)) => self.crc.write(G0H7, offset, value, lanes).map(|_| 0),
            None => self.crc.read(G0H7, offset),
        }
        .unwrap_or_else(|reason| {
            self.lines_dirty = true;
            self.attention.set_unsupported_if_absent(|| {
                format!("unsupported STM32H7 {reason} at {address:#x}")
            });
            0
        })
    }

    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let stall = self.flash_if.replace_stall(0);
        let result = self.read_impl::<true>(address, width);
        self.flash_if.replace_stall(stall);
        result
    }
    fn read_impl<const CHECK: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        let Some((i, index)) = self.check_memory(address, width)? else {
            return self.read_peripheral(address, width);
        };
        if CHECK && i == 0 && !self.flash_if.access(index) {
            self.update_breaks();
            self.lines_dirty = true;
            return Err(BusError::Unmapped { address });
        }
        let n = access_lanes(address, width).0;
        if i != 0 && !self.ram_checks.is_empty() {
            return Ok(self.ecc_access(i, index, n, false) as u32);
        }
        Ok(read_bytes(&self.memory[i], index, n))
    }
    /// Out of line with [`Self::write_peripheral`]: loads and stores to memory
    /// dominate, and the list of peripherals must not shape their code.
    #[inline(never)]
    fn read_peripheral(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        if address >> 28 == 9 {
            return self
                .mapped_qspi(address, access_lanes(address, width).0)
                .map(|v| v as u32)
                .ok_or(BusError::Unmapped { address });
        }
        if address >= 0x6000_0000 && m::fmc_external(address).is_some() {
            let value = self.external_access(address, width, None)?;
            self.wait_fmc(address, mimop::bus::width_bytes(width), false);
            return Ok(value);
        }
        match width {
            AccessWidth::Word => self.read_register::<true>(address, width),
            _ => self.read_register::<false>(address, width),
        }
    }
    #[inline(always)]
    fn read_register<const WORD: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        let (n, mask) = if WORD {
            (4, u32::MAX)
        } else {
            access_lanes(address, width)
        };
        let offset = address & 0x3fc;
        let target = self.check_peripheral(address, n as u32)?;
        let Some(lanes) = Register::lanes(address, mask, &mut self.attention, || {
            target.register(address)
        }) else {
            return Ok(0);
        };
        let word = match target {
            Target::Signature(bytes) => return Ok(read_bytes(bytes, 0, n)),
            Target::Exti => {
                self.sample_ports();
                self.exti.read(offset).unwrap()
            }
            Target::Tim(id) if self.rcc.timer_gate(id).0 => {
                let (v, changed) = self.tim[id as usize].read_with_change(offset, self.now);
                if changed {
                    self.timer_events.invalidate(1 << id as usize);
                    self.timer_lines_dirty |= id.irq_mask();
                    self.deadline.set(None);
                    self.lines_dirty = true;
                }
                v
            }
            Target::Dma(i) if self.rcc.dma_clocks() & (1 << i) != 0 => self.dma[i].read(offset),
            Target::Dma2d if self.rcc.link_enabled(dma2d::GATE) => {
                if address & 0xc00 != 0 {
                    self.lines_dirty = true;
                }
                self.dma2d
                    .as_mut()
                    .map_or(0, |d| d.access(address & 0xffc, None, self.now))
            }
            Target::Mdma if self.rcc.mdma_enabled() => self.mdma.read(address & 0xffc),
            Target::Bdma if self.rcc.bdma_enabled() => self.bdma.read(offset),
            Target::Mux2 if self.rcc.bdma_enabled() => self.mux2.read(offset),
            Target::Mux if self.rcc.mux_enabled(offset) => self.mux.read(offset),
            Target::QuadSpi if self.rcc.link_enabled(quadspi::GATE) => {
                self.access_qspi(offset, n, lanes, None)
            }
            Target::Fdcan(i) if self.rcc.link_enabled(fdcan::GATE) => {
                self.access_fdcan(i, offset, None)
            }
            Target::FdcanRam if self.rcc.link_enabled(fdcan::GATE) => {
                self.access_fdcan_ram(address - FDCAN_RAM, None)
            }
            Target::Fmc if self.rcc.fmc_enabled() => self.fmc.read(offset).unwrap(),
            Target::Security(bit) if self.security_div(bit) != 0 => self.read_security(bit, offset),
            Target::Opamp if self.rcc.opamp_enabled() => self
                .adc
                .model
                .read_opamp((offset / 16) as usize, offset & 12),
            Target::Dfsdm if self.rcc.dfsdm_enabled() => {
                let v = self.adc.model.dfsdm.read(offset);
                self.adc_changed();
                v
            }
            Target::Comp if self.rcc.comp_enabled() => self.read_comp(offset),
            Target::Vref if self.rcc.vref_enabled() => self.adc.model.read_vref(offset, self.now),
            Target::Dac if self.rcc.link_enabled(crate::dac::GATE) => {
                self.adc.model.dac().read(offset).unwrap_or_else(|reason| {
                    self.attention.set_unsupported_if_absent(|| {
                        format!("unsupported: {reason} at {address:#010x}")
                    });
                    0
                })
            }
            Target::Ramecc(i) => self.ramecc[i].read(offset),
            Target::Hrtim if self.rcc.link_enabled(crate::hrtim::GATE) => {
                let h = self.hrtim.get_or_insert_with(Default::default);
                h.sync(self.now);
                h.read(offset)
            }
            Target::Rng if self.rcc.rng_enabled() => self.rng.read(offset),
            Target::Rtc if self.rtc_apb() => self.read_rtc(offset),
            Target::Rcc => self.rcc.read(offset).unwrap(),
            Target::Pwr => {
                if offset == 0x24 {
                    self.sample_ports();
                }
                self.read_power(offset).unwrap()
            }
            Target::Adc(b) => self.read_adc(b, address),
            Target::Flash => {
                if matches!(offset & 255, 0x50..=0x5c) {
                    self.attention
                        .set_unsupported_if_absent(|| "unsupported: FLASH CRC register".into());
                }
                self.flash_if.read(offset).unwrap()
            }
            Target::Usb(i, a) => self.usb_access(i, a, lanes, None),
            Target::Eth(off) if self.eth.enabled() => self.read_eth(off, lanes),
            Target::Axi(r) => self.axi.read(r),
            Target::Crc => self.crc_access(address, None),
            Target::Lptim(i) => {
                if !self.lptim.configured() {
                    self.sync_lptim(self.now);
                }
                if offset == 28 {
                    self.deadline.set(None);
                }
                self.lptim.read_apb(i, offset, self.now)
            }
            Target::Iwdg => self.iwdg.read(offset),
            Target::Wwdg => self.read_wwdg(offset),
            Target::Dbg => self.dbg.read(offset).unwrap(),
            Target::Syscfg if self.rcc.syscfg_enabled() && offset == 0x18 => self.break_locks,
            Target::Syscfg if self.rcc.syscfg_enabled() => syscfg::read(
                offset,
                &self.exticr,
                &self.pwr,
                self.cccsr,
                self.pmcr,
                self.rcc.csi_ready(),
                self.package,
            )
            .unwrap(),
            Target::Gpio(i) if self.rcc.gpio_enabled(i) => self.gpio[i].read_lanes(offset, lanes),
            Target::Sai(i) => self.access_sai(i, offset, lanes, None),
            Target::Spdif => self.access_spdif(offset, lanes, None),
            Target::Spi(id) if self.rcc.link_enabled(id.gate()) => {
                self.access_spi(id, offset, lanes, None)
            }
            Target::I2c(id) if self.rcc.link_enabled(id.gate()) => {
                self.access_i2c(id, offset, lanes, None)
            }
            Target::Usart(id) if self.rcc.usart_enabled(id) => {
                let now = self.now;
                let word = self.usart_mut(id).read(offset, now);
                if offset == usart::reg::RDR {
                    self.drive_rts();
                }
                word
            }
            _ => 0,
        };
        Ok(if WORD {
            word
        } else {
            (word & mask) >> ((address & 3) * 8)
        })
    }

    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        let stall = self.flash_if.replace_stall(0);
        let result = self.write_impl::<false>(address, width, value);
        self.flash_if.replace_stall(stall);
        result
    }
    fn write_impl<const CPU: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), BusError> {
        let Some((i, index)) = self.check_memory(address, width)? else {
            return self.write_peripheral::<CPU>(address, width, value);
        };
        let n = access_lanes(address, width).0;
        if matches!(i, 0 | 6) {
            if i == 0 {
                return self.flash_write::<CPU>(
                    address,
                    FlashWrite::Memory(index, &value.to_le_bytes()[..n]),
                );
            }
            if self.rtc.sram_locked {
                self.rtc.sram_locked = value != 0 || n != 4;
                return Ok(());
            }
        }
        if !self.ram_checks.is_empty() {
            return self.store_checked_ram(i, index, n, value);
        }
        self.memory[i][index..index + n].copy_from_slice(&value.to_le_bytes()[..n]);
        Ok(())
    }
    #[cold]
    fn store_checked_ram(
        &mut self,
        i: usize,
        index: usize,
        n: usize,
        value: u32,
    ) -> Result<(), BusError> {
        self.ecc_access(i, index, n, true);
        self.memory[i][index..index + n].copy_from_slice(&value.to_le_bytes()[..n]);
        Ok(())
    }
    #[inline(never)]
    fn write_peripheral<const CPU: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), BusError> {
        if address >= 0x6000_0000 && m::fmc_external(address).is_some() {
            self.external_access(address, width, Some(value))?;
            if CPU {
                self.wait_fmc(address, mimop::bus::width_bytes(width), true);
            }
            return Ok(());
        }
        match width {
            AccessWidth::Word => self.write_register::<CPU, true>(address, width, value),
            _ => self.write_register::<CPU, false>(address, width, value),
        }
    }
    #[inline(always)]
    fn write_register<const CPU: bool, const WORD: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), BusError> {
        let (n, lanes) = if WORD {
            (4, u32::MAX)
        } else {
            access_lanes(address, width)
        };
        let offset = address & 0x3fc;
        let target = self.check_peripheral(address, n as u32)?;
        let Some((shifted, lanes)) =
            Register::write(address, value, lanes, &mut self.attention, || {
                target.register(address)
            })
        else {
            return Ok(());
        };
        let result = match target {
            Target::Sai(i) => {
                self.access_sai(i, offset, lanes, Some(shifted));
                self.service_dma();
                Ok(())
            }
            Target::Spdif => {
                self.access_spdif(offset, lanes, Some(shifted));
                self.service_dma();
                Ok(())
            }
            Target::Spi(id) if self.rcc.link_enabled(id.gate()) => {
                self.access_spi(id, offset, lanes, Some(shifted));
                if offset != crate::spi::reg::TXDR {
                    self.service_dma();
                }
                Ok(())
            }
            Target::I2c(id) if self.rcc.link_enabled(id.gate()) => {
                self.access_i2c(id, offset, lanes, Some(shifted));
                if offset != crate::i2c::reg::TXDR {
                    self.service_dma();
                }
                Ok(())
            }
            Target::Signature(_) => return Err(BusError::Unmapped { address }),
            Target::Exti => {
                self.sample_ports();
                self.exti.write(offset, shifted, lanes);
                self.exti_lines_dirty = true;
                self.lines_dirty = true;
                Ok(())
            }
            Target::Tim(id) if self.rcc.timer_gate(id).0 => {
                self.write_timer(id, offset, shifted, lanes)
            }
            Target::Dma(i) if self.rcc.dma_clocks() & (1 << i) != 0 => {
                self.write_dma(i, offset, shifted, lanes);
                Ok(())
            }
            Target::Dma2d if self.rcc.link_enabled(dma2d::GATE) => {
                self.dma2d.get_or_insert_with(Default::default).access(
                    address & 0xffc,
                    Some((shifted, lanes)),
                    self.now,
                );
                self.lines_dirty = true;
                self.deadline.set(None);
                Ok(())
            }
            Target::Mdma if self.rcc.mdma_enabled() => {
                self.write_mdma(address & 0xffc, shifted, lanes);
                Ok(())
            }
            Target::Bdma if self.rcc.bdma_enabled() => self.write_bdma(offset, shifted, lanes),
            Target::Mux2 if self.rcc.bdma_enabled() => self.write_mux2(offset, shifted, lanes),
            Target::Mux if self.rcc.mux_enabled(offset) => {
                // RM0433 Rev 9 §§17.6.1, 17.6.7 pp.708–712. DMAMUX1 has narrower IDs.
                let mask = match offset {
                    0..=0x3c => !(0x18 << 24 | 0x80),
                    0x100..=0x11c => !0x18,
                    _ => u32::MAX,
                };
                if let Some(msg) = self.mux.write(offset, shifted & mask, lanes) {
                    Err(msg)
                } else {
                    self.mux_changed((offset / 4) as usize)
                }
            }
            Target::QuadSpi if self.rcc.link_enabled(quadspi::GATE) => {
                self.access_qspi(offset, n, lanes, Some(shifted));
                Ok(())
            }
            Target::Fdcan(i) if self.rcc.link_enabled(fdcan::GATE) => {
                self.access_fdcan(i, offset, Some(shifted));
                Ok(())
            }
            Target::FdcanRam if self.rcc.link_enabled(fdcan::GATE) => {
                self.access_fdcan_ram(address - FDCAN_RAM, Some((shifted, lanes)));
                Ok(())
            }
            Target::Fmc if self.rcc.fmc_enabled() => self.fmc_register(offset, shifted, lanes),
            Target::Security(bit) if self.security_div(bit) != 0 => {
                self.write_security(bit, offset, shifted)
            }
            Target::Hrtim if self.rcc.link_enabled(crate::hrtim::GATE) => {
                self.lines_dirty = true;
                self.deadline.set(None);
                let clock = self.hrtim_clock();
                let h = self.hrtim.get_or_insert_with(Default::default);
                h.configure(self.now, clock);
                let result = h.write(offset, shifted);
                let dac = std::mem::take(&mut h.dac);
                if dac != 0 {
                    self.hrtim_dac(dac, self.now);
                }
                if matches!(offset, 0x3b0..=0x3d4) || offset == 0 {
                    self.sample_hrtim_inputs();
                }
                self.drive_hrtim();
                result
            }
            Target::Opamp if self.rcc.opamp_enabled() => {
                let result = self.adc.model.write_opamp(
                    (offset / 16) as usize,
                    offset & 12,
                    shifted,
                    lanes,
                    self.now,
                );
                self.adc_changed();
                result
            }
            Target::Dfsdm if self.rcc.dfsdm_enabled() => {
                let result = self.adc.model.dfsdm.write(offset, shifted, lanes, true);
                self.service_dma();
                self.adc_changed();
                result
            }
            Target::Comp if self.rcc.comp_enabled() => self.write_comp(offset, shifted, lanes),
            Target::Vref if self.rcc.vref_enabled() => {
                let result = self.adc.model.write_vref(offset, shifted, lanes, self.now);
                self.adc_changed();
                result
            }
            Target::Rng if self.rcc.rng_enabled() => self.rng.write(offset, shifted, lanes),
            Target::Dac if self.rcc.link_enabled(crate::dac::GATE) => {
                self.timer_lines_dirty |= crate::tim::TimId::Tim6.irq_mask();
                let due = self.dac_due(self.now);
                let result = self.adc.model.dac_mut(self.now).write(
                    offset,
                    shifted,
                    due,
                    self.now,
                    self.rcc.clocks().cpu_hz,
                );
                self.adc_changed();
                result.and_then(|_| {
                    if offset == 0 {
                        self.check_dac_clock()
                    } else {
                        Ok(())
                    }
                })
            }
            Target::Ramecc(i) => {
                self.ramecc[i].write(offset, shifted);
                self.refresh_ramecc();
                Ok(())
            }
            // RM0433 §6.8 PWR_CR1.DBP protects writes independently of RTC_WPR.
            Target::Rtc if self.rtc_apb() && self.pwr.backup_writable() => {
                self.write_rtc(offset, shifted)
            }
            Target::Rcc => {
                use crate::rcc::registers::{D2CCIP1R, D3CCIPR};
                let old = matches!(offset, D2CCIP1R | D3CCIPR).then(|| self.rcc.audio_selectors());
                self.sync_rtc(self.now);
                self.rcc
                    .write(offset, shifted, lanes, self.pwr.backup_writable())
                    .and_then(|_| {
                        if offset == crate::rcc::registers::CSR {
                            self.check_dac_clock()?;
                        }
                        if let Some(old) = old {
                            self.switch_audio_clocks(old);
                        }
                        if offset == crate::rcc::registers::AHB4RSTR
                            && shifted & lanes & (1 << 19) != 0
                        {
                            self.crc = Default::default();
                        }
                        if offset == crate::rcc::registers::BDCR && self.backup_reset() {
                            self.reset_backup_domain();
                        }
                        self.sync_watchdogs(self.now);
                        self.schedule_rtc();
                        self.refresh()
                    })
                    .and_then(|_| self.check_limits())
            }
            Target::Adc(_) if n != 4 => return Err(BusError::Unmapped { address }),
            Target::Adc(b) => self.write_adc(b, address, shifted),
            Target::Pwr => {
                let lanes = if offset == 0 && self.break_locks & 4 != 0 {
                    lanes & !0xf0
                } else {
                    lanes
                };
                self.pwr.write(offset, shifted, lanes).and_then(|_| {
                    self.schedule_usb();
                    self.refresh_adc();
                    if offset == 0 {
                        self.update_pvd();
                    }
                    if offset == 0x28 {
                        self.pwr.sample_wakeup(&self.gpio, true);
                    }
                    self.check_limits()
                })
            }
            Target::Flash => {
                self.flash_write::<CPU>(address, FlashWrite::Register(offset, shifted, lanes))?;
                self.check_limits()
            }
            Target::Usb(i, a) => {
                self.usb_access(i, a, lanes, Some(shifted));
                Ok(())
            }
            Target::Eth(off) if self.eth.enabled() => self.write_eth(off, shifted, lanes),
            Target::Axi(r) => {
                self.axi.write(r, shifted, lanes);
                Ok(())
            }
            Target::Wwdg => {
                self.write_wwdg(offset, shifted, lanes);
                Ok(())
            }
            Target::Crc => {
                self.crc_access(address, Some((shifted, lanes)));
                Ok(())
            }
            Target::Lptim(i) => {
                self.write_lptim(i, offset, shifted, lanes);
                Ok(())
            }
            Target::Iwdg => {
                self.write_iwdg(offset, shifted, lanes);
                Ok(())
            }
            Target::Dbg => {
                self.dbg.write(offset, shifted, lanes);
                Ok(())
            }
            Target::Syscfg if self.rcc.syscfg_enabled() && offset == 0x18 => {
                self.break_locks |= shifted & lanes & 0xfecc;
                self.update_breaks();
                Ok(())
            }
            Target::Syscfg if self.rcc.syscfg_enabled() => {
                self.sample_ports();
                syscfg::write(
                    &mut self.pwr,
                    &mut self.cccsr,
                    &mut self.pmcr,
                    &mut self.exticr,
                    offset,
                    shifted,
                    lanes,
                )
                .inspect(|_| {
                    self.refresh_adc();
                    self.refresh_eth()
                })
                .and_then(|_| self.check_limits())
            }
            Target::Gpio(i) if self.rcc.gpio_enabled(i) => {
                self.gpio[i].write(offset, shifted, lanes);
                self.dirty_ports |= 1 << i;
                if matches!(offset, gpio_reg::MODER | gpio_reg::AFRL | gpio_reg::AFRH) {
                    self.refresh_eth();
                    self.schedule_usb();
                    self.reroute_ports();
                    for t in &mut self.tim {
                        t.sync(self.now);
                    }
                    self.rebuild_routes();
                }
                self.sample_ports();
                Ok(())
            }
            Target::Usart(id) if self.rcc.usart_enabled(id) => {
                let now = self.now;
                let u = self.usart_mut(id);
                u.write(offset, shifted, lanes, now);
                if let Some(msg) = u.unsupported() {
                    Err(msg)
                } else {
                    if matches!(
                        offset,
                        usart::reg::CR1 | usart::reg::CR2 | usart::reg::CR3 | usart::reg::RQR
                    ) {
                        self.drive_rts();
                        self.service_dma();
                    }
                    Ok(())
                }
            }
            _ => Ok(()),
        };
        if let Err(reason) = result {
            self.attention
                .set_unsupported_if_absent(|| format!("unsupported: {reason} at {address:#010x}"));
        }
        Ok(())
    }

    // RM0433 §8.7. VSWRST holds the domain in reset even across SYSRESETREQ.
    fn backup_reset(&self) -> bool {
        self.rcc.read(crate::rcc::registers::BDCR).unwrap() & (1 << 16) != 0
    }
    fn rtc_apb(&self) -> bool {
        self.rcc.link_enabled((crate::rcc::registers::APB4ENR, 16)) && !self.backup_reset()
    }
    fn check_limits(&mut self) -> Result<(), &'static str> {
        let scale = self.pwr.vos();
        if let Err(reason) = self.rcc.check(scale) {
            let c = self.rcc.clocks();
            self.attention.push_op_limit((
                reason.into(),
                format!("CPU {} Hz, HCLK {} Hz, VOS {}", c.cpu_hz, c.hclk_hz, scale),
            ));
        }
        if let Err(reason) = self.flash_if.check(scale, self.rcc.clocks().hclk_hz) {
            let c = self.rcc.clocks();
            self.attention.push_op_limit((
                reason.into(),
                format!(
                    "HCLK {} Hz, VOS {}, latency {}",
                    c.hclk_hz,
                    scale,
                    self.flash_if.read(0).unwrap_or(0) & 0xf
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn invalidate_groups(&mut self) {
        self.refresh_memory_mode();
        self.fmc_line_dirty = true;
        self.timer_events.invalidate_all();
        self.usart_events.invalidate_all();
        self.dma_lines_dirty = u16::MAX;
        self.bdma_lines_dirty = true;
        self.timer_lines_dirty = (1 << tim::IRQS.len()) - 1;
        self.exti_lines_dirty = true;
        self.usb_lines_dirty = true;
        self.usart_lines_dirty = 0x1ff;
        self.lines_dirty = true;
        self.deadline.set(None);
    }
    fn refresh(&mut self) -> Result<(), &'static str> {
        self.invalidate_groups();
        for i in 0..2 {
            if self.rcc.dma_reset(i) {
                self.dma[i] = Dma::new();
                for channel in i * 8..i * 8 + 8 {
                    self.mux.write(channel as u32 * 4, 0, u32::MAX);
                }
            }
        }
        if self.rcc.link_reset(dma2d::GATE) {
            self.dma2d = None;
        }
        if self.rcc.mdma_reset() {
            self.mdma = Default::default();
        }
        if self.rcc.bdma_reset() {
            self.bdma = Default::default();
            self.mux2 = Default::default();
            self.mux2_inputs = None;
        }
        if self.rcc.dma_reset(0) && self.rcc.dma_reset(1) {
            self.mux = Default::default();
        }
        if self.rcc.fmc_reset() {
            self.sd = Default::default();
            self.fmc = Default::default();
            self.refresh_memory_mode();
        }
        if self.rcc.link_reset(crate::hrtim::GATE) {
            self.hrtim = None;
            self.lines_dirty = true;
        } else if self.hrtim.is_some() {
            let clock = self.hrtim_clock();
            self.hrtim.as_mut().unwrap().configure(self.now, clock);
        }
        if self.rcc.rng_reset() {
            self.rng = Default::default();
        }
        self.adc.model.dfsdm_enabled = self.rcc.dfsdm_enabled();
        self.adc
            .model
            .dfsdm
            .gate(self.adc.model.dfsdm_enabled, self.now);
        if self.rcc.dfsdm_reset() {
            *self.adc.model.dfsdm = Default::default();
            self.adc_changed();
        }
        if self.rcc.opamp_reset() {
            self.adc.model.reset_opamp(self.now);
            self.adc_changed();
        }
        if self.rcc.comp_reset() {
            self.reset_comp();
        }
        if self.rcc.vref_reset() {
            self.adc.model.reset_vref(self.now);
            self.adc_changed();
        }
        if self.rcc.syscfg_reset() {
            self.pwr.oden = false;
            self.cccsr = 0;
            self.pmcr = syscfg::pmcr_reset(self.package);
            self.exticr = [0; 4];
        }
        let mut mux_reset = false;
        for (i, port) in PortId::ALL.into_iter().enumerate() {
            if self.rcc.gpio_reset(i) {
                mux_reset = true;
                self.dirty_ports |= 1 << i;
                self.gpio[i].reset_registers(self.package.bond(port));
                self.reroute_ports();
            }
        }
        for (id, t) in TimId::ALL.into_iter().zip(&mut self.tim) {
            let (enabled, reset) = self.rcc.timer_gate(id);
            if reset {
                self.timer_requests.reset(id as usize);
                t.reset(self.now);
            }
            t.set_clock(enabled, self.rcc.timer_divider(id.apb2()), self.now);
        }
        self.bind_signal_clocks();
        self.update_breaks();
        self.refresh_eth();
        self.schedule_usb();
        self.refresh_security();
        self.refresh_qspi();
        self.refresh_fdcan();
        self.refresh_adc();
        self.bind_links();
        // RCC can change peripheral outputs, but only GPIO reset changes the mux.
        if mux_reset {
            self.rebuild_routes();
        } else {
            self.refresh_pads();
        }
        self.sample_ports();
        for (id, u) in UsartId::ALL.into_iter().zip(&mut self.usart) {
            if self.rcc.usart_reset(id) {
                u.reset()
            }
            let ratio = self.rcc.usart_ratio(id)?;
            if let Some((cpu, kernel)) = ratio {
                u.set_kernel_clock(cpu, kernel, self.now);
            }
            u.set_clock_enabled(ratio.is_some(), self.now);
        }
        self.drive_rts();
        self.service_dma();
        Ok(())
    }
}

impl BusAccessor<()> for Stm32h743Bus {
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
        let (i, pos) = m::window(address, 2)?;
        if i != 0 && !self.ram_checks.is_empty() {
            return None;
        }
        if i == 0 && !self.flash_if.executable(pos, 2) {
            return None;
        }
        Some(read_bytes(&self.memory[i], pos, 2) as u16)
    }

    fn probe(
        &self,
        _: &(),
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if m::fmc_external(address).is_some() {
            return self.probe_fmc(address, width, kind);
        }
        if kind == BusAccessKind::Read {
            return self.check(address, width).map(|_| ());
        }
        match self.check(address, width)? {
            Target::Signature(_) if kind == BusAccessKind::Write => {
                Err(BusError::Unmapped { address })
            }
            Target::Adc(_) if width != AccessWidth::Word => Err(BusError::Unmapped { address }),
            _ => Ok(()),
        }
    }
}

// The state format stores a length for each physical D2 bank (RM0433 §2.3).
mod memory_state {
    use super::m;
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    type Memory = [Box<[u8]>; m::WINDOWS.len()];
    const BANK: usize = 128 * 1024;

    pub fn serialize<S: Serializer>(memory: &Memory, serializer: S) -> Result<S::Ok, S::Error> {
        let [flash, itcm, dtcm, axi, d2, d3, backup] = memory.each_ref().map(Box::as_ref);
        let (sram1, rest) = d2.split_at(BANK);
        let (sram2, sram3) = rest.split_at(BANK);
        [flash, itcm, dtcm, axi, sram1, sram2, sram3, d3, backup].serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<super::CacheAligned<Memory>, D::Error> {
        let [flash, itcm, dtcm, axi, sram1, sram2, sram3, d3, backup] =
            <[Box<[u8]>; 9]>::deserialize(deserializer)?;
        if (sram1.len(), sram2.len(), sram3.len()) != (BANK, BANK, 32 * 1024) {
            return Err(D::Error::custom("invalid STM32H743 D2 bank sizes"));
        }
        let d2 = [sram1, sram2, sram3].concat().into_boxed_slice();
        Ok(super::CacheAligned([
            flash, itcm, dtcm, axi, d2, d3, backup,
        ]))
    }
}

#[test]
fn usart_lines_stay_clean_between_accesses_and_events() {
    let mut bus = Stm32h743Bus::new(None, false);
    assert!(bus.take_usart_line_change());
    bus.sync(Tick(1));
    assert!(!bus.take_usart_line_change());
    bus.write32(&(), m::RCC_BASE + 0xe8, 1 << 18).unwrap();
    assert!(bus.take_usart_line_change());
    let base = UsartId::Usart3.base();
    bus.write32(&(), base + usart::reg::BRR, 16).unwrap();
    bus.write32(&(), base, usart::bit::CR1_UE | usart::bit::CR1_RE)
        .unwrap();
    assert!(bus.usart_mut(UsartId::Usart3).push_rx(42, Tick(10)));
    assert!(bus.take_usart_line_change());
    bus.sync(Tick(9));
    assert!(!bus.take_usart_line_change());
    for at in [10, 170, 330] {
        assert!(bus.advance_to(Tick(at)));
        assert!(bus.take_usart_line_change());
        assert!(!bus.take_usart_line_change());
    }
    for offset in [usart::reg::ISR, usart::reg::RDR] {
        bus.read32(&(), base + offset).unwrap();
        assert!(bus.take_usart_line_change());
    }
    bus.write32(&(), m::RCC_BASE + 0x90, 1 << 18).unwrap();
    assert!(bus.take_usart_line_change());
    bus.reset_at(Tick(330), mimop_stm32_common::ip::ResetCause::Pin);
    assert!(bus.take_usart_line_change());
}

#[test]
fn external_drive_does_not_need_a_mux_snapshot() {
    let mut bus = Stm32h743Bus::new(None, false);
    let mut port = bus.gpio_mut(PortId::D);
    port.set_external(11, Some(true));
    assert!(port.mux.is_none());
}

#[test]
fn gated_eth_does_not_need_repeated_irq_samples() {
    let mut bus = Stm32h743Bus::new(None, false);
    bus.take_eth_line_change();
    bus.sync(Tick(10));
    assert!(!bus.take_eth_line_change());
}
