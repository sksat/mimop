mod dma_master;
mod observe;
mod protection;
pub mod reset;

mod sysctrl;
mod usb;
mod usb_boot;
mod wired;
use std::collections::HashMap;

use mimop::board::{FaultPolicy, LockupReport, UartRxAccept};
use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use mimop::debug::{BreakpointId, CoreId, DebugTarget, RegisterId, StopReason};
use mimop::lenient_mmio::{LenientBus, LenientMmio, MmioPolicy};
use mimop::profile::ProfileCounters;
use mimop::time::Tick;
use mimop_cortex_m::v6m::fault::{self, FaultOutcome, SvcOutcome};
use mimop_cortex_m::v6m::protection::{
    TransferRollback, execute_checked, in_scs_fallback, ppb_fallback,
};
use mimop_cortex_m::v6m::scs::Exception;
use mimop_rp_common::DreqSource;
use mimop_rp_common::lenient_mmio::RpPolicy;
use mimop_rp_common::pl011::UART_REF_CLK_HZ;
use mimop_rp_common::uart::rx_enqueue_to_accept as uart_enqueue_to_accept;

use crate::adc::{ADC_BASE, ADC_SIZE, Adc};
use crate::bus::{ArbitratedBus, MasterId, WriteKind};
use crate::clocks::{Clocks, gate};
use crate::core::Core;
use crate::core::RpScs;
use crate::cpu::decode::DecodedInsn;
use crate::cpu::decode_cache::DecodeCache;
use crate::cpu::execute;
use crate::cpu::state::CpuState;
use crate::dma::DmaController;
use crate::errata::{ChipVariant, ERRATA, ErrataConfig, ErrataError, ErrataSet, RP2040_E1};
use crate::i2c::{I2C_SIZE, I2C0_BASE, I2C1_BASE, I2c, IC_DATA_CMD};
use crate::leniency::{Leniency, LeniencyBits};
use crate::multicore::{BootAction, Core1BootProtocol};
use crate::pio::block::PioBlock;
use crate::pll::Pll;
use crate::pwm::Pwm;
use crate::rtc::{RTC_BASE, RTC_SIZE, Rtc};
use crate::sio::{GpioState, InterCoreFifo, Sio};
use crate::spi::{SPI_SIZE, SPI0_BASE, SPI1_BASE, Spi};
use crate::stubs::{IoBank0, StubPeripheral};
use crate::timer::Timer;
use crate::uart::{UART_SIZE, UART0_BASE, UART1_BASE, Uart};
use crate::watchdog::Watchdog;
use crate::xosc::Xosc;
use mimop_rp_common::timer::TimeSpan;
/// Converts between clk_sys cycles and time.
pub(crate) type SysClock =
    mimop_rp_common::sys_clock::SysClock<{ crate::timer::SYS_CLK_HZ }, { crate::clocks::ROSC_HZ }>;
use crate::{psm::Psm, resets::Resets, vreg::Vreg};

/// Boot parameters saved from `load_elf()` for debugger reset.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct BootParams {
    entry_point: u32,
    initial_sp: u32,
    vtor: u32,
}

#[cfg(test)]
mod rom_flash_wiring_tests;

/// MMIO peripherals grouped behind a single struct so the per-step bus
/// views (`SystemBus`, `LocalDmaBus`) borrow ONE `&mut Peripherals` instead of
/// ~10 individual references. This halves the pointer stores when the view
/// is materialized in `step_cpu` (hot path; see perf notes in git history).
///
/// `DmaController` deliberately stays OUT of this struct: DMA is both a
/// peripheral and a bus master, so `step_dma` must borrow `&mut dma`
/// disjointly from the `LocalDmaBus` view that borrows `&mut Peripherals`.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Peripherals {
    pub strips: mimop::components::ws2812::Strips,
    pub spi_bus: mimop_rp_common::spi::SpiBus,
    pub qspi: crate::qspi::Qspi,
    pub busctrl: mimop_rp_common::busctrl::BusCtrl<false>,
    pub syscfg: crate::syscfg::Syscfg,
    pub tbman: crate::tbman::Tbman,
    pub(crate) bootsel: bool,
    pub(crate) rom_flash: bool,
    sysinfo_variant: crate::errata::Stepping,
    #[serde(skip)]
    warn_count: bool,
    #[serde(skip)]
    warn_badwrite: bool,
    pub sio: Sio,
    pub timer: Timer,
    pub adc: Adc,
    pub uart0: Uart,
    pub uart1: Uart,
    pub spi0: Spi,
    pub spi1: Spi,
    pub i2c0: I2c,
    pub i2c1: I2c,
    pub i2c_bus: mimop_rp_common::dw_apb_i2c::network::Network,
    pub pio0: PioBlock,
    pub pio1: PioBlock,
    pub pwm: Pwm,
    pub rtc: Rtc,
    pub io_bank0: IoBank0,
    pub stubs: Vec<StubPeripheral>,
    pub rosc: crate::clocks::Rosc,
    pub clocks: Clocks,
    pub xosc: Xosc,
    pub pll_sys: Pll,
    pub pll_usb: Pll,
    usb: usb::Link,
    pub(crate) sys_clock: SysClock,
    pub watchdog: Watchdog,
    pub leniency: LeniencyBits,
    pub psm: Psm,
    pub resets: Resets,
    pub vreg: Vreg,
    uart_clock_refresh_at: Option<u64>,
}

macro_rules! restore_noop {
    ($($component:ty),+ $(,)?) => {
        $(impl mimop::state::RestoreState for $component {
            fn validate_restored(&self) -> Result<(), mimop::state::StateError> { Ok(()) }
            fn rebuild_caches(&mut self) {}
        })+
    };
}

restore_noop!(
    crate::syscfg::Syscfg,
    crate::tbman::Tbman,
    Rtc,
    Clocks,
    Xosc,
    Pll,
    Watchdog,
    StubPeripheral,
    Psm,
    Resets,
    Vreg,
    LeniencyBits
);

impl mimop::state::RestoreState for Sio {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        mimop::state::RestoreState::validate_restored(&self.fifo)
    }
    fn rebuild_caches(&mut self) {
        mimop::state::RestoreState::rebuild_caches(&mut self.fifo);
    }
}

impl mimop::state::RestoreState for Peripherals {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        let Self {
            qspi,
            busctrl: _,
            syscfg,
            tbman,
            bootsel: _,   // board input is serialized and checked by the board
            rom_flash: _, // validated against the system boot tag
            sysinfo_variant: _,
            warn_count: _,
            warn_badwrite: _,
            sio,
            timer,
            adc,
            uart0,
            uart1,
            strips,
            spi_bus,
            spi0,
            spi1,
            i2c0,
            i2c1,
            i2c_bus,
            pio0,
            pio1,
            pwm,
            rtc,
            io_bank0,
            stubs,
            clocks,
            xosc,
            pll_sys,
            pll_usb,
            usb,
            sys_clock: _,
            watchdog,
            leniency,
            psm,
            resets,
            vreg,
            uart_clock_refresh_at: _,
            rosc: _,
        } = self;
        macro_rules! check { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::validate_restored($item)?;)+ }; }
        check!(
            syscfg, tbman, sio, timer, adc, uart0, uart1, spi_bus, spi0, spi1, i2c0, i2c1, i2c_bus,
            pio0, pio1, pwm, rtc, io_bank0, clocks, xosc, pll_sys, pll_usb, usb, watchdog,
            leniency, psm, resets, vreg
        );
        strips.validate(crate::timer::SYS_CLK_HZ, 30)?;
        i2c_bus.validate_routes(spi_bus)?;
        for stub in stubs {
            mimop::state::RestoreState::validate_restored(stub)?;
        }
        check!(&qspi.io.bank);
        qspi.validate_restored(qspi.flash.capacity)?;
        if !self.sys_clock.valid() || !watchdog.valid() || !self.rosc.valid() {
            return Err(mimop::state::StateError::InvalidState("clocks".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        self.refresh_bus();
        self.clocks.rosc = self.rosc.output_hz();
        self.clocks.sys_hz = self.sys_clock.hz();
        let Self {
            qspi,
            busctrl: _,
            syscfg,
            tbman,
            bootsel,
            rom_flash: _, // checked against the system boot tag
            sysinfo_variant: _,
            warn_count: _,
            warn_badwrite: _,
            sio,
            timer,
            adc,
            uart0,
            uart1,
            strips: _,
            spi_bus,
            spi0,
            spi1,
            i2c0,
            i2c1,
            i2c_bus,
            pio0,
            pio1,
            pwm,
            rtc,
            io_bank0,
            stubs,
            clocks,
            xosc,
            pll_sys,
            pll_usb,
            usb,
            sys_clock: _,
            watchdog,
            leniency,
            psm,
            resets,
            vreg,
            uart_clock_refresh_at: _,
            rosc: _,
        } = self;
        macro_rules! rebuild { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::rebuild_caches($item);)+ }; }
        qspi.source.out = sio.gpio_hi.out();
        qspi.source.oe = sio.gpio_hi.oe();
        qspi.source.bootsel = *bootsel;
        qspi.source.cs_low = qspi.ssi.own_ss_low();
        rebuild!(
            &mut qspi.io.bank,
            syscfg,
            tbman,
            sio,
            timer,
            adc,
            uart0,
            uart1,
            spi_bus,
            spi0,
            spi1,
            i2c0,
            i2c1,
            i2c_bus,
            pio0,
            pio1,
            pwm,
            rtc,
            io_bank0,
            clocks,
            xosc,
            pll_sys,
            pll_usb,
            usb,
            watchdog,
            leniency,
            psm,
            resets,
            vreg
        );
        for stub in stubs {
            mimop::state::RestoreState::rebuild_caches(stub);
        }
        self.refresh_spi_due();
    }
}

impl Peripherals {
    // Keep ordinary transfers independent of dormant bus monitors and power controls.
    pub(crate) fn refresh_bus(&mut self) {
        self.clocks.blocked = gate::INFRA & (self.clocks.off | self.psm.held());
        self.clocks.bus_until = if self.busctrl.active() || self.clocks.blocked != 0 {
            u64::MAX
        } else {
            self.syscfg.memory.until
        };
    }

    /// The block exists, but it has no system clock or the PSM holds it in reset.
    #[cold]
    pub(crate) fn unreachable(&self, address: u32) -> bool {
        self.clocks.off & gate::endpoint(address) != 0
            || self.clocks.blocked & gate::infra(address) != 0
    }

    /// The selected clock gates changed.
    pub(crate) fn refresh_gates(&mut self, now: u64) {
        self.refresh_bus();
        self.watchdog
            .set_stopped(self.clocks.off & gate::WATCHDOG != 0, now);
    }

    /// A source of `clk_sys` or `clk_ref` changed. Without a source the chip stops
    /// until RESUS, the source or a reset brings the clock back (§2.15.5).
    #[cold]
    pub(crate) fn refresh_sys_clock(&mut self, now: u64) {
        use mimop_rp_common::Dormant;
        self.clocks.rosc = self.rosc.output_hz();
        let time = self.sys_clock.time(now);
        let hz = |id| {
            self.clocks
                .source_hz(id, &self.pll_sys, &self.pll_usb, &self.xosc, time)
        };
        let (reference, sys) = (hz(8), hz(9));
        self.clocks.resus.watch(
            self.clocks.read(0x78),
            time,
            crate::timer::SYS_CLK_HZ,
            sys,
            reference,
        );
        // A clock that will trip RESUS has no further edge until then.
        let sys = sys.filter(|_| self.clocks.resus.due.is_none());
        if self.sys_clock.select(now, sys) {
            self.sys_clock_changed(now);
        }
        self.watchdog
            .set_rates(now, self.sys_clock.hz(), reference.unwrap_or(0));
        self.sync_tick_generator(now);
        self.clocks.irq = self.clocks.read(0xc4) != 0;
        if matches!(self.xosc.power, Dormant::Running | Dormant::ClockLost(_)) {
            self.xosc.power = if sys.is_some() {
                Dormant::Running
            } else {
                let resus = self.clocks.resus.due.unwrap_or(u64::MAX);
                let crystal = self.xosc.stable_at().filter(|&t| t > time);
                let next = resus.min(crystal.unwrap_or(u64::MAX));
                Dormant::ClockLost(self.sys_clock.tick(next))
            };
        }
    }

    /// The boot ROM runs, so every clock starts in its reset state.
    fn start_clocks_from_reset(&mut self, now: u64) {
        self.sys_clock.start_from_reset();
        self.watchdog.start_from_reset(now);
        self.refresh_sys_clock(now);
    }

    fn fix_sys_clock(&mut self, now: u64, fixed: bool) {
        self.sys_clock.set_fixed(now, fixed);
        self.sys_clock_changed(now);
        self.refresh_sys_clock(now);
    }

    fn sys_clock_changed(&mut self, now: u64) {
        self.clocks.sys_hz = self.sys_clock.hz();
        self.update_uart_clock(now);
    }

    /// TIMER counts the ticks of the generator in the WATCHDOG (§4.7.2).
    pub(crate) fn sync_tick_generator(&mut self, now: u64) {
        self.timer
            .set_reference(Tick(now), self.watchdog.generator());
    }

    fn external_rtc(&self) -> bool {
        let ctrl = self.clocks.read(0x6c);
        self.clocks.off & gate::RTC == 0
            && ctrl & 0xc00 == 0x800
            && matches!((ctrl >> 5) & 7, 4 | 5)
    }
    fn refresh_rtc(&mut self, now: u64) {
        let now = self.sys_clock.time(now);
        let ctrl = self.clocks.read(0x6c);
        let startup = self.xosc.stable_at();
        let stable = startup.is_some();
        let hz = if ctrl & 0xc00 != 0x800 {
            0
        } else {
            match (ctrl >> 5) & 7 {
                0 => self.pll_usb.output_hz(stable).unwrap_or(0),
                1 => self.pll_sys.output_hz(stable).unwrap_or(0),
                2 => 6_000_000,
                3 if stable => crate::xosc::XOSC_HZ,
                i @ (4 | 5) => {
                    let hz = self.clocks.gpin[(i - 4) as usize];
                    if hz == 0 {
                        self.leniency.record(Leniency::MissingGpin);
                    }
                    u64::from(hz)
                }
                _ => 0,
            }
        };
        let div = self.clocks.read(0x70);
        let start = if hz != 0 && matches!((ctrl >> 5) & 7, 0 | 1 | 3) {
            startup.unwrap_or(now).max(now)
        } else {
            now
        };
        self.rtc.set_clock(
            Tick(now),
            Tick(start),
            hz,
            if div < 256 { (1 << 24) + div } else { div },
        );
    }
    #[cold]
    #[inline(never)]
    fn defer(&mut self, off: u64, now: u64, ticks: u64) {
        let (start, time) = (self.sys_clock.time(now), self.sys_clock.span(now, ticks));
        gate::SERIAL.defer(
            off,
            ticks,
            time,
            self.xosc.stable_at(),
            [&mut self.spi0, &mut self.spi1],
            &mut self.spi_bus,
            &mut self.i2c_bus,
            |time| self.sys_clock.tick(time),
        );
        if off & gate::ADC != 0 {
            self.adc.defer(time);
        }
        if off & gate::PIO0 != 0 {
            self.pio0.defer(ticks);
        }
        if off & gate::PIO1 != 0 {
            self.pio1.defer(ticks);
        }
        if off & gate::RTC != 0 {
            self.rtc.defer(start, time);
        }
        if off & gate::TIMER != 0 {
            // Only DORMANT stops clk_ref, and with it the tick generator.
            let dormant = off | gate::RTC == u64::MAX;
            self.timer.defer(now, ticks, true, dormant);
        }
        if off & gate::UART0 != 0 {
            self.uart0.defer(start, time);
        }
        if off & gate::UART1 != 0 {
            self.uart1.defer(start, time);
        }
    }
    fn sync_qspi(&mut self) {
        self.qspi.source.out = self.sio.gpio_hi.out();
        self.qspi.source.oe = self.sio.gpio_hi.oe();
        self.sio.gpio_hi_in = self.qspi.settle(self.bootsel);
    }
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Drive {
    mask: u32,
    level: u32,
}

impl Peripherals {
    /// Attach to the SPI controller selected by the declared GPIOs.
    pub fn attach_spi_target(
        &mut self,
        t: Box<dyn mimop::components::spi_target::SpiTarget>,
    ) -> Result<usize, String> {
        self.i2c_bus.attach_spi_target(&mut self.spi_bus, t)
    }

    /// Attach to the I2C controller selected by the declared GPIOs.
    pub fn attach_i2c_target(
        &mut self,
        t: Box<dyn mimop::components::i2c_target::I2cTarget>,
    ) -> Result<usize, String> {
        self.i2c_bus.attach_i2c_target(&self.spi_bus, t)
    }

    pub fn attach_bus_component(
        &mut self,
        spec: &mimop::bus_component::BusComponentSpec,
    ) -> Result<usize, String> {
        self.i2c_bus.check_spi(&self.spi_bus, spec)?;
        self.spi_bus.attach(spec)
    }

    #[inline]
    fn serial_outputs(&self) -> (u64, u64) {
        if !self.io_bank0.has_serial_outputs() {
            return (0, 0);
        }
        let (out, oe) = mimop_rp_common::spi::outputs(&self.io_bank0, &self.spi0, &self.spi1);
        let (rts, enable) = self.io_bank0.rts_outputs(&self.uart0, &self.uart1);
        let vbus = self.io_bank0.func_mask(9) & 0x9249_2492_4924;
        (
            out | rts
                | if vbus != 0 && self.usb.vbus_enabled() {
                    vbus
                } else {
                    0
                },
            oe | enable | vbus,
        )
    }
    fn running_serial_due(&self, off: u64) -> u64 {
        gate::SERIAL.running_due(
            off,
            self.xosc.stable_at(),
            [&self.spi0, &self.spi1],
            &self.spi_bus,
            &self.i2c_bus,
            self.usb.due,
            |time| self.sys_clock.tick(time),
        )
    }
    pub(crate) fn refresh_spi_due(&mut self) {
        let stable = self.xosc.stable_at();
        self.i2c_bus.set_spi_due(
            self.sys_clock.tick(
                self.spi0
                    .next_event(stable)
                    .min(self.spi1.next_event(stable))
                    .min(self.spi_bus.due()),
            ),
        );
    }
    pub(crate) fn sync_spi(&mut self, now: u64) {
        let now = self.sys_clock.time(now);
        let hz = if self.clocks.read(0x48) & 1024 != 0 {
            0
        } else {
            self.clocks
                .clk_peri_hz(&self.pll_sys, &self.pll_usb, &self.xosc, now)
                .unwrap_or(0)
        };
        let levels = self.sio.gpio.input().into();
        let off = self.clocks.off;
        self.spi_bus.sync_clocked(
            &self.io_bank0,
            levels,
            &mut self.spi0,
            &mut self.spi1,
            now,
            crate::timer::SYS_CLK_HZ,
            hz,
            [off & gate::SPI0 != 0, off & gate::SPI1 != 0],
        );
        self.refresh_spi_due();
    }
    fn i2c_pins(&self) -> u64 {
        self.io_bank0.i2c_pins(self.sio.gpio.input().into())
    }
    fn sync_i2c(&mut self, now: u64) {
        self.i2c_bus.sync_clocked(
            now,
            self.i2c_pins(),
            &mut self.i2c0,
            &mut self.i2c1,
            [
                self.clocks.off & gate::I2C0 != 0,
                self.clocks.off & gate::I2C1 != 0,
            ],
        );
    }

    fn update_uart_clock(&mut self, tick: u64) {
        let now = self.sys_clock.time(tick);
        let src = self.clocks.read(0x94);
        if src != 0 {
            let hz = self
                .clocks
                .source_hz(src, &self.pll_sys, &self.pll_usb, &self.xosc, now);
            self.clocks.update_count(now, hz);
        }
        let ctrl = self.clocks.read(0x48);
        self.uart_clock_refresh_at =
            if ctrl & (1 << 11) != 0 && matches!((ctrl >> 5) & 7, 1 | 2 | 4) {
                self.xosc.stable_at().filter(|&at| at > now)
            } else {
                None
            };
        let hz = self
            .clocks
            .clk_peri_hz(&self.pll_sys, &self.pll_usb, &self.xosc, now)
            .unwrap_or(UART_REF_CLK_HZ);
        self.uart0.set_ref_clk_hz(hz);
        self.uart1.set_ref_clk_hz(hz);
        self.sync_spi(tick);
    }

    /// Whether a read of UARTFR has no effect but its value.
    #[inline]
    fn polls_uart(&self, clock: u64) -> bool {
        self.uart_clock_refresh_at.is_none() && self.clocks.off & clock == 0
    }

    fn refresh_uart_clock_if_due(&mut self, now: u64) {
        if self
            .uart_clock_refresh_at
            .is_some_and(|at| self.sys_clock.time(now) >= at)
        {
            self.update_uart_clock(now);
        }
    }
}

const CPU_EFFECT_PAD_WRITE: u32 = 1 << 12;
/// SIO FIFO write event targeting core 0 (boot protocol / inter-core
/// signaling).
const CPU_EFFECT_FIFO_CORE0: u32 = 1 << 1;
/// SIO FIFO write event targeting core 1.
const CPU_EFFECT_FIFO_CORE1: u32 = 1 << 2;
const CPU_EFFECT_PSM_PROC1_RESET: u32 = 1 << 3;
const CPU_EFFECT_SYSTEM_DEADLINE_DIRTY: u32 = 1 << 4;
const CPU_EFFECT_PSM_PROC1_RELEASE: u32 = 1 << 5;
const CPU_EFFECT_SIO_RESET: u32 = 1 << 6;
const CPU_EFFECT_SIO_SETTLE: u32 = 1 << 7;
const CPU_EFFECT_PSM_PROC0_RESET: u32 = 1 << 9;
const CPU_EFFECT_PSM_PROC0_RELEASE: u32 = 1 << 10;
const CPU_EFFECT_PSM_STAGES: u32 = 1 << 13;

/// A FIFO write the core 1 boot ROM has not completed yet.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct RomSend {
    word: u32,
    launch: Option<(u32, u32, u32)>,
}

fn write_psm(
    periph: &mut Peripherals,
    effects: &mut StepEffects,
    addr: u32,
    value: u32,
    write_kind: WriteKind,
) {
    let was_done = periph.psm.done(16);
    let was_proc0_done = periph.psm.done(15);
    let off = periph.psm.write(addr & 0xfff, value, write_kind);
    periph.refresh_bus();
    effects.psm_stages |= off & crate::psm::STAGES;
    if effects.psm_stages != 0 {
        effects.cpu_flags |= CPU_EFFECT_PSM_STAGES;
    }
    if off & (1 << 14) != 0 {
        periph.sio = Sio::new();
        periph.sync_qspi();
        effects.gpio_dirty = true;
        effects.cpu_flags |= CPU_EFFECT_SIO_RESET;
    }
    if off & (1 << 16) != 0 {
        effects.cpu_flags |= CPU_EFFECT_PSM_PROC1_RESET;
    }
    if off & (1 << 15) != 0 {
        effects.cpu_flags |= CPU_EFFECT_PSM_PROC0_RESET;
    }
    if !was_proc0_done && periph.psm.done(15) {
        effects.cpu_flags |= CPU_EFFECT_PSM_PROC0_RELEASE;
    }
    if !was_done && periph.psm.done(16) {
        effects.cpu_flags |= CPU_EFFECT_PSM_PROC1_RELEASE;
    }
}

/// Side effects of one subsystem step, propagated from the bus views back
/// to the step loop. Grouped behind a single `&mut` for the same
/// construction-cost reason as [`Peripherals`].
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct StepEffects {
    /// Dirty flag for GPIO output resolution. Set when SIO/PIO/IO_BANK0
    /// writes may have changed GPIO output or FUNCSEL configuration.
    /// When false, `resolve_gpio()` is skipped in `step_one()`.
    gpio_dirty: bool,
    /// Bus side effects (`CPU_EFFECT_*`), consumed after each CPU or DMA
    /// step so a DMA PSM write resets core 1 in its transfer tick.
    cpu_flags: u32,
    /// PSM stages before SIO that entered reset, consumed with `cpu_flags`.
    #[serde(skip)]
    psm_stages: u32,
    /// Set by a core 0 read of a pollable PIO status register
    /// (`PioBlock::is_poll_register`), SIO GPIO_IN or FIFO_ST, UARTFR, or a TIMER time register
    /// (TIMEHR, TIMELR, TIMERAWH, TIMERAWL); consumed by the fused loop,
    /// which may then try a polling fast-forward. A stale value is harmless:
    /// the fast-forward proves everything itself.
    // Performance-only proof hint; a cold hint can only miss a fast-forward.
    #[serde(skip)]
    poll_hint: bool,
    /// Set together with `poll_hint` by a CPU read of a TIMER time register
    /// (TIMEHR, TIMELR, TIMERAWH, TIMERAWL). Performance-only dispatch hint
    /// for the polling fast-forward; a stale value is harmless.
    // Performance-only timer polling hint.
    #[serde(skip)]
    poll_timer: bool,
    #[serde(skip)]
    mpu_error: Option<&'static str>,
    /// Ends a quiet batch tick through the full tail when an access can
    /// affect another block, a fault occurs, or CPU control flow needs it.
    /// A window starts with no asserted IRQ line or dirty GPIO. DMA runs
    /// after both CPUs; an MMIO effect, code write, or enabled completion IRQ
    /// finishes that tick through the full tail. TIMER time reads
    /// (TIMEHR/TIMELR/TIMERAWH/TIMERAWL) are pure functions of the tick and
    /// stay window-local (TIMELR's latch is unobservable before a window
    /// ends).
    /// Inline PIO steps after CPU0 and CPU1 in PIO0 then PIO1 order and is
    /// allowed only with both PIO IRQ routes disabled. Local FIFO accesses do
    /// not change SM deadlines; IRQ settling is gated on routing. All PIO
    /// reads except RXF use the immutable register path.
    // Performance-only batch exit hint, overwritten on batch entry.
    #[serde(skip)]
    batch_break: bool,
    #[serde(skip)]
    rtc_lazy: bool,
    /// The tick from which on the levels of pins wired to other boards are unknown.
    #[serde(skip)]
    inputs_known_until: KnownUntil,
    /// Set by an access that needs such a level, and was not made.
    #[serde(skip)]
    waits_for_input: bool,
    /// Set by every CPU access that may write a register.
    #[serde(skip)]
    wrote: bool,
}
/// A tick; everything is known by default.
#[derive(Clone, Copy)]
struct KnownUntil(u64);

impl Default for KnownUntil {
    fn default() -> Self {
        Self(u64::MAX)
    }
}

impl StepEffects {
    // RTC MMIO ends the window. Only the first access may replay past ticks,
    // since a newly overdue divider must wait for step(now) in the tail.
    fn sync_rtc(&mut self, periph: &mut Peripherals, now: Tick) {
        if std::mem::take(&mut self.rtc_lazy) {
            let before = periph.sys_clock.time(now.0.saturating_sub(1));
            periph.rtc.advance_to(Tick(before));
        }
    }
}

#[derive(Default)]
struct DmaStepOutcome {
    escape: bool,
    transferred: bool,
    stalled: bool,
}

fn dma_access_stays_local(periph: &Peripherals, address: u32, is_write: bool) -> bool {
    match decode_mmio(address) {
        MmioRegion::Pio { index, offset, .. } => {
            let pio = if index == 0 {
                &periph.pio0
            } else {
                &periph.pio1
            };
            (0x010..=0x02c).contains(&offset)
                && periph.clocks.off & (gate::PIO0 << index) == 0
                && offset.is_multiple_of(4)
                && pio.cpu_access_stays_local(offset, is_write)
        }
        MmioRegion::Sio { .. } | MmioRegion::Ppb | MmioRegion::Dma { .. } => false,
        _ => false,
    }
}

fn dma_transfer_stays_local(
    bus: &ArbitratedBus,
    periph: &Peripherals,
    dma: &DmaController,
    channel: usize,
    transfer: &mimop_rp_common::dma::DmaTransfer,
) -> bool {
    let memory = |address: u32, width: u32, is_write| {
        (address.is_multiple_of(width) && address.wrapping_sub(0x2000_0000) <= 264 * 1024 - width)
            || bus.is_memory_access(address, width, is_write)
    };
    let size = transfer.data_size;
    let local = |addr: u32, write| {
        memory(addr, size, write)
            || dma_access_stays_local(periph, if size < 4 { addr & !3 } else { addr }, write)
    };
    let read_local = local(transfer.read_addr, false);
    let write_local = local(transfer.write_addr, true);
    read_local && write_local && !dma.completion_escapes_inline(channel)
}

/// Escape before either endpoint can affect global scheduling.
fn step_dma_with(
    bus: &mut ArbitratedBus,
    periph: &mut Peripherals,
    dma: &mut DmaController,
    _effects: &mut StepEffects,
    profile: &mut ProfileCounters,
    current_tick: Tick,
) -> DmaStepOutcome {
    if dma.has_pending_settle() {
        return DmaStepOutcome {
            escape: true,
            ..DmaStepOutcome::default()
        };
    }
    let Some((channel, transfer)) = dma.peek_inline(|treq| dreq_asserted(periph, treq)) else {
        dma.settle();
        return DmaStepOutcome::default();
    };
    if bus.dma_blocked(transfer.read_addr, transfer.write_addr) {
        profile.inc_dma_stalls();
        dma.settle();
        return DmaStepOutcome {
            stalled: true,
            ..DmaStepOutcome::default()
        };
    }
    // Keep aligned SRAM copies out of the MMIO decoder. The arbitrated
    // write still records bank ownership and invalidates translated code.
    let (src, dst) = (transfer.read_addr, transfer.write_addr);
    if transfer.data_size == 4
        && (src | dst) & 3 == 0
        && src.wrapping_sub(0x2000_0000) < 264 * 1024
        && dst.wrapping_sub(0x2000_0000) < 264 * 1024
        && !dma.completion_escapes_inline(channel)
    {
        let data = bus.sram().read32(src).expect("validated SRAM");
        bus.write32(&MasterId::Dma, dst, data)
            .expect("validated SRAM");
    } else {
        if !dma_transfer_stays_local(bus, periph, dma, channel, &transfer) {
            return DmaStepOutcome {
                escape: true,
                ..DmaStepOutcome::default()
            };
        }
        let mut dma_bus = LocalDmaBus {
            bus,
            periph,
            current_tick,
        };
        let data = match transfer.data_size {
            1 => dma_bus.read8(transfer.read_addr).map(u32::from),
            2 => dma_bus.read16(transfer.read_addr).map(u32::from),
            _ => dma_bus.read32(transfer.read_addr),
        }
        .expect("validated local DMA read");
        let written = match transfer.data_size {
            1 => dma_bus.write8(transfer.write_addr, data as u8),
            2 => dma_bus.write16(transfer.write_addr, data as u16),
            _ => dma_bus.write32(transfer.write_addr, data),
        };
        assert!(written, "validated local DMA write");
    }
    dma.commit_inline(channel);
    dma.settle();

    DmaStepOutcome {
        escape: false,
        transferred: true,
        stalled: false,
    }
}

/// Run a due DMA slot without pulling its bus work or outcome handling into
/// the dual-core interpreter loop. PIO runs only after this returns.
#[inline(never)]
fn step_dual_dma_slot(
    bus: &mut ArbitratedBus,
    periph: &mut Peripherals,
    dma: &mut DmaController,
    effects: &mut StepEffects,
    profile: &mut ProfileCounters,
    tick: Tick,
    batch_dma_next: &mut u64,
) -> bool {
    let outcome = step_dma_with(bus, periph, dma, effects, profile, tick);
    if outcome.escape {
        return true;
    }
    // An inline slot never leaves settle work behind (pending work escapes
    // before the slot runs), so an idle outcome means nothing is ready.
    debug_assert!(!dma.has_pending_settle());
    *batch_dma_next = if outcome.transferred || outcome.stalled {
        tick.0 + 1
    } else {
        u64::MAX
    };
    false
}

#[cfg(test)]
fn assemble_dreq_from(periph: &Peripherals) -> u64 {
    let mut dreq: u64 = 0;

    // PIO0 TX not full (bits 0-3)
    for (sm, fifo) in periph.pio0.fifo.iter().enumerate() {
        if !fifo.tx_full() {
            dreq |= 1 << sm;
        }
    }
    // PIO0 RX not empty (bits 4-7)
    for (sm, fifo) in periph.pio0.fifo.iter().enumerate() {
        if !fifo.rx_empty() {
            dreq |= 1 << (4 + sm);
        }
    }
    // PIO1 TX not full (bits 8-11)
    for (sm, fifo) in periph.pio1.fifo.iter().enumerate() {
        if !fifo.tx_full() {
            dreq |= 1 << (8 + sm);
        }
    }
    // PIO1 RX not empty (bits 12-15)
    for (sm, fifo) in periph.pio1.fifo.iter().enumerate() {
        if !fifo.rx_empty() {
            dreq |= 1 << (12 + sm);
        }
    }
    // RP2040 §4.4.3.16: SSE and the corresponding DMA enable gate each request.
    // SPI0 TX (bit 16) — ready when FIFO has space and TXDMAE set
    if periph.spi0.tx_dreq() {
        dreq |= 1 << 16;
    }
    // SPI0 RX (bit 17) — data available and RXDMAE set
    if periph.spi0.rx_dreq() {
        dreq |= 1 << 17;
    }
    // SPI1 TX (bit 18)
    if periph.spi1.tx_dreq() {
        dreq |= 1 << 18;
    }
    // SPI1 RX (bit 19)
    if periph.spi1.rx_dreq() {
        dreq |= 1 << 19;
    }
    // I2C DREQ lines are gated by IC_DMA_CR (TDMAE/RDMAE) AND IC_ENABLE:
    // DW_apb_i2c only drives the DREQ when the corresponding DMA enable bit
    // is set and the block is enabled. A disabled block holds its TX FIFO
    // flushed/empty, so without the enable gate it would immediately assert
    // TX DREQ and let DMA push IC_DATA_CMD writes that write_data_cmd() then
    // drops. (RP2040 Datasheet §2.5.3.1, DREQ table: I2C0_TX=32, I2C0_RX=33,
    // I2C1_TX=34, I2C1_RX=35.)
    if periph.i2c0.tx_request() {
        dreq |= 1 << 32;
    }
    if periph.i2c0.rx_request() {
        dreq |= 1 << 33;
    }
    if periph.i2c1.tx_request() {
        dreq |= 1 << 34;
    }
    if periph.i2c1.rx_request() {
        dreq |= 1 << 35;
    }
    // UART DREQs require UARTDMACR's direction enable as well as FIFO state.
    // UART0 TX (bit 20)
    if periph.uart0.tx_dma_enabled() && periph.uart0.tx_space_available() {
        dreq |= 1 << 20;
    }
    // UART0 RX (bit 21)
    if periph.uart0.rx_dma_enabled() && periph.uart0.rx_available() {
        dreq |= 1 << 21;
    }
    // UART1 TX (bit 22) — ready when FIFO has space
    if periph.uart1.tx_dma_enabled() && periph.uart1.tx_space_available() {
        dreq |= 1 << 22;
    }
    // UART1 RX (bit 23)
    if periph.uart1.rx_dma_enabled() && periph.uart1.rx_available() {
        dreq |= 1 << 23;
    }
    // ADC (bit 36) — FCS.DREQ_EN set and the FIFO has samples to drain.
    if periph.adc.dreq_asserted() {
        dreq |= 1 << crate::dma::DREQ_ADC;
    }

    dreq | (u64::from(periph.qspi.stream.dreq()) << 37)
}

/// Evaluate just the selected RP2040 DREQ source. Keep in sync with
/// `assemble_dreq_from`, which is the reference for the full DREQ word.
fn dreq_asserted(periph: &Peripherals, treq: u8) -> bool {
    match treq {
        0..=3 => !periph.pio0.fifo[treq as usize].tx_full(),
        4..=7 => !periph.pio0.fifo[(treq - 4) as usize].rx_empty(),
        8..=11 => !periph.pio1.fifo[(treq - 8) as usize].tx_full(),
        12..=15 => !periph.pio1.fifo[(treq - 12) as usize].rx_empty(),
        16 => periph.clocks.off & gate::SPI0 == 0 && periph.spi0.tx_dreq(),
        17 => periph.clocks.off & gate::SPI0 == 0 && periph.spi0.rx_dreq(),
        18 => periph.clocks.off & gate::SPI1 == 0 && periph.spi1.tx_dreq(),
        19 => periph.clocks.off & gate::SPI1 == 0 && periph.spi1.rx_dreq(),
        20 => periph.uart0.tx_dma_enabled() && periph.uart0.tx_space_available(),
        21 => periph.uart0.rx_dma_enabled() && periph.uart0.rx_available(),
        22 => periph.uart1.tx_dma_enabled() && periph.uart1.tx_space_available(),
        23 => periph.uart1.rx_dma_enabled() && periph.uart1.rx_available(),
        32 => periph.clocks.off & gate::I2C0 == 0 && periph.i2c0.tx_request(),
        33 => periph.clocks.off & gate::I2C0 == 0 && periph.i2c0.rx_request(),
        34 => periph.clocks.off & gate::I2C1 == 0 && periph.i2c1.tx_request(),
        35 => periph.clocks.off & gate::I2C1 == 0 && periph.i2c1.rx_request(),
        36 => periph.adc.dreq_asserted(),
        37 => periph.qspi.stream.dreq(),
        _ => false,
    }
}

/// Output-enabled pins see their own output; input pins see external input.
#[inline(always)]
fn gpio_pin_level_of(resolved_gpio: &GpioState) -> u32 {
    let oe = resolved_gpio.oe();
    let out = resolved_gpio.out();
    let input = resolved_gpio.input();
    (out & oe) | (input & !oe)
}

// PIO / GPIO settle helpers over explicit borrows, shared by `tick_tail`,
// the per-tick inline-PIO path and the fused core-0 loop (which holds a
// `SystemBus` over `periph` / `effects` / `profile`).

/// Step PIO0 then PIO1 if due at `current_tick`, each sampling the current
/// resolved pin level.
#[inline(always)]
fn step_due_pio_at(
    periph: &mut Peripherals,
    resolved_gpio: &GpioState,
    effects: &mut StepEffects,
    current_tick: Tick,
) {
    if periph.pio0.is_due(current_tick) {
        periph.pio0.step(
            current_tick,
            periph.peripheral_input(gpio_pin_level_of(resolved_gpio)),
        );
        effects.gpio_dirty = true;
    }
    if periph.pio1.is_due(current_tick) {
        periph.pio1.step(
            current_tick,
            periph.peripheral_input(gpio_pin_level_of(resolved_gpio)),
        );
        effects.gpio_dirty = true;
    }
}

#[inline(always)]
fn settle_gpio_with(
    periph: &mut Peripherals,
    resolved_gpio: &mut GpioState,
    effects: &mut StepEffects,
    profile: &mut ProfileCounters,
) {
    if effects.gpio_dirty {
        resolve_gpio_with(periph, resolved_gpio, profile);
        periph.sio.gpio.set_input(gpio_pin_level_of(resolved_gpio));
        periph
            .spi_bus
            .pads(&periph.io_bank0, periph.sio.gpio.input().into());
        effects.gpio_dirty = false;
    }
}

#[inline(always)]
fn gpio_sources(periph: &Peripherals) -> (u32, u32) {
    let sio_out = periph.sio.gpio.out();
    let sio_oe = periph.sio.gpio.oe();
    let pio0_out = periph.pio0.gpio_out();
    let pio0_oe = periph.pio0.gpio_oe();
    let pio1_out = periph.pio1.gpio_out();
    let pio1_oe = periph.pio1.gpio_oe();
    let pwm_mask = periph.io_bank0.func_mask(4) as u32;
    let pio0_mask = periph.io_bank0.func_mask(6) as u32;
    let pio1_mask = periph.io_bank0.func_mask(7) as u32;

    let sio_mask = periph.io_bank0.func_mask(5) as u32;
    // PWM-driven levels are observed here, not produced as edge events.
    let (pwm_out, pwm_oe) = if pwm_mask != 0 {
        periph.pwm.gpio_outputs()
    } else {
        (0, 0)
    };
    let resolved_out = (sio_out & sio_mask)
        | (pwm_out & pwm_mask)
        | (pio0_out & pio0_mask)
        | (pio1_out & pio1_mask);
    let resolved_oe =
        (sio_oe & sio_mask) | (pwm_oe & pwm_mask) | (pio0_oe & pio0_mask) | (pio1_oe & pio1_mask);
    let (out, oe) = periph.serial_outputs();
    (resolved_out | out as u32, resolved_oe | oe as u32)
}
impl Peripherals {
    /// Show the LED chains the pads at `tick`, inside an execution window.
    #[cold]
    #[inline(never)]
    fn sample_strips(&mut self, tick: Tick, pads: u32) {
        self.strips.sample(self.sys_clock.time(tick.0), pads.into());
    }
    fn write_io(&mut self, addr: u32, value: u32, kind: WriteKind, now: u64) {
        // The SDK and Embassy acknowledge stale edges before arming INTE.
        // When sampling was idle the W1C must also establish the pad baseline.
        let intr = (0x4001_40f0..0x4001_4100).contains(&addr);
        if intr && !self.io_bank0.irq_enabled() {
            let (out, oe) = gpio_sources(self);
            let (out, oe) = self.io_bank0.drive(out.into(), oe.into());
            let external = u64::from(self.sio.gpio.input());
            let pads = self.io_bank0.pads.levels(out, oe, external);
            self.io_bank0
                .sample_with_uart(pads, external, now, [&self.uart0, &self.uart1]);
        }
        // RP2040 §2.19.6.1. INTR edges are W1C. As for DMA, aliases pass the mask through.
        let effective = if intr || kind == WriteKind::Normal {
            value
        } else {
            kind.apply(self.io_bank0.read(addr), value)
        };
        self.io_bank0.write(addr, effective);
        self.sample_modem(now);
    }
    #[inline(never)]
    fn sample_modem(&mut self, now: u64) {
        let levels = self.sio.gpio.input().into();
        let time = self.sys_clock.time(now);
        self.io_bank0
            .sample_uart_inputs(time, levels, &mut self.uart0, &mut self.uart1);
    }
    fn read_io(&self, addr: u32) -> u32 {
        self.io_bank0.read_with_status(addr, || {
            let (out, oe) = gpio_sources(self);
            (out.into(), oe.into(), self.sio.gpio.input().into())
        })
    }
    fn peripheral_input(&self, pads: u32) -> u32 {
        self.io_bank0.inputs(pads.into()) as u32
    }
}
fn resolve_gpio_with(
    periph: &Peripherals,
    resolved_gpio: &mut GpioState,
    profile: &mut ProfileCounters,
) {
    resolve_sources(periph, resolved_gpio, profile, gpio_sources(periph));
}

#[inline(always)]
fn resolve_sources(
    periph: &Peripherals,
    resolved_gpio: &mut GpioState,
    profile: &mut ProfileCounters,
    (resolved_out, resolved_oe): (u32, u32),
) {
    profile.inc_gpio_resolves();
    let (resolved_out, resolved_oe) = periph
        .io_bank0
        .drive(resolved_out.into(), resolved_oe.into());
    let (resolved_out, resolved_oe) = periph.io_bank0.pads.drive(resolved_out, resolved_oe);
    let previous = gpio_pin_level_of(resolved_gpio);
    resolved_gpio.set_input(periph.io_bank0.pads.floating(previous.into()) as u32);
    resolved_gpio.set_out(resolved_out as u32);
    resolved_gpio.set_oe(resolved_oe as u32);
}

/// Inputs to GPIO resolution that cannot change during a quiet core-0 window.
#[derive(Clone, Copy)]
struct QuietGpioResolve {
    base_out: u32,
    base_oe: u32,
    pio0_mask: u32,
    pio1_mask: u32,
    input: u32,
    /// Whether a resolve already ran in this loop invocation; until then
    /// `resolved_gpio` may be stale against host pokes and must be rebuilt.
    primed: bool,
    /// Whether PIO drives a pin of an LED chain, which then takes every change.
    strips: bool,
}

impl QuietGpioResolve {
    fn new(periph: &Peripherals) -> Self {
        let input = periph.io_bank0.pads.floating(0) as u32;
        let pwm_mask = periph.io_bank0.func_mask(4) as u32;
        let pio0_mask = periph.io_bank0.func_mask(6) as u32;
        let pio1_mask = periph.io_bank0.func_mask(7) as u32;
        let (pwm_out, pwm_oe) = if pwm_mask != 0 {
            periph.pwm.gpio_outputs()
        } else {
            (0, 0)
        };
        let sio_mask = periph.io_bank0.func_mask(5) as u32;
        let spi = periph.serial_outputs();
        let strips = periph
            .strips
            .pins()
            .any(|pin| u64::from(pio0_mask | pio1_mask) >> pin & 1 != 0);
        Self {
            base_out: (periph.sio.gpio.out() & sio_mask) | (pwm_out & pwm_mask) | spi.0 as u32,
            base_oe: (periph.sio.gpio.oe() & sio_mask) | (pwm_oe & pwm_mask) | spi.1 as u32,
            pio0_mask,
            pio1_mask,
            input,
            primed: false,
            strips,
        }
    }

    #[inline(always)]
    fn sources(&self, periph: &Peripherals) -> (u32, u32) {
        let out = self.base_out
            | (periph.pio0.gpio_out() & self.pio0_mask)
            | (periph.pio1.gpio_out() & self.pio1_mask);
        let oe = self.base_oe
            | (periph.pio0.gpio_oe() & self.pio0_mask)
            | (periph.pio1.gpio_oe() & self.pio1_mask);
        (out, oe)
    }

    #[inline(always)]
    fn settle(
        &mut self,
        periph: &mut Peripherals,
        gpio: &mut GpioState,
        profile: &mut ProfileCounters,
        tick: Tick,
    ) {
        // No host code runs in this window. SIO, IO_BANK0 and PWM writes exit
        // it, and the input layers are not modified here. Only PIO outputs
        // can vary between successive resolutions.
        profile.inc_gpio_resolves();
        let (out, oe) = self.sources(periph);
        // After the first resolve here, `gpio` holds exactly this function of
        // the fixed inputs, so equal out/oe means an identical resolve.
        if self.primed && out == gpio.out() && oe == gpio.oe() {
            return;
        }
        self.primed = true;
        gpio.set_out(out);
        gpio.set_oe(oe);
        gpio.set_input(self.input);
        let pads = (out & oe) | (self.input & !oe);
        periph.sio.gpio.set_input(pads);
        if self.strips {
            periph.sample_strips(tick, pads);
        }
    }
}

#[inline(always)]
fn pio_next_due(periph: &Peripherals) -> u64 {
    periph
        .pio0
        .next_due_or_max()
        .min(periph.pio1.next_due_or_max())
}

#[derive(Clone, Copy, PartialEq)]
enum PollBlock {
    Pio0,
    Pio1,
    /// GPIO_IN or core 0's FIFO_ST.
    Sio,
    /// UARTFR.
    Uart0,
    Uart1,
}

/// A decoded pollable read: which register word and which lane of it.
#[derive(Clone, Copy, PartialEq)]
struct PollRead {
    block: PollBlock,
    offset: u32,
    shift: u32,
    mask: u32,
}

const UARTFR: u32 = 0x018;

impl PollRead {
    /// Decode a naturally aligned CPU read of `width` bytes (1, 2 or 4) at
    /// `address` of a pollable PIO status register (any alias window), of SIO
    /// GPIO_IN, of core 0's SIO FIFO_ST or of UARTFR, else `None`. The lane is extracted from the
    /// aligned word as `SystemBus::read8/16` do.
    fn decode(address: u32, width: u32) -> Option<Self> {
        if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(width) {
            return None;
        }
        let word_address = address & !3;
        let (block, offset) = if let Some(index) = SystemBus::direct_pio_index(word_address) {
            let offset = word_address & 0xFFF;
            if !PioBlock::is_poll_register(offset) {
                return None;
            }
            let block = if index == 0 {
                PollBlock::Pio0
            } else {
                PollBlock::Pio1
            };
            (block, offset)
        } else if matches!(word_address, 0xD000_0004 | 0xD000_0050) {
            (PollBlock::Sio, word_address & 0xFF)
        } else if word_address == 0x4003_4018 {
            (PollBlock::Uart0, UARTFR)
        } else if word_address == 0x4003_8018 {
            (PollBlock::Uart1, UARTFR)
        } else {
            return None;
        };
        let (shift, mask) = match width {
            4 => (0, u32::MAX),
            2 => (((address >> 1) & 1) * 16, 0xFFFF),
            _ => ((address & 3) * 8, 0xFF),
        };
        Some(Self {
            block,
            offset,
            shift,
            mask,
        })
    }

    /// The value the read returns now, without side effects. FIFO_ST
    /// cannot change inside a core-0-alone window: only MMIO writes or pops
    /// (which leave the window), the boot handshake and host APIs change it.
    /// GPIO_IN changes only with a PIO step there. It is the live level, so
    /// the callers wait until the input synchroniser has settled.
    /// UARTFR changes with an access to the UART, which leaves the window, with a pin,
    /// and on the line, where the window ends.
    // Plain `#[inline]`: `#[inline(always)]` measured within ±1% Ir/tick
    // either way (DESIGN.md §12.1), so no codegen-forcing attribute here.
    #[inline]
    fn value(&self, periph: &Peripherals) -> Option<u32> {
        let word = match self.block {
            PollBlock::Pio0 => periph.pio0.poll_peek(self.offset)?,
            PollBlock::Pio1 => periph.pio1.poll_peek(self.offset)?,
            PollBlock::Sio if self.offset == 0x004 => {
                periph.peripheral_input(periph.sio.gpio.input())
            }
            PollBlock::Sio => periph.sio.debug_read(0, 0x050),
            PollBlock::Uart0 if periph.polls_uart(gate::UART0) => periph.uart0.read(UARTFR),
            PollBlock::Uart1 if periph.polls_uart(gate::UART1) => periph.uart1.read(UARTFR),
            PollBlock::Uart0 | PollBlock::Uart1 => return None,
        };
        Some((word >> self.shift) & self.mask)
    }
}

/// The value a CPU read of `width` bytes at `address` returns when it is a
/// pollable read (see [`PollRead::decode`]), else `None`. Mirrors
/// `SystemBus::read8/16/32` -> `route_read32`, including sub-word lanes.
fn poll_value(periph: &Peripherals, address: u32, width: u32) -> Option<u32> {
    PollRead::decode(address, width)?.value(periph)
}

/// Maximum number of ordinary-memory reads a proven polling lap may contain.
const POLL_LAP_MAX_MEMORY_READS: usize = 4;

/// Fixed-capacity list of a lap's memory reads. A fast-forward attempt runs
/// on every change of the polled value, so the proof must not allocate.
#[derive(Clone, Copy, PartialEq, Eq)]
struct LapReads<T: Copy + Default + PartialEq + Eq> {
    len: usize,
    items: [T; POLL_LAP_MAX_MEMORY_READS],
}

impl<T: Copy + Default + PartialEq + Eq> LapReads<T> {
    fn new() -> Self {
        Self {
            len: 0,
            items: [T::default(); POLL_LAP_MAX_MEMORY_READS],
        }
    }

    /// Callers check `len() < POLL_LAP_MAX_MEMORY_READS` first.
    fn push(&mut self, item: T) {
        self.items[self.len] = item;
        self.len += 1;
    }
}

impl<T: Copy + Default + PartialEq + Eq> std::ops::Deref for LapReads<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.items[..self.len]
    }
}

/// Bus for the warm proof path. Allows exactly one read of a pollable PIO
/// status register or core 0's FIFO_ST plus up to
/// [`POLL_LAP_MAX_MEMORY_READS`] naturally aligned 32-bit reads of ordinary
/// memory; every other access fails. It records live values and has no replay
/// branches. Replay uses [`PollReplayBus`] instead (that path is cold).
struct PollProveBus<'a> {
    periph: &'a Peripherals,
    bus: &'a ArbitratedBus,
    /// (address, width, value) of the one pollable read.
    read: Option<(u32, u32, u32)>,
    /// Memory reads in lap order: (address, value).
    memory_reads: LapReads<(u32, u32)>,
    violation: bool,
}

impl<'a> PollProveBus<'a> {
    fn new(periph: &'a Peripherals, bus: &'a ArbitratedBus) -> Self {
        Self {
            periph,
            bus,
            read: None,
            memory_reads: LapReads::new(),
            violation: false,
        }
    }

    fn poll_read(&mut self, address: u32, width: u32) -> Result<u32, BusError> {
        if self.read.is_none()
            && let Some(value) = poll_value(self.periph, address, width)
        {
            self.read = Some((address, width, value));
            return Ok(value);
        }
        self.violation = true;
        Err(BusError::Unmapped { address })
    }

    fn memory_read(&mut self, address: u32) -> Result<u32, BusError> {
        if address.is_multiple_of(4)
            && self.memory_reads.len() < POLL_LAP_MAX_MEMORY_READS
            && let Some(value) = self.bus.peek_read32(address)
        {
            self.memory_reads.push((address, value));
            return Ok(value);
        }
        self.violation = true;
        Err(BusError::Unmapped { address })
    }
}

/// Bus for the cold materialisation path only. Forces the pollable read to
/// the value proved at the lap entry and consumes the recorded memory values
/// in lap order; there are no live peripheral or memory reads here.
struct PollReplayBus<'a> {
    lap: &'a PollLap,
    replay_index: usize,
    violation: bool,
}

impl<'a> PollReplayBus<'a> {
    fn new(lap: &'a PollLap) -> Self {
        Self {
            lap,
            replay_index: 0,
            violation: false,
        }
    }

    fn poll_read(&mut self, address: u32, width: u32) -> Result<u32, BusError> {
        if address == self.lap.addr && width == self.lap.width {
            Ok(self.lap.value)
        } else {
            self.violation = true;
            Err(BusError::Unmapped { address })
        }
    }

    fn memory_read(&mut self, address: u32) -> Result<u32, BusError> {
        if let Some(&(_, _, value)) = self.lap.memory_reads.get(self.replay_index) {
            self.replay_index += 1;
            return Ok(value);
        }
        self.violation = true;
        Err(BusError::Unmapped { address })
    }
}

macro_rules! impl_poll_probe_bus {
    ($ty:ident) => {
        impl BusAccessor<MasterId> for $ty<'_> {
            fn read8(&mut self, _ctx: &MasterId, address: u32) -> Result<u8, BusError> {
                self.poll_read(address, 1).map(|value| value as u8)
            }

            fn read16(&mut self, _ctx: &MasterId, address: u32) -> Result<u16, BusError> {
                self.poll_read(address, 2).map(|value| value as u16)
            }

            fn read32(&mut self, _ctx: &MasterId, address: u32) -> Result<u32, BusError> {
                if SystemBus::is_memory_candidate(address) {
                    self.memory_read(address)
                } else {
                    self.poll_read(address, 4)
                }
            }

            fn read_sysreg32(&mut self, _ctx: &MasterId, address: u32) -> Result<u32, BusError> {
                self.violation = true;
                Err(BusError::Unmapped { address })
            }

            fn write8(
                &mut self,
                _ctx: &MasterId,
                address: u32,
                _value: u8,
            ) -> Result<(), BusError> {
                self.violation = true;
                Err(BusError::Unmapped { address })
            }

            fn write16(
                &mut self,
                _ctx: &MasterId,
                address: u32,
                _value: u16,
            ) -> Result<(), BusError> {
                self.violation = true;
                Err(BusError::Unmapped { address })
            }

            fn write32(
                &mut self,
                _ctx: &MasterId,
                address: u32,
                _value: u32,
            ) -> Result<(), BusError> {
                self.violation = true;
                Err(BusError::Unmapped { address })
            }

            fn probe(
                &self,
                _ctx: &MasterId,
                address: u32,
                _width: AccessWidth,
                _kind: BusAccessKind,
            ) -> Result<(), BusError> {
                Err(BusError::Unmapped { address })
            }

            fn probe_words(
                &self,
                _ctx: &MasterId,
                address: u32,
                _count: u32,
                _kind: BusAccessKind,
            ) -> Result<(), BusError> {
                Err(BusError::Unmapped { address })
            }

            fn fetch16(&mut self, _ctx: &MasterId, address: u32) -> Result<u16, BusError> {
                self.violation = true;
                Err(BusError::Unmapped { address })
            }

            fn read_exclusive(
                &mut self,
                _ctx: &MasterId,
                address: u32,
                _width: AccessWidth,
            ) -> Result<u32, BusError> {
                self.violation = true;
                Err(BusError::Unmapped { address })
            }

            fn write_exclusive(
                &mut self,
                _ctx: &MasterId,
                address: u32,
                _width: AccessWidth,
                _value: u32,
            ) -> Result<bool, BusError> {
                self.violation = true;
                Err(BusError::Unmapped { address })
            }
        }
    };
}

impl_poll_probe_bus!(PollProveBus);
impl_poll_probe_bus!(PollReplayBus);

/// Bus for one simulated TIMER busy-wait lap. Allows naturally aligned
/// 32-bit ordinary-memory reads (up to [`POLL_LAP_MAX_MEMORY_READS`]) and
/// reads of the four TIMER time registers (up to the same cap), with the
/// TIMELR latch carried in `latch`. Without PIO steps in the window it also allows
/// pollable reads, which keep their value then. Every other access is a violation. No
/// writes, fetches, probes or sysreg accesses are allowed: the lap being
/// proven must contain none of them.
struct TimerLapBus<'a> {
    timer: &'a Timer,
    /// Where pollable reads go.
    constant: Option<&'a Peripherals>,
    bus: &'a ArbitratedBus,
    /// Tick of the instruction currently executing.
    tick: Tick,
    latch: u32,
    /// The last value of the counter. Laps follow each other, so it serves until it ends.
    span: &'a mut TimeSpan,
    /// Phases at which TIMER time registers were read, in lap order.
    timer_phases: LapReads<u64>,
    /// Number of ordinary-memory and pollable reads so far.
    memory_reads: usize,
    /// Phase of the instruction currently executing.
    phase: u64,
    violation: bool,
}

impl TimerLapBus<'_> {
    fn fail<T>(&mut self, address: u32) -> Result<T, BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }
}

impl BusAccessor<MasterId> for TimerLapBus<'_> {
    fn read8(&mut self, _ctx: &MasterId, address: u32) -> Result<u8, BusError> {
        self.fail(address)
    }

    fn read16(&mut self, _ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        self.fail(address)
    }

    fn read32(&mut self, _ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        if SystemBus::is_memory_candidate(address) {
            if address.is_multiple_of(4)
                && self.memory_reads < POLL_LAP_MAX_MEMORY_READS
                && let Some(value) = self.bus.peek_read32(address)
            {
                self.memory_reads += 1;
                return Ok(value);
            }
            return self.fail(address);
        }
        let offset = address & 0xfff;
        if address & !0x3fff == 0x4005_4000
            && matches!(offset, 0x08 | 0x0C | 0x24 | 0x28)
            && self.timer_phases.len() < POLL_LAP_MAX_MEMORY_READS
        {
            if !self.span.contains(self.tick.0) {
                *self.span = self.timer.span(self.tick);
            }
            let Some(value) = self.span.read(offset, &mut self.latch) else {
                return self.fail(address);
            };
            self.timer_phases.push(self.phase);
            return Ok(value);
        }
        if self.memory_reads < POLL_LAP_MAX_MEMORY_READS
            && let Some(periph) = self.constant
            && let Some(value) = poll_value(periph, address, 4)
        {
            self.memory_reads += 1;
            return Ok(value);
        }
        self.fail(address)
    }

    fn read_sysreg32(&mut self, _ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        self.fail(address)
    }

    fn write8(&mut self, _ctx: &MasterId, address: u32, _value: u8) -> Result<(), BusError> {
        self.fail(address)
    }

    fn write16(&mut self, _ctx: &MasterId, address: u32, _value: u16) -> Result<(), BusError> {
        self.fail(address)
    }

    fn write32(&mut self, _ctx: &MasterId, address: u32, _value: u32) -> Result<(), BusError> {
        self.fail(address)
    }

    fn probe(
        &self,
        _ctx: &MasterId,
        address: u32,
        _width: AccessWidth,
        _kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Err(BusError::Unmapped { address })
    }

    fn probe_words(
        &self,
        _ctx: &MasterId,
        address: u32,
        _count: u32,
        _kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Err(BusError::Unmapped { address })
    }

    fn fetch16(&mut self, _ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        self.fail(address)
    }

    fn read_exclusive(
        &mut self,
        _ctx: &MasterId,
        address: u32,
        _width: AccessWidth,
    ) -> Result<u32, BusError> {
        self.fail(address)
    }

    fn write_exclusive(
        &mut self,
        _ctx: &MasterId,
        address: u32,
        _width: AccessWidth,
        _value: u32,
    ) -> Result<bool, BusError> {
        self.fail(address)
    }
}

/// One simulated TIMER busy-wait lap.
struct TimerLap {
    /// CPU state after the lap.
    exit: CpuState,
    /// TIMELR latch after the lap.
    latch: u32,
    /// Instructions (ticks) per lap.
    period: u64,
    /// Bus reads in the lap: TIMER time reads plus ordinary-memory reads.
    reads: u64,
    /// Phases of the TIMER time reads (only the first `timer_reads` entries).
    timer_phases: [u64; POLL_LAP_MAX_MEMORY_READS],
    timer_reads: usize,
}

/// Simulate one lap from `state` for real against a [`TimerLapBus`]. The lap
/// must return to `state.pc` with at least one TIMER time read, and contain no
/// write, fetch, probe, sub-word or MMIO access other than those of the bus, no SEV/WFE and no
/// exception return. A decode-cache miss or running past [`POLL_LAP_MAX`]
/// fails: the real loop must be executing the same cached instructions.
fn simulate_timer_lap(
    state: &CpuState,
    latch: u32,
    start: u64,
    cache: &DecodeCache,
    timer: &Timer,
    constant: Option<&Peripherals>,
    span: &mut TimeSpan,
    bus: &ArbitratedBus,
) -> Option<TimerLap> {
    let mut sim = state.clone();
    let mut lapbus = TimerLapBus {
        timer,
        constant,
        span,
        bus,
        tick: Tick(start),
        latch,
        timer_phases: LapReads::new(),
        memory_reads: 0,
        phase: 0,
        violation: false,
    };
    for phase in 0..POLL_LAP_MAX {
        let (insn, width) = cache.lookup(sim.pc)?;
        lapbus.tick = Tick(start + phase as u64);
        lapbus.phase = phase as u64;
        let result = execute::execute_decoded(&mut sim, &mut lapbus, &MasterId::Cpu0, insn, width);
        if result.is_err() || lapbus.violation || sim.requests != 0 {
            return None;
        }
        if sim.pc == state.pc {
            let timer_reads = lapbus.timer_phases.len();
            if timer_reads == 0 {
                return None;
            }
            let mut timer_phases = [0u64; POLL_LAP_MAX_MEMORY_READS];
            timer_phases[..timer_reads].copy_from_slice(&lapbus.timer_phases);
            return Some(TimerLap {
                exit: sim,
                latch: lapbus.latch,
                period: (phase + 1) as u64,
                reads: timer_reads as u64 + lapbus.memory_reads as u64,
                timer_phases,
                timer_reads,
            });
        }
    }
    None
}

/// Maximum instructions in a provable polling lap.
const POLL_LAP_MAX: usize = 16;

/// A proven polling lap entered at CPU state `entry` (see `prove_poll_lap`).
/// PartialEq is used by the debug cross-check when a cached lap is reused.
#[derive(PartialEq)]
struct PollLap {
    read: PollRead,
    /// Ticks (= instructions) per lap.
    period: u64,
    /// Ticks from lap entry to the tick that executes the pollable read.
    read_offset: u64,
    /// The pollable read: address, width (bytes), value it returned.
    addr: u32,
    width: u32,
    value: u32,
    /// Ordinary-memory reads in lap order: (phase, address, value).
    memory_reads: LapReads<(u64, u32, u32)>,
    /// CPU state just before the pollable read instruction executes.
    pre_read: CpuState,
    /// PCs of the `period` instructions executed by one lap, in order. A
    /// cached lap is reusable only while all of these still hit in the decode
    /// cache (a miss would fetch and change the bus-read count).
    pcs: [u32; POLL_LAP_MAX],
}

impl PollLap {
    /// Total bus reads executed in one lap: the pollable read plus the
    /// ordinary-memory reads.
    fn reads_per_lap(&self) -> u64 {
        1 + self.memory_reads.len() as u64
    }

    /// Bus reads executed in the first `phases` instructions of a lap.
    fn reads_before(&self, phases: u64) -> u64 {
        u64::from(phases > self.read_offset)
            + self
                .memory_reads
                .iter()
                .filter(|&&(phase, _, _)| phase < phases)
                .count() as u64
    }

    /// Bus reads executed in `ticks` from a lap entry.
    fn counted_reads(&self, ticks: u64) -> u64 {
        (ticks / self.period) * self.reads_per_lap() + self.reads_before(ticks % self.period)
    }
}

/// Prove that starting from `cpu` the instructions return to `cpu.pc` with
/// an identical `CpuState` after at most `POLL_LAP_MAX` instructions,
/// touching only one pollable status read (PIO or core 0's FIFO_ST), up to
/// [`POLL_LAP_MAX_MEMORY_READS`] aligned 32-bit ordinary-memory reads, and
/// no writes. Runs on a clone; `cpu` is not modified. Instructions come only
/// from `cache` (a miss fails: the real loop must hit and so does not fetch).
fn prove_poll_lap(
    cpu: &CpuState,
    cache: &DecodeCache,
    periph: &Peripherals,
    bus: &ArbitratedBus,
) -> Option<PollLap> {
    let mut sim = cpu.clone();
    let mut probe = PollProveBus::new(periph, bus);
    let mut pre_read = None;
    let mut read_offset = 0;
    let mut memory_reads = LapReads::new();
    let mut pcs = [0u32; POLL_LAP_MAX];
    for phase in 0..POLL_LAP_MAX {
        let (insn, width) = cache.lookup(sim.pc)?;
        pcs[phase] = sim.pc;
        let before = sim.clone();
        let had_read = probe.read.is_some();
        let seen_memory = probe.memory_reads.len();
        let result = execute::execute_decoded(&mut sim, &mut probe, &MasterId::Cpu0, insn, width);
        if result.is_err() || probe.violation || sim.requests != 0 {
            return None;
        }
        for &(address, value) in &probe.memory_reads[seen_memory..] {
            memory_reads.push((phase as u64, address, value));
        }
        if !had_read && probe.read.is_some() {
            pre_read = Some(before);
            read_offset = phase as u64;
        }
        if sim.pc == cpu.pc {
            let (addr, width, value) = probe.read?;
            return (sim == *cpu).then_some(PollLap {
                read: PollRead::decode(addr, width)?,
                period: (phase + 1) as u64,
                read_offset,
                addr,
                width,
                value,
                memory_reads,
                pre_read: pre_read?,
                pcs,
            });
        }
    }
    None
}

/// Materialise the CPU state at the start of a tick `steps` instructions after
/// a proven lap entry. Re-runs that prefix of the lap from the entry state on
/// [`PollReplayBus`], forcing the pollable read to `lap.value` and each memory
/// read to the value proved at the lap entry. The lap was proved by executing
/// exactly these instructions with exactly these values, so replay is
/// infallible. `steps < period`.
#[cold]
#[inline(never)]
fn materialize_lap_state(
    entry: &CpuState,
    cache: &DecodeCache,
    lap: &PollLap,
    steps: u64,
) -> CpuState {
    debug_assert!(steps < lap.period);
    let mut cpu = entry.clone();
    let mut probe = PollReplayBus::new(lap);
    for _ in 0..steps {
        let (insn, width) = cache
            .lookup(cpu.pc)
            .expect("fast-forward lap instruction must stay decoded");
        execute::execute_decoded(&mut cpu, &mut probe, &MasterId::Cpu0, insn, width)
            .expect("fast-forward lap instruction must replay");
        assert!(
            !probe.violation && cpu.requests == 0,
            "fast-forward lap must replay without side effects"
        );
    }
    debug_assert_eq!(
        probe.replay_index,
        lap.memory_reads
            .iter()
            .filter(|&&(phase, _, _)| phase < steps)
            .count(),
        "fast-forward lap replay must consume exactly the memory reads in the prefix"
    );
    cpu
}

/// A successfully proven lap together with the CPU state it was proved from.
/// The proof is a deterministic function of that state, the decoded
/// instructions at the lap's PCs, and the values of its reads; when all of
/// those are unchanged the lap can be reused without re-proving.
struct CachedLap {
    entry: CpuState,
    lap: PollLap,
}

impl CachedLap {
    fn matches(
        &self,
        cpu: &CpuState,
        cache: &DecodeCache,
        periph: &Peripherals,
        bus: &ArbitratedBus,
    ) -> bool {
        *cpu == self.entry
            && self.lap.pcs[..self.lap.period as usize]
                .iter()
                .all(|&pc| cache.lookup(pc).is_some())
            && self.lap.read.value(periph) == Some(self.lap.value)
            && self
                .lap
                .memory_reads
                .iter()
                .all(|&(_, addr, value)| bus.peek_read32(addr) == Some(value))
    }
}

/// The last proven lap plus a diagnostic count of reuses (performance only;
/// neither affects the `step_one` equivalence).
#[derive(Default)]
struct PollLapCache {
    lap: Option<CachedLap>,
    hits: u64,
}

/// Return the lap for a fast-forward attempt, reusing the cached one when the
/// proof inputs are provably unchanged. `hits` counts reuses for diagnostics.
/// The returned lap is borrowed, so the hot fast-forward loops never copy it.
#[cold]
#[inline(never)]
fn lap_for_attempt<'a>(
    cpu: &CpuState,
    cache: &DecodeCache,
    periph: &Peripherals,
    bus: &ArbitratedBus,
    slot: &'a mut PollLapCache,
) -> Option<&'a PollLap> {
    let hit = slot
        .lap
        .as_ref()
        .is_some_and(|cached| cached.matches(cpu, cache, periph, bus));
    if hit {
        slot.hits += 1;
        #[cfg(debug_assertions)]
        {
            let fresh = prove_poll_lap(cpu, cache, periph, bus);
            let cached = slot.lap.as_ref().unwrap();
            debug_assert!(
                fresh.as_ref() == Some(&cached.lap),
                "cached polling lap must equal a fresh proof"
            );
        }
        return slot.lap.as_ref().map(|cached| &cached.lap);
    }
    let lap = prove_poll_lap(cpu, cache, periph, bus)?;
    slot.lap = Some(CachedLap {
        entry: cpu.clone(),
        lap,
    });
    Some(&slot.lap.as_ref().unwrap().lap)
}

/// PIO0 then PIO1 if due at `tick`, then the quiet GPIO resolve: the PIO slot
/// of a fused-loop tick, written out the same way in `run_single_quiet` (kept
/// inline there; sharing this helper changed that loop's codegen).
#[inline(always)]
fn step_quiet_pio(
    periph: &mut Peripherals,
    resolved_gpio: &mut GpioState,
    quiet_gpio: &mut QuietGpioResolve,
    profile: &mut ProfileCounters,
    tick: Tick,
) {
    if periph.pio0.next_due_or_max() == tick.0 {
        periph.pio0.step(tick, gpio_pin_level_of(resolved_gpio));
    }
    if periph.pio1.next_due_or_max() == tick.0 {
        periph.pio1.step(tick, gpio_pin_level_of(resolved_gpio));
    }
    quiet_gpio.settle(periph, resolved_gpio, profile, tick);
}

fn count_quiet_cpu_ticks(bus: &mut QuietBus<'_>, skipped: u64) {
    bus.profile.add_total_steps(skipped);
    bus.profile.add_cpu_steps(skipped);
    bus.profile.add_irq_checks(skipped);
    if bus.periph.timer.has_armed_alarms() {
        bus.profile.add_timer_settles(skipped);
    }
}

/// `window_with` excludes pending interrupts and stops before each event
/// deadline. Inline PIO without DMA also excludes routed PIO IRQs. With core 1
/// asleep or stopped, nothing can disturb the cached self-branch before end.
#[inline(never)]
fn idle_spin_fast_forward(
    bus: &mut QuietBus<'_>,
    gpio: &mut GpioState,
    mut quiet: QuietGpioResolve,
    mut next_pio: u64,
    tick: Tick,
    end: Tick,
) {
    // Cache hits and the branch itself perform no bus accesses. The first
    // tick already reset bank ownership, which PIO cannot change.
    count_quiet_cpu_ticks(bus, end.0 - tick.0);
    let p = &mut *bus.periph;
    while next_pio < end.0 {
        // Only after a settle are the levels outside the active FUNCSEL
        // mask known to include all fixed sources and external inputs.
        if quiet.primed && !quiet.strips {
            let single = match (
                p.pio0.next_due_or_max() < end.0,
                p.pio1.next_due_or_max() < end.0,
            ) {
                (true, false) => Some((&mut p.pio0, quiet.pio0_mask)),
                (false, true) => Some((&mut p.pio1, quiet.pio1_mask)),
                _ => None,
            };
            if let Some((block, mask)) = single {
                let fixed = gpio_pin_level_of(gpio) & !mask;
                let input = gpio.input();
                let cycles = block.run_fast_until(Tick(end.0 - 1), |out, oe| {
                    fixed | (((out & oe) | (input & !oe)) & mask)
                });
                if cycles != 0 {
                    bus.profile.add_gpio_resolves(cycles - 1);
                    // Only an LED chain looks at the time, and none observes this run.
                    quiet.settle(p, gpio, bus.profile, Tick(next_pio));
                    next_pio = pio_next_due(p);
                    if next_pio >= end.0 {
                        break;
                    }
                }
            }
        }
        step_quiet_pio(p, gpio, &mut quiet, bus.profile, Tick(next_pio));
        next_pio = pio_next_due(p);
    }
}

/// Negative cache for polling fast-forward attempts (performance only).
#[derive(Default, Clone, Copy)]
struct PollFfBackoff {
    pc: u32,
    skip: u32,
    backoff: u32,
}

/// Minimum window ticks left for a fast-forward attempt.
const POLL_FF_MIN_TICKS: u64 = 16;

/// Try to fast-forward core 0 over a proven polling lap (DESIGN.md §12.1),
/// reading a PIO status register or core 0's FIFO_ST, in a window without
/// inline DMA. This is the original loop, unchanged by the DMA case.
/// Called at a tick boundary of the fused loop (`tick` not yet run, PIO
/// stepped for every tick before it). On success the CPU is left in
/// `lap.pre_read` at the tick of a read that has not executed yet, so the
/// next real instruction is that read. Returns the new tick, PIO deadline
/// and GPIO-resolve state, or `None` when nothing changed. `tick`, `next_pio`
/// and `quiet_gpio` are passed by value so the fused loop keeps them out of
/// memory (passing them by reference cost pio_blink about 10 Ir/tick).
#[cold]
#[inline(never)]
fn poll_fast_forward_plain(
    cpu: &mut CpuState,
    cache: &DecodeCache,
    bus: &mut QuietBus<'_>,
    resolved_gpio: &mut GpioState,
    mut quiet_gpio: QuietGpioResolve,
    next_pio: u64,
    tick: Tick,
    end: Tick,
    backoff: &mut PollFfBackoff,
    lap_cache: &mut PollLapCache,
) -> Option<(Tick, u64, QuietGpioResolve)> {
    // The active-DMA check is defence in depth: the inline-DMA call site
    // never calls this helper, and DMA could change the polled FIFO anyway.
    if bus.dma.has_active_channels() {
        return None;
    }
    if !bus.periph.syscfg.inputs.settled(tick.0) {
        return None;
    }
    if cpu.pc == backoff.pc && backoff.skip > 0 {
        backoff.skip -= 1;
        return None;
    }
    let Some(lap) = lap_for_attempt(cpu, cache, &*bus.periph, &*bus.bus, lap_cache) else {
        if backoff.pc == cpu.pc {
            backoff.backoff = (backoff.backoff * 2).clamp(1, 64);
        } else {
            backoff.pc = cpu.pc;
            backoff.backoff = 1;
        }
        backoff.skip = backoff.backoff;
        return None;
    };
    backoff.pc = u32::MAX;

    let h = tick.0;
    let mut t = h + lap.read_offset;
    if t + lap.period > end.0 {
        return None;
    }
    let mut next_pio = next_pio;
    let mut cur = h;
    // Decoded once: the loop below re-reads the value after every PIO event.
    let read = lap.read;
    loop {
        while next_pio < t {
            debug_assert!(next_pio >= cur);
            step_quiet_pio(
                bus.periph,
                resolved_gpio,
                &mut quiet_gpio,
                bus.profile,
                Tick(next_pio),
            );
            next_pio = pio_next_due(bus.periph);
        }
        cur = t;
        if read.value(bus.periph) != Some(lap.value) {
            break;
        }
        if t + lap.period > end.0 {
            break;
        }
        // The read at t returns lap.value, so the lap ends in the entry state
        // and the next read is one period later. Every read at a tick up to
        // `next_pio` runs before the next PIO step and returns the same value,
        // so skip those laps at once; the read after them is checked above.
        // `t + period <= end` makes `by_end` at least 1. Without PIO in the
        // window `next_pio` is `u64::MAX`: saturating ops keep the count finite.
        let by_pio = (next_pio.saturating_sub(t) / lap.period).saturating_add(1);
        let by_end = (end.0 - t) / lap.period;
        let laps = by_pio.min(by_end);
        t += laps * lap.period;
    }
    let skipped = cur - h;
    if skipped == 0 {
        debug_assert_eq!(next_pio, pio_next_due(bus.periph));
        return None;
    }
    // No DMA runs in this window, so every recorded memory word is still the
    // value proved at the lap entry (only writes can change ordinary memory).
    debug_assert!(
        lap.memory_reads
            .iter()
            .all(|&(_, addr, value)| bus.bus.peek_read32(addr) == Some(value))
    );
    let reads = lap.counted_reads(skipped);
    *cpu = lap.pre_read.clone();
    count_quiet_cpu_ticks(bus, skipped);
    bus.profile.add_bus_reads(reads);
    bus.bus.reset_banks();
    Some((Tick(cur), next_pio, quiet_gpio))
}

/// Consecutive non-fixed-point laps after which [`timer_fast_forward`] stops
/// simulating (performance only; see there).
const TIMER_LAP_MAX_UNFIXED: u32 = 4;

/// Fast-forward a proven TIMER busy-wait lap. Unlike [`poll_fast_forward_plain`]
/// the lap is not necessarily a fixed point across its read values: the
/// microsecond counter changes every [`crate::timer::TICKS_PER_US`] ticks.
/// Each lap is simulated concretely, and when a lap's exit state (and TIMELR
/// latch) equals its entry state the following identical laps are counted in
/// bulk until the earliest read would cross a microsecond boundary. This is
/// the same contract as the plain path: called at a tick boundary (`tick` not
/// executed yet, PIO stepped for every tick before it), returns the new tick,
/// PIO deadline and GPIO-resolve state (no DMA slot: never called in an
/// inline-DMA window), or `None` when nothing was skipped.
/// A failed attempt leaves CPU, latch, PIO and profile untouched.
#[cold]
#[inline(never)]
fn timer_fast_forward(
    cpu: &mut CpuState,
    cache: &DecodeCache,
    bus: &mut QuietBus<'_>,
    resolved_gpio: &mut GpioState,
    mut quiet_gpio: QuietGpioResolve,
    mut next_pio: u64,
    tick: Tick,
    end: Tick,
    backoff: &mut PollFfBackoff,
) -> Option<PollFfStop> {
    // The dispatch hint belongs to the instruction that just ran.
    bus.effects.poll_timer = false;
    // Same defence in depth as the plain path: the dispatch never calls this
    // in an inline-DMA window (DMA could rewrite ordinary memory).
    if bus.dma.has_active_channels() {
        return None;
    }
    if cpu.pc == backoff.pc && backoff.skip > 0 {
        backoff.skip -= 1;
        return None;
    }
    let h = tick.0;
    let mut t = h;
    let mut state = cpu.clone();
    let mut latch = bus.periph.timer.latched_high();
    let mut reads = 0u64;
    let mut first_failed = false;
    // Consecutive committed laps that were not fixed points. A busy-wait has
    // one or two per microsecond (the lap whose read value changed); a loop
    // whose state keeps changing (e.g. one that also counts laps) gains
    // nothing from lap-by-lap simulation, so stop and back off instead.
    let mut unfixed = 0u32;
    let mut diverged = false;
    let mut span = TimeSpan::default();
    let still = next_pio == u64::MAX && bus.periph.syscfg.inputs.settled(h);
    loop {
        let timer = &bus.periph.timer;
        let constant = still.then_some(&*bus.periph);
        let lap = simulate_timer_lap(
            &state, latch, t, cache, timer, constant, &mut span, &*bus.bus,
        );
        let Some(lap) = lap else {
            // Only a simulation failure (not the window bound) feeds backoff.
            if t == h {
                first_failed = true;
            }
            break;
        };
        if lap.period > end.0 - t {
            break;
        }
        let lap_start = t;
        t += lap.period;
        reads = reads.saturating_add(lap.reads);
        if lap.exit == state && lap.latch == latch {
            // The following laps start in this same state, one period apart,
            // and read the same values as long as each TIMER read stays in
            // its simulated microsecond. `n` is how many more whole laps fit
            // before the earliest such boundary or the window end.
            let period = lap.period;
            let mut n = (end.0 - t) / period;
            for &offset in &lap.timer_phases[..lap.timer_reads] {
                let read_tick = t.saturating_add(offset);
                let first = lap_start.saturating_add(offset);
                let boundary = if span.contains(first) {
                    span.until()
                } else {
                    timer.span(Tick(first)).until()
                };
                if boundary <= read_tick {
                    n = 0;
                    break;
                }
                let need = (boundary - read_tick).div_ceil(period);
                if need < n {
                    n = need;
                }
            }
            t = t.saturating_add(n.saturating_mul(period));
            reads = reads.saturating_add(n.saturating_mul(lap.reads));
            unfixed = 0;
        } else {
            unfixed += 1;
        }
        state = lap.exit;
        latch = lap.latch;
        if unfixed >= TIMER_LAP_MAX_UNFIXED {
            diverged = true;
            break;
        }
    }
    if t == h || diverged {
        // Performance only: the laps committed so far are exact either way.
        if first_failed || diverged {
            if backoff.pc == cpu.pc {
                backoff.backoff = (backoff.backoff * 2).clamp(1, 64);
            } else {
                backoff.pc = cpu.pc;
                backoff.backoff = 1;
            }
            backoff.skip = backoff.backoff;
        }
        if t == h {
            return None;
        }
    } else {
        backoff.pc = u32::MAX;
    }
    // The lap touches no PIO / SIO / GPIO, so PIO evolution is independent of
    // the skipped CPU instructions. An event at `t` belongs to the resumed
    // tick, so only events strictly before it run here.
    while next_pio < t {
        step_quiet_pio(
            bus.periph,
            resolved_gpio,
            &mut quiet_gpio,
            bus.profile,
            Tick(next_pio),
        );
        next_pio = pio_next_due(bus.periph);
    }
    let skipped = t - h;
    *cpu = state;
    bus.periph.timer.set_latched_high(latch);
    bus.profile.add_total_steps(skipped);
    bus.profile.add_cpu_steps(skipped);
    bus.profile.add_irq_checks(skipped);
    if bus.periph.timer.has_armed_alarms() {
        bus.profile.add_timer_settles(skipped);
    }
    bus.profile.add_bus_reads(reads);
    bus.bus.reset_banks();
    Some(PollFfStop {
        tick: Tick(t),
        next_pio,
        batch_dma_next: u64::MAX,
        quiet_gpio,
        code_dirty: false,
    })
}

/// How an inline-DMA event tick ended in the fast-forward.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FfEventKind {
    /// The tick was processed; continue fast-forwarding.
    Ok,
    /// `step_dma_with` escaped before mutating anything: stop at this
    /// tick with none of its events processed and let the real loop replay it.
    Escape,
    /// A transfer dirtied cached code. The tick was fully processed; stop at
    /// the next tick and let the caller leave the window as the loop does.
    CodeDirty,
}

struct FfEventOutcome {
    kind: FfEventKind,
    next_pio: u64,
    batch_dma_next: u64,
    /// A transfer may have written ordinary memory, so recorded memory reads
    /// must be re-checked before skipping further ticks.
    transferred: bool,
}

/// Process one event tick of an inline-DMA fast-forward exactly as the fused
/// loop would: DMA slot, PIO0, PIO1, GPIO settle, rearm, next event, in that
/// order. `batch_dma_next` is taken and returned by value so it stays out of
/// memory in the hot loop. The bank tracker is fresh before the DMA slot (as
/// in the loop) and reset again at the end of the tick.
#[cold]
#[inline(never)]
fn ff_event_tick(
    bus: &mut QuietBus<'_>,
    resolved_gpio: &mut GpioState,
    quiet_gpio: &mut QuietGpioResolve,
    mut batch_dma_next: u64,
    tick: u64,
) -> FfEventOutcome {
    bus.bus.reset_banks();
    let mut transferred = false;
    if batch_dma_next == tick {
        let outcome = step_dma_with(
            bus.bus,
            bus.periph,
            bus.dma,
            bus.effects,
            bus.profile,
            Tick(tick),
        );
        if outcome.escape {
            return FfEventOutcome {
                kind: FfEventKind::Escape,
                next_pio: tick,
                batch_dma_next,
                transferred: false,
            };
        }
        transferred = outcome.transferred;
        batch_dma_next = if outcome.transferred || outcome.stalled {
            tick + 1
        } else {
            u64::MAX
        };
    }
    let pio_due = pio_next_due(bus.periph) == tick;
    if pio_due {
        if bus.periph.pio0.next_due_or_max() == tick {
            bus.periph
                .pio0
                .step(Tick(tick), gpio_pin_level_of(resolved_gpio));
        }
        if bus.periph.pio1.next_due_or_max() == tick {
            bus.periph
                .pio1
                .step(Tick(tick), gpio_pin_level_of(resolved_gpio));
        }
        quiet_gpio.settle(bus.periph, resolved_gpio, bus.profile, Tick(tick));
    }
    if pio_due && batch_dma_next == u64::MAX && bus.dma.has_active_channels() {
        batch_dma_next = tick + 1;
    }
    let next_pio = pio_next_due(bus.periph).min(batch_dma_next);
    bus.bus.reset_banks();
    FfEventOutcome {
        kind: if bus.bus.is_code_dirty() {
            FfEventKind::CodeDirty
        } else {
            FfEventKind::Ok
        },
        next_pio,
        batch_dma_next,
        transferred,
    }
}

/// State returned by a successful fast-forward. The caller resumes at `tick`
/// with `cpu`, `next_pio`, `batch_dma_next` and `quiet_gpio`. `code_dirty`
/// tells an inline-DMA caller to leave the window just as the ordinary loop
/// does at the end of a tick that dirtied cached code.
struct PollFfStop {
    tick: Tick,
    next_pio: u64,
    batch_dma_next: u64,
    quiet_gpio: QuietGpioResolve,
    code_dirty: bool,
}

/// Fast-forward a proven polling lap in an inline-DMA window. Events (DMA
/// slots and PIO steps) are replayed in order; a DMA transfer can change the
/// polled value or a recorded memory word, so those values are re-checked
/// after every event. The stop can be an arbitrary tick: when an event changes
/// a value, dirties code or escapes, the CPU state at the stop tick is
/// materialised lazily by replaying the corresponding prefix of the lap with
/// the values proved at the lap entry.
#[cold]
#[inline(never)]
fn poll_fast_forward_dma(
    cpu: &mut CpuState,
    cache: &DecodeCache,
    bus: &mut QuietBus<'_>,
    resolved_gpio: &mut GpioState,
    mut quiet_gpio: QuietGpioResolve,
    mut next_pio: u64,
    mut batch_dma_next: u64,
    tick: Tick,
    end: Tick,
    backoff: &mut PollFfBackoff,
    lap_cache: &mut PollLapCache,
) -> Option<PollFfStop> {
    if !bus.periph.syscfg.inputs.settled(tick.0) {
        return None;
    }
    if cpu.pc == backoff.pc && backoff.skip > 0 {
        backoff.skip -= 1;
        return None;
    }
    let Some(lap) = lap_for_attempt(cpu, cache, &*bus.periph, &*bus.bus, lap_cache) else {
        if backoff.pc == cpu.pc {
            backoff.backoff = (backoff.backoff * 2).clamp(1, 64);
        } else {
            backoff.pc = cpu.pc;
            backoff.backoff = 1;
        }
        backoff.skip = backoff.backoff;
        return None;
    };
    backoff.pc = u32::MAX;
    let read = lap.read;
    let h = tick.0;
    let first_read = h + lap.read_offset;
    // Invariant for the loop below: `t + period <= end`, hence `t < end`.
    if first_read + lap.period > end.0 {
        return None;
    }

    let mut t = first_read;
    let mut e = next_pio;
    let mut stop: Option<(u64, CpuState, bool)> = None;
    // The three polled-value checks below overlap: the pre-event check at the
    // read offset, the recheck after each event, and the check at the read tick
    // itself. Removing any single one still stops at the same tick because one
    // of the others catches the change, so no single check is pinned by a test.
    // Keep all three: each stop point stays local and obvious at its event.
    loop {
        // Events strictly before the next read tick run first: the read at
        // tick e executes before e's own DMA/PIO events.
        while e < t {
            let k_e = (e - h) % lap.period;
            if k_e == lap.read_offset && read.value(bus.periph) != Some(lap.value) {
                stop = Some((e, materialize_lap_state(cpu, cache, lap, k_e), false));
                break;
            }
            let processed = e;
            let outcome = ff_event_tick(
                bus,
                resolved_gpio,
                &mut quiet_gpio,
                batch_dma_next,
                processed,
            );
            if outcome.kind == FfEventKind::Escape {
                stop = Some((
                    processed,
                    materialize_lap_state(cpu, cache, lap, k_e),
                    false,
                ));
                break;
            }
            next_pio = outcome.next_pio;
            batch_dma_next = outcome.batch_dma_next;
            e = next_pio;
            // Only a transfer can write ordinary memory; re-check the words
            // the lap read, then materialise only if a value changed.
            let memory_changed = outcome.transferred
                && lap
                    .memory_reads
                    .iter()
                    .any(|&(_, addr, value)| bus.bus.peek_read32(addr) != Some(value));
            // A changed value or dirtied code both stop at the next tick. Both
            // can happen at once (a DMA write to a literal word in a cached
            // code line), so the code-dirty exit is reported either way.
            let code_dirty = outcome.kind == FfEventKind::CodeDirty;
            if code_dirty || memory_changed || read.value(bus.periph) != Some(lap.value) {
                let k_next = (processed + 1 - h) % lap.period;
                stop = Some((
                    processed + 1,
                    materialize_lap_state(cpu, cache, lap, k_next),
                    code_dirty,
                ));
                break;
            }
        }
        if stop.is_some() {
            break;
        }
        if read.value(bus.periph) != Some(lap.value) {
            stop = Some((t, lap.pre_read.clone(), false));
            break;
        }
        if t + lap.period > end.0 {
            stop = Some((t, lap.pre_read.clone(), false));
            break;
        }
        let by_event = ((e - t) / lap.period).saturating_add(1);
        let by_end = (end.0 - t) / lap.period;
        t += by_event.min(by_end) * lap.period;
    }

    let (s, final_cpu, code_dirty) = stop?;
    if s == h {
        return None;
    }
    *cpu = final_cpu;
    let skipped = s - h;
    bus.profile.add_total_steps(skipped);
    bus.profile.add_cpu_steps(skipped);
    bus.profile.add_irq_checks(skipped);
    if bus.periph.timer.has_armed_alarms() {
        bus.profile.add_timer_settles(skipped);
    }
    bus.profile.add_bus_reads(lap.counted_reads(skipped));
    bus.bus.reset_banks();
    Some(PollFfStop {
        tick: Tick(s),
        next_pio,
        batch_dma_next,
        quiet_gpio,
        code_dirty,
    })
}

/// Fast-forward entry point. A TIMER time read dispatches to the concrete
/// TIMER lap simulator (except in inline-DMA windows, where DMA could rewrite
/// the memory words a lap reads, so the conservative DMA path stays). The
/// non-DMA instantiation otherwise keeps the original PIO/FIFO loop (including
/// its `has_active_channels()` defence in depth); the DMA instantiation
/// replays inline events and returns the updated DMA slot.
#[cold]
#[inline(never)]
fn poll_fast_forward<const INLINE_DMA: bool>(
    cpu: &mut CpuState,
    cache: &DecodeCache,
    bus: &mut QuietBus<'_>,
    resolved_gpio: &mut GpioState,
    quiet_gpio: QuietGpioResolve,
    next_pio: u64,
    batch_dma_next: u64,
    tick: Tick,
    end: Tick,
    backoff: &mut PollFfBackoff,
    lap_cache: &mut PollLapCache,
) -> Option<PollFfStop> {
    // A TIMER time read set `poll_timer` (DESIGN.md §12.1). Only a load and a
    // branch here: `timer_fast_forward` clears the hint itself, so the PIO
    // and FIFO_ST paths keep their previous entry cost. Inline-DMA windows
    // never read the hint; it is cleared at the next window start.
    if !INLINE_DMA && bus.effects.poll_timer {
        return timer_fast_forward(
            cpu,
            cache,
            bus,
            resolved_gpio,
            quiet_gpio,
            next_pio,
            tick,
            end,
            backoff,
        );
    }
    if !INLINE_DMA {
        return poll_fast_forward_plain(
            cpu,
            cache,
            bus,
            resolved_gpio,
            quiet_gpio,
            next_pio,
            tick,
            end,
            backoff,
            lap_cache,
        )
        .map(|(tick, next_pio, quiet_gpio)| PollFfStop {
            tick,
            next_pio,
            batch_dma_next: u64::MAX,
            quiet_gpio,
            code_dirty: false,
        });
    }
    poll_fast_forward_dma(
        cpu,
        cache,
        bus,
        resolved_gpio,
        quiet_gpio,
        next_pio,
        batch_dma_next,
        tick,
        end,
        backoff,
        lap_cache,
    )
}

/// Top-level RP2040 system emulator.
///
/// Owns all subsystems and coordinates scheduling using `find_earliest_due`
/// from mimop for deterministic tie-breaking.
pub struct Rp2040System {
    /// Chip-level resets clear values but retain warnings. Per-block RESETS
    /// bits do not clear values; that reset granularity is not modelled here.
    lenient_mmio: Option<Box<LenientMmio>>,
    boot_mode: crate::bootrom::BootMode,
    image_loaded: bool,
    pub core0: Core,
    pub core1: Core,
    pub bus: ArbitratedBus,
    pub periph: Peripherals,
    pub dma: DmaController,
    pub current_tick: Tick,
    /// Resolved physical GPIO pin state after merging all output sources
    /// (SIO, PIO0, PIO1) based on IO_BANK0 FUNCSEL per pin.
    pub resolved_gpio: GpioState,
    /// Host drive, independent of the fixed wiring and circuit buttons.
    external_gpio_input: Drive,
    /// Board-level GPIO input (injected by board profile, e.g. VBUS sense).
    board_gpio_input: Drive,
    /// Profiling counters for hotpath instrumentation.
    // Diagnostic counters have no effect on emulated execution.
    pub profile: ProfileCounters,
    /// Circuit-level GPIO input (injected by external circuit runtime).
    /// Push buttons drive high while pressed and release otherwise.
    /// All three layers are OR-merged in resolve_gpio().
    circuit_gpio_input: u32,
    /// Per-step bus side effects (GPIO dirty, FIFO events).
    effects: StepEffects,
    /// Exception transitions and PSM resets for observed steps.
    observe: Option<Box<observe::Observation>>,
    /// Set only when the current CPU-only window exits through a DMA slot.
    // Performance-only exit flag is consumed inside a run window.
    batch_dma_escaped: bool,
    halted: bool,
    fault_policy: FaultPolicy,
    lockup_report: Option<LockupReport>,
    // Cache: refreshed from watchdog and SysTick after decoding.
    next_system_deadline: u64,
    /// Reason for halt, if any. Useful for debugging E2E test failures.
    halt_reason: Option<String>,
    /// SDK multicore boot protocol handler (active when Core 1 is not running).
    boot_protocol: Core1BootProtocol,
    /// Word the core 1 boot ROM is blocked writing to core 0's full RX FIFO
    /// (its ready zero or a handshake reply), and the launch that follows
    /// the ENTRY echo.
    rom_send: Option<RomSend>,
    /// Per-core debugger halt flags (separate from error `halted`).
    /// When set, the corresponding core skips execution in `step_one()`.
    // Debug halt is architectural while software breakpoint tables belong to the host.
    debug_halted: [bool; 2],
    gdb_execution: bool,
    /// Per-core flag to skip breakpoint check for one iteration after resume.
    /// Set by `resume()` when the core is currently at a breakpoint address,
    /// so that `run_until_stop()` executes the instruction before re-checking.
    // Host debugger resume hint.
    skip_bp_once: [bool; 2],
    /// Per-core flag indicating that exception entry was attempted last tick
    /// but deferred due to stack-frame bank contention. While set, the core's
    /// CPU step is skipped (the core is considered to have entered the
    /// exception-entry sequence on the original tick and must not run thread
    /// code) until `check_pending_irqs` retries — and either succeeds (clears
    /// the flag) or defers again (keeps the flag set).
    pub(crate) pending_exception_entry: [bool; 2],
    /// Software breakpoint address → ID mapping.
    // Host software breakpoint table must be re-applied after restore.
    breakpoints: HashMap<u32, BreakpointId>,
    /// Next breakpoint ID to assign.
    // Host breakpoint identifier sequence.
    next_bp_id: u32,
    /// Per-core CoreDebug register state (DHCSR/DCRSR/DCRDR/DEMCR).
    /// Accessed via PPB MMIO at 0xE000_EDF0–0xE000_EDFC.
    pub core_debug: [crate::core_debug::CoreDebugRegs; 2],
    /// Core 0 FPB. BMP keeps core 1 comparators local to the debug session.
    pub fpb: crate::core_debug::Rp2040FpbUnit,
    /// Saved boot parameters from the last `load_elf()` or `set_boot_params()` call.
    /// Used by `DebugTarget::reset()` to restore the reset vector without
    /// requiring the caller to re-load the ELF.
    boot_params: Option<BootParams>,
    /// Ticks executed through the CPU-only batch path of `run_until`
    /// (diagnostic; lets tests check the batch path actually runs).
    batched_ticks: u64,
    fused_ticks: u64,
    poll_ff_ticks: u64,
    /// Sticky, performance-only guard: once a fused poll loop has been seen,
    /// later CPU-only windows use the `POLL_FF` instantiation. Never affects
    /// results — the fast-forward is exact — only `poll_ff_ticks()`.
    poll_ff_armed: bool,
    poll_ff_backoff: PollFfBackoff,
    /// Last proven polling lap, reused when its proof inputs are unchanged.
    /// Cleared by every code-cache flush, since new instruction bytes could
    /// change the lap.
    poll_lap_cache: PollLapCache,
    fused_dual_ticks: u64,
    batch_exits: u64,
    code_cache_flushes: u64,
    errata: ErrataSet,
    variant: ChipVariant,
}

impl Default for Rp2040System {
    fn default() -> Self {
        Self::new()
    }
}

impl mimop::state::SaveState for Rp2040System {
    fn save_state_with(
        &self,
        codec: mimop::state::StateCodec,
    ) -> Result<Vec<u8>, mimop::state::StateError> {
        mimop::state::encode_state_with(
            mimop::state::StateMeta {
                id: "mimop-rp2040",
                variant: &postcard::to_allocvec(&(self.variant, self.errata))
                    .map_err(|e| mimop::state::StateError::Codec(e.to_string()))?,
                schema_version: crate::state::RP2040_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &self.to_state(),
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), mimop::state::StateError> {
        let (header, state) = mimop::state::decode_state::<crate::state::Rp2040State>(
            bytes,
            "mimop-rp2040",
            crate::state::RP2040_STATE_SCHEMA_VERSION,
        )?;
        let boot_rom = match &self.boot_mode {
            crate::bootrom::BootMode::RomFlash(rom) => Some(rom),
            crate::bootrom::BootMode::DirectElf => None,
        };
        let new = Self::from_state(state, boot_rom)?;
        let variant = postcard::to_allocvec(&(new.variant, new.errata))
            .map_err(|e| mimop::state::StateError::Codec(e.to_string()))?;
        if variant != header.variant {
            return Err(mimop::state::StateError::InvalidState(
                "variant header mismatch".into(),
            ));
        }
        *self = new;
        Ok(())
    }
}

impl Rp2040System {
    pub fn set_gpin_hz(&mut self, index: usize, hz: u32) {
        self.periph.clocks.gpin[index] = hz;
        self.periph.update_uart_clock(self.current_tick.0);
        self.periph.schedule_usb(self.current_tick.0);
        self.periph.refresh_rtc(self.current_tick.0);
        self.periph.refresh_sys_clock(self.current_tick.0);
        self.refresh_system_deadline();
    }
    pub fn in_deep_sleep(&self) -> bool {
        self.core0.is_sleeping()
            && self.core0.scs.scb.scr() & 4 != 0
            && (!self.core1.is_running()
                || (self.core1.is_sleeping() && self.core1.scs.scb.scr() & 4 != 0))
            && !self.dma.has_active_channels()
    }
    /// Only SLEEPDEEP selects the sleep clocks, so ordinary WFI and WFE skip the check.
    #[inline]
    fn select_sleep(&mut self) {
        if self.periph.clocks.asleep || self.core0.scs.scb.scr() & 4 != 0 {
            self.select_deep_sleep();
        }
    }
    #[cold]
    #[inline(never)]
    fn select_deep_sleep(&mut self) {
        let asleep = self.in_deep_sleep();
        if asleep != self.periph.clocks.asleep {
            let before = self.periph.clocks.off;
            self.periph.clocks.select(asleep);
            self.periph.refresh_gates(self.current_tick.0);
            if (before ^ self.periph.clocks.off) & gate::USB != 0 {
                self.periph.schedule_usb(self.current_tick.0);
            }
            self.refresh_watchdog_debug_pause();
        }
    }
    pub fn inject_reg_xor(
        &mut self,
        core: u8,
        reg: &str,
        xor: u32,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let mask = mimop::fault::register_xor_mask(reg, false)
            .ok_or_else(|| InputError::InvalidArgument(format!("register {reg}")))?;
        if xor == 0 || xor & !mask != 0 {
            return Err(InputError::InvalidArgument(format!("register XOR {reg}")));
        }
        if core > 1 {
            return Err(InputError::InvalidArgument(format!("core {core}")));
        }
        // SRAM contention can defer exception stacking across a tick; a register upset
        // must wait for a complete architectural exception transition.
        if self.pending_exception_entry[core as usize] {
            return Err(InputError::Unsupported(format!(
                "reg-xor during pending exception entry on core {core}"
            )));
        }
        let cpu = match core {
            0 => &mut self.core0.cpu,
            1 => &mut self.core1.cpu,
            _ => unreachable!(),
        };
        match reg {
            "sp" => {
                let value = cpu.sp() ^ xor;
                cpu.set_sp(value);
            }
            "lr" => cpu.lr ^= xor,
            "pc" => cpu.pc ^= xor,
            "xpsr" => {
                let value = cpu.xpsr() ^ xor;
                cpu.restore_xpsr(value);
            }
            _ => {
                let n: usize = reg[1..]
                    .parse()
                    .map_err(|_| InputError::InvalidArgument(format!("register {reg}")))?;
                cpu.r[n] ^= xor;
            }
        }
        self.poll_lap_cache.lap = None;
        self.poll_ff_armed = false;
        self.poll_ff_backoff = PollFfBackoff {
            pc: u32::MAX,
            skip: 0,
            backoff: 0,
        };
        Ok(())
    }

    pub fn inject_flash_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        if xor == 0 || addr < 0x1000_0000 || addr - 0x1000_0000 >= self.bus.flash().size() as u64 {
            return Err(InputError::InvalidArgument(format!(
                "flash XOR at {addr:#x}"
            )));
        }
        let addr = addr as u32;
        let value = self
            .bus
            .flash()
            .read8(addr)
            .ok_or_else(|| InputError::InvalidArgument(format!("flash address {addr:#x}")))?
            ^ xor;
        if !self.bus.flash_mut().debug_write8(addr, value) {
            return Err(InputError::InvalidArgument(format!(
                "flash address {addr:#x}"
            )));
        }
        self.flush_code_caches();
        self.poll_ff_armed = false;
        Ok(())
    }
    pub const SRAM_FAULT_BASE: u64 = 0x2000_0000;
    pub const SRAM_FAULT_LEN: u64 = 0x4_2000;

    pub fn inject_sram_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let addr = u32::try_from(addr)
            .map_err(|_| InputError::InvalidArgument(format!("SRAM address {addr:#x}")))?;
        if !(Self::SRAM_FAULT_BASE..Self::SRAM_FAULT_BASE + Self::SRAM_FAULT_LEN)
            .contains(&u64::from(addr))
            || xor == 0
        {
            return Err(InputError::InvalidArgument(format!(
                "SRAM XOR at {addr:#x}"
            )));
        }
        let value = self
            .bus
            .sram()
            .read8(addr)
            .ok_or_else(|| InputError::InvalidArgument(format!("SRAM address {addr:#x}")))?
            ^ xor;
        if !self.bus.sram_mut().write8(addr, value) {
            return Err(InputError::InvalidArgument(format!(
                "SRAM address {addr:#x}"
            )));
        }
        self.core0.invalidate_decode_cache();
        self.core1.invalidate_decode_cache();
        self.poll_lap_cache.lap = None;
        self.poll_ff_armed = false;
        Ok(())
    }
    /// Capture architectural state without an envelope.
    pub fn to_state(&self) -> crate::state::Rp2040State {
        let Self {
            boot_mode,
            image_loaded,
            core0,
            core1,
            bus,
            periph,
            lenient_mmio,
            dma,
            current_tick,
            resolved_gpio,
            external_gpio_input,
            board_gpio_input,
            profile: _, // diagnostic counter: restarts at zero
            circuit_gpio_input,
            effects,
            observe: _,           // observation history is not architectural state
            batch_dma_escaped: _, // performance-only run window flag
            halted,
            fault_policy,
            lockup_report,
            next_system_deadline: _, // cache: refresh_system_deadline reconstructs it
            halt_reason,
            boot_protocol,
            rom_send,
            debug_halted,
            gdb_execution: _,
            skip_bp_once: _, // host-side: debugger resume hint
            pending_exception_entry,
            breakpoints: _, // host-side: debugger re-applies software breakpoints
            next_bp_id: _,  // host-side: fresh breakpoint IDs after restore
            core_debug,
            fpb,
            boot_params,
            batched_ticks: _,      // diagnostic counter
            fused_ticks: _,        // diagnostic counter
            poll_ff_ticks: _,      // diagnostic counter
            poll_ff_armed: _,      // performance-only exact fast-forward selection
            poll_ff_backoff: _,    // performance-only exact fast-forward hint
            poll_lap_cache: _,     // cache: a cold proof is safe
            fused_dual_ticks: _,   // diagnostic counter
            batch_exits: _,        // diagnostic counter
            code_cache_flushes: _, // diagnostic counter
            errata,
            variant,
        } = self;
        let mut bus = bus.clone();
        let boot_rom_sha256 = match boot_mode {
            crate::bootrom::BootMode::RomFlash(rom) => {
                *bus.rom_mut() =
                    crate::bus::FlatMemory::new(crate::bus::RP2040_MEMORY_MAP.rom_base, 0, true);
                Some(rom.sha256())
            }
            crate::bootrom::BootMode::DirectElf => None,
        };
        crate::state::Rp2040State {
            boot_rom_sha256,
            image_loaded: *image_loaded,
            core0: core0.clone(),
            core1: core1.clone(),
            lenient_mmio: lenient_mmio.as_deref().map(LenientMmio::to_state),
            bus,
            periph: periph.clone(),
            dma: dma.clone(),
            current_tick: *current_tick,
            resolved_gpio: resolved_gpio.clone(),
            external_gpio_input: *external_gpio_input,
            board_gpio_input: *board_gpio_input,
            circuit_gpio_input: *circuit_gpio_input,
            effects: effects.clone(),
            halted: *halted,
            fault_policy: *fault_policy,
            lockup_report: lockup_report.clone(),
            halt_reason: halt_reason.clone(),
            boot_protocol: boot_protocol.clone(),
            rom_send: *rom_send,
            pending_exception_entry: *pending_exception_entry,
            debug_halted: *debug_halted,
            core_debug: core_debug.clone(),
            fpb: fpb.clone(),
            boot_params: boot_params.clone(),
            errata: *errata,
            variant: *variant,
        }
    }

    /// Build a fresh system after validating serialized memory geometry.
    /// RomFlash requires the matching caller-supplied ROM; DirectElf ignores it.
    pub fn from_state(
        mut state: crate::state::Rp2040State,
        boot_rom: Option<&crate::bootrom::BootRom>,
    ) -> Result<Self, mimop::state::StateError> {
        use mimop::state::StateError;
        let mut system = Self::new();
        system.image_loaded = state.image_loaded;
        let rom_flash_boot = state.boot_rom_sha256.is_some();
        system.boot_mode = if let Some(expected) = state.boot_rom_sha256 {
            let expected_hex: String = expected.iter().map(|byte| format!("{byte:02x}")).collect();
            let rom = boot_rom.ok_or_else(|| {
                StateError::InvalidState(format!(
                    "RP2040 boot ROM SHA-256 {expected_hex} must be supplied to restore this state"
                ))
            })?;
            if rom.sha256() != expected {
                return Err(StateError::InvalidState(format!(
                    "RP2040 boot ROM SHA-256 mismatch: state requires {expected_hex}, supplied {}",
                    rom.sha256_hex()
                )));
            }
            if state.bus.rom().size() != 0 {
                return Err(StateError::InvalidState(
                    "RP2040 state contains an unexpected boot ROM image".into(),
                ));
            }
            *state.bus.rom_mut() = crate::bus::FlatMemory::new(
                crate::bus::RP2040_MEMORY_MAP.rom_base,
                crate::bootrom::ROM_SIZE,
                true,
            );
            state
                .bus
                .rom_mut()
                .load(crate::bus::RP2040_MEMORY_MAP.rom_base, rom.bytes());
            crate::bootrom::BootMode::RomFlash(rom.clone())
        } else {
            crate::bootrom::BootMode::DirectElf
        };
        system.core0 = state.core0;
        system.core1 = state.core1;
        system.bus = state.bus;
        system.periph = state.periph;
        system.lenient_mmio = state
            .lenient_mmio
            .map(|state| {
                mimop_rp_common::lenient_mmio::from_state(
                    state,
                    crate::lenient_reset_values::RESET_VALUES,
                    crate::silicon_map::slave_for_address,
                )
            })
            .transpose()?
            .map(Box::new);
        system.dma = state.dma;
        system.current_tick = state.current_tick;
        system.resolved_gpio = state.resolved_gpio;
        system.external_gpio_input = state.external_gpio_input;
        system.board_gpio_input = state.board_gpio_input;
        system.circuit_gpio_input = state.circuit_gpio_input;
        system.effects = state.effects;
        system.halted = state.halted;
        system.fault_policy = state.fault_policy;
        system.lockup_report = state.lockup_report;
        system.halt_reason = state.halt_reason;
        system.boot_protocol = state.boot_protocol;
        system.rom_send = state.rom_send;
        system.pending_exception_entry = state.pending_exception_entry;
        system.debug_halted = state.debug_halted;
        system.core_debug = state.core_debug;
        system.fpb = state.fpb;
        system.boot_params = state.boot_params;
        if crate::errata::REGISTRY
            .resolve(&state.errata.config(state.variant, ERRATA))
            .ok()
            != Some(state.errata)
        {
            return Err(StateError::InvalidState("invalid RP2040 errata".into()));
        }
        system.periph.warn_count = state.errata.has(crate::errata::RP2040_E7);
        system.periph.warn_badwrite = state.errata.has(crate::errata::RP2040_E10);
        system.errata = state.errata;
        system.variant = state.variant;
        let map = crate::bus::RP2040_MEMORY_MAP;
        let expected_stubs = crate::stubs::create_all_stubs();
        if system.bus.rom().size() != map.rom_size
            || !system.bus.valid_xip_layout()
            || system.bus.flash().size() != system.periph.qspi.flash.capacity
            || system.bus.sram().size() != map.sram_size
            || system.bus.rom().base() != map.rom_base
            || system.bus.flash().base() != map.xip_base
            || system.bus.sram().base() != map.sram_base
            || !system.bus.rom().is_read_only()
            || !system.bus.flash().is_read_only()
            || system.periph.rom_flash != rom_flash_boot
            || (rom_flash_boot
                && system.bus.xip().size() != 0
                && system.periph.qspi.readiness()
                    != mimop_rp_common::dw_apb_ssi::XipReadiness::Ready)
            || (!rom_flash_boot
                && !system.periph.qspi.needs_lookup()
                && system.bus.xip().size() != system.bus.flash().size())
            || system.periph.qspi.io.bank.pin_count() != 6
            || system.periph.qspi.io.bank.base() != 0
            || (rom_flash_boot
                && match &system.boot_mode {
                    crate::bootrom::BootMode::RomFlash(rom) => {
                        rom.version()
                            != crate::errata::Stepping::from(system.variant).bootrom_version()
                    }
                    crate::bootrom::BootMode::DirectElf => true,
                })
            || system.bus.sram().is_read_only()
            || system.periph.io_bank0.pin_count() != 30
            || system.periph.usb.errata()
                != (
                    system.errata.has(crate::errata::RP2040_E2),
                    system.errata.has(crate::errata::RP2040_E3),
                    system.errata.has(crate::errata::RP2040_E4),
                    system.errata.has(crate::errata::RP2040_E5),
                )
            || system.periph.sysinfo_variant != system.variant.into()
            || system.variant.mcu != crate::errata::REGISTRY.mcu
            || system.periph.stubs.len() != expected_stubs.len()
            || !system
                .periph
                .stubs
                .iter()
                .zip(&expected_stubs)
                .all(|(actual, expected)| actual.geometry() == expected.geometry())
            || system.periph.pwm.num_slices() != crate::pwm::NUM_SLICES
        {
            return Err(StateError::InvalidState("RP2040 state geometry".into()));
        }
        mimop::state::RestoreState::validate_restored(&system.periph)?;
        mimop::state::RestoreState::rebuild_caches(&mut system.periph);
        if system.periph.sio.gpio_hi_in != system.periph.qspi.hi_in(system.periph.bootsel) {
            return Err(StateError::InvalidState("IO_QSPI pin levels".into()));
        }
        mimop::state::RestoreState::rebuild_caches(&mut system.dma);
        for core in [&system.core0, &system.core1] {
            core.scs
                .mpu()
                .validate()
                .map_err(|e| StateError::InvalidState(e.into()))?;
        }
        system.refresh_protection();
        system.bus.set_xip_wait(
            system
                .periph
                .qspi
                .resume
                .iter()
                .any(|&t| t > system.current_tick.0),
        );
        // Forking and ROM loading can leave a dirty bus, but both decode caches are cold.
        system.bus.clear_code_lines();
        system.bus.take_code_dirty();
        system.refresh_system_deadline();
        system.periph.schedule_usb(system.current_tick.0);
        Ok(system)
    }

    /// Fork the emulator, retaining host software breakpoints and the resume hint.
    pub fn fork(&self) -> Result<Self, mimop::state::StateError> {
        let boot_rom = match &self.boot_mode {
            crate::bootrom::BootMode::RomFlash(rom) => Some(rom),
            crate::bootrom::BootMode::DirectElf => None,
        };
        let mut fork = Self::from_state(self.to_state(), boot_rom)?;
        fork.breakpoints = self.breakpoints.clone();
        fork.next_bp_id = self.next_bp_id;
        fork.skip_bp_once = self.skip_bp_once;
        Ok(fork)
    }

    pub fn new() -> Self {
        Self::with_errata(ErrataConfig::new(crate::errata::REGISTRY.default))
            .expect("default RP2040 errata")
    }

    pub fn with_errata(config: ErrataConfig) -> Result<Self, ErrataError> {
        Self::with_resolved(crate::errata::REGISTRY.configure(&config)?)
    }
    pub(crate) fn with_resolved(
        resolved: mimop::errata::ResolvedErrata,
    ) -> Result<Self, mimop::errata::ErrataError> {
        let (variant, errata) = resolved.for_registry(&crate::errata::REGISTRY)?;
        let mut watchdog = Watchdog::new();
        watchdog.set_decrement(if errata.has(RP2040_E1) { 2 } else { 1 }, 0);
        let mut system = Self {
            lenient_mmio: None,
            boot_mode: crate::bootrom::BootMode::DirectElf,
            image_loaded: false,
            core0: Core::new(true),  // Core 0 starts running
            core1: Core::new(false), // Core 1 starts stopped
            bus: ArbitratedBus::new(),
            periph: Peripherals {
                qspi: crate::qspi::Qspi::default(),
                busctrl: Default::default(),
                syscfg: crate::syscfg::Syscfg::default(),
                tbman: crate::tbman::Tbman,
                bootsel: false,
                rom_flash: false,
                sysinfo_variant: variant.into(),
                warn_count: errata.has(crate::errata::RP2040_E7),
                warn_badwrite: errata.has(crate::errata::RP2040_E10),
                sio: Sio::new(),
                timer: Timer::new(),
                adc: Adc::new(),
                uart0: Uart::with_sys_clk_hz(crate::timer::SYS_CLK_HZ).with_tx_wire_enabled(),
                uart1: Uart::with_sys_clk_hz(crate::timer::SYS_CLK_HZ).with_tx_wire_enabled(),
                strips: Default::default(),
                spi_bus: Default::default(),
                spi0: Spi::new(),
                spi1: Spi::new(),
                i2c0: I2c::new(),
                i2c1: I2c::new(),
                i2c_bus: Default::default(),
                pio0: PioBlock::new(),
                pio1: PioBlock::new(),
                pwm: Pwm::new(),
                rtc: Rtc::new(),
                io_bank0: IoBank0::new(0x40014000, 30),
                stubs: crate::stubs::create_all_stubs(),
                rosc: Default::default(),
                clocks: Clocks::new(),
                xosc: Xosc::new(),
                pll_sys: Pll::new(0x4002_8000),
                usb: usb::Link::rp2040(
                    errata.has(crate::errata::RP2040_E2),
                    errata.has(crate::errata::RP2040_E3),
                    errata.has(crate::errata::RP2040_E4),
                    errata.has(crate::errata::RP2040_E5),
                ),
                pll_usb: Pll::new(0x4002_c000),
                sys_clock: SysClock::default(),
                watchdog,
                leniency: LeniencyBits::default(),
                psm: Psm::new(),
                resets: Resets::new(),
                vreg: Vreg::new(),
                uart_clock_refresh_at: None,
            },
            dma: DmaController::new(),
            current_tick: Tick::ZERO,
            resolved_gpio: GpioState::new(),
            external_gpio_input: Drive::default(),
            board_gpio_input: Drive::default(),
            profile: ProfileCounters::new(),
            circuit_gpio_input: 0,
            effects: StepEffects {
                gpio_dirty: true,
                ..StepEffects::default()
            },
            observe: None,
            batch_dma_escaped: false,
            halted: false,
            fault_policy: FaultPolicy::Deliver,
            lockup_report: None,
            next_system_deadline: u64::MAX,
            halt_reason: None,
            boot_protocol: Core1BootProtocol::new(),
            rom_send: None,
            debug_halted: [false; 2],
            gdb_execution: false,
            skip_bp_once: [false; 2],
            pending_exception_entry: [false; 2],
            breakpoints: HashMap::new(),
            next_bp_id: 0,
            core_debug: [
                crate::core_debug::CoreDebugRegs::new(),
                crate::core_debug::CoreDebugRegs::new(),
            ],
            fpb: crate::core_debug::Rp2040FpbUnit::new(),
            boot_params: None,
            batched_ticks: 0,
            fused_ticks: 0,
            poll_ff_ticks: 0,
            poll_ff_armed: false,
            poll_ff_backoff: PollFfBackoff {
                pc: u32::MAX,
                skip: 0,
                backoff: 0,
            },
            poll_lap_cache: PollLapCache::default(),
            fused_dual_ticks: 0,
            batch_exits: 0,
            code_cache_flushes: 0,
            errata,
            variant,
        };
        crate::bootrom::direct::install(
            system.bus.rom_mut(),
            crate::errata::Stepping::from(variant).bootrom_version(),
        );
        system.bus.take_code_dirty();
        system.enter_core1_rom_wait();
        Ok(system)
    }

    /// Select architectural fault delivery for both RP2040 cores.
    pub fn set_fault_policy(&mut self, policy: FaultPolicy) {
        self.fault_policy = policy;
    }

    /// Return the selected architectural fault delivery policy.
    pub fn fault_policy(&self) -> FaultPolicy {
        self.fault_policy
    }

    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) {
        match policy {
            MmioPolicy::Strict => self.lenient_mmio = None,
            MmioPolicy::Lenient if self.lenient_mmio.is_none() => {
                self.lenient_mmio = Some(Box::new(LenientMmio::with_reset_values(
                    crate::lenient_reset_values::RESET_VALUES,
                )));
            }
            MmioPolicy::Lenient => {}
        }
    }

    pub fn mmio_policy(&self) -> MmioPolicy {
        if self.lenient_mmio.is_some() {
            MmioPolicy::Lenient
        } else {
            MmioPolicy::Strict
        }
    }

    pub fn lenient_mmio_warning_count(&self) -> usize {
        self.lenient_mmio
            .as_deref()
            .map_or(0, |mmio| mmio.warnings().len())
    }

    pub fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.lenient_mmio.as_deref().map_or_else(Vec::new, |mmio| {
            mmio.warnings()
                .get(start..)
                .unwrap_or_default()
                .iter()
                .map(ToString::to_string)
                .collect()
        })
    }

    pub fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.lenient_mmio
            .as_deref()
            .map_or_else(Vec::new, LenientMmio::warning_lines)
    }

    /// Return a lockup report; ARMv6-M has no CFSR or HFSR.
    pub fn lockup_report(&self) -> Option<LockupReport> {
        self.lockup_report.clone()
    }

    fn make_lockup_report(core: usize, cpu: &CpuState, cause: String) -> LockupReport {
        let cause = if cause.contains("InvalidState") {
            "INVSTATE".into()
        } else {
            cause
        };
        let active_exception = cpu.ipsr as u16;
        let active_name = match active_exception {
            2 => "NMI",
            3 => "HardFault",
            0 => "Thread mode",
            _ => "Handler",
        };
        LockupReport {
            core: core as u32,
            cause,
            active_exception,
            active_name: active_name.into(),
            pc: cpu.pc,
            cfsr: 0,
            hfsr: 0,
            bfar: None,
            mmfar: None,
        }
    }

    /// Apply a host PPB write at the current virtual tick and update deadlines.
    pub fn write_ppb(&mut self, core: usize, addr: u32, value: u32) -> bool {
        let scs = match core {
            0 => &mut self.core0.scs,
            1 => &mut self.core1.scs,
            _ => return false,
        };
        let accepted = scs.write(addr, value, self.current_tick.0)
            || match scs.write_mpu(addr, value) {
                Ok(ok) => ok,
                Err(message) => {
                    self.invalid_mpu(core, message);
                    false
                }
            };
        self.refresh_protection();
        self.periph.sio.fifo.mark_settle_needed();
        self.refresh_system_deadline();
        self.consume_sysreset_request();
        accepted
    }

    #[cold]
    fn consume_sysreset_request(&mut self) {
        // RP2040 §2.4.2.9 limits SYSRESETREQ to the requesting processor.
        for id in 0..2 {
            let core = if id == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            if !core.scs.scb.take_sysreset_request() {
                continue;
            }
            *core = Core::new(id == 0);
            self.pending_exception_entry[id] = false;
            self.skip_bp_once[id] = false;
            self.debug_halted[id] = false;
            if let Some(observe) = self.observe.as_deref_mut() {
                observe.reset_commits[id] = observe.reset_commits[id].wrapping_add(1);
            }
            if id == 1 {
                self.boot_protocol = Core1BootProtocol::new();
                self.rom_send = None;
                self.enter_core1_rom_wait();
            } else if let crate::bootrom::BootMode::RomFlash(rom) = &self.boot_mode {
                self.core0.cpu.sp_main = rom.initial_sp();
                self.core0.cpu.pc = rom.reset_pc();
            } else if let Some(params) = &self.boot_params {
                self.core0.cpu.pc = params.entry_point;
                self.core0.cpu.sp_main = params.initial_sp;
                self.core0
                    .scs
                    .write(0xe000_ed08, params.vtor, self.current_tick.0);
            }
            self.refresh_protection();
            self.refresh_system_deadline();
            self.effects.batch_break = true;
        }
    }
    /// Time in periods of the nominal clk_sys. `current_tick` counts cycles of the clk_sys that
    /// the firmware selected.
    #[inline]
    pub fn time(&self) -> Tick {
        Tick(self.periph.sys_clock.time(self.current_tick.0))
    }

    /// Recompute the shared deadline after host code directly changes public timer state.
    pub fn refresh_system_deadline(&mut self) {
        let generator = self.periph.watchdog.generator();
        for core in [&mut self.core0, &mut self.core1] {
            core.scs.systick.set_generator(generator);
        }
        self.next_system_deadline = self.system_deadline();
    }
    fn system_deadline(&self) -> u64 {
        // Reuse the existing deadline check. Active GPIO needs one
        // post-peripheral sample on each tick, including WFI and WFE.
        if self.periph.clocks.irq
            || self.periph.syscfg.fifo_nmi()
            || self.periph.io_bank0.irq_enabled()
            || self.periph.qspi.io.bank.irq_enabled()
        {
            return 0;
        }
        self.periph
            .watchdog
            .deadline()
            .min(
                self.periph
                    .clocks
                    .resus
                    .due
                    .map_or(u64::MAX, |due| self.periph.sys_clock.tick(due)),
            )
            .min(self.core0.scs.systick.next_fire())
            .min(if self.core1.is_running() && !self.debug_halted[1] {
                self.core1.scs.systick.next_fire()
            } else {
                u64::MAX
            })
    }

    #[cfg(debug_assertions)]
    fn assert_system_deadline(&self) {
        debug_assert_eq!(self.next_system_deadline, self.system_deadline());
    }

    #[cold]
    fn dispatch_system_deadline(&mut self) -> bool {
        let now = self.current_tick.0;
        if self.periph.io_bank0.irq_enabled() {
            self.sample_gpio_irq();
            // RP2040 §2.19.3. A level still asserted on exception
            // return is sampled again, independently on each processor.
            for (id, core) in [&mut self.core0, &mut self.core1].into_iter().enumerate() {
                if core.is_running() && self.periph.io_bank0.pending_pins(id) != 0 {
                    Self::assert_irq(core, self.periph.syscfg.read(id as u32 * 4), 13);
                }
            }
        }
        if self.periph.qspi.io.bank.irq_enabled() {
            for (id, core) in [&mut self.core0, &mut self.core1].into_iter().enumerate() {
                if core.is_running() && self.periph.qspi.io.bank.pending_pins(id) != 0 {
                    Self::assert_irq(core, self.periph.syscfg.read(id as u32 * 4), 14);
                }
            }
        }
        if self.periph.syscfg.fifo_nmi() {
            self.settle_fifo_lines();
        }
        let time = self.time().0;
        if self.periph.clocks.resus.expire(time) {
            self.periph.refresh_sys_clock(now);
        }
        if self.periph.clocks.irq {
            self.set_irq_pending_both(17);
        }
        let watchdog_due = now >= self.periph.watchdog.deadline();
        if now >= self.core0.scs.systick.next_fire() {
            self.core0.scs.advance(now);
        }
        if self.core1.is_running()
            && !self.debug_halted[1]
            && now >= self.core1.scs.systick.next_fire()
        {
            self.core1.scs.advance(now);
        }
        self.refresh_system_deadline();
        watchdog_due
    }

    fn refresh_watchdog_debug_pause(&mut self) {
        self.periph.syscfg.halted(self.debug_halted);
        self.periph
            .watchdog
            .set_debug_halted(self.debug_halted, self.current_tick.0);
        for (core, halted) in [
            (&mut self.core0, self.debug_halted[0]),
            (&mut self.core1, self.debug_halted[1]),
        ] {
            if halted || self.periph.clocks.asleep {
                core.scs.systick.pause(self.current_tick.0);
            } else {
                core.scs.systick.resume(self.current_tick.0);
            }
        }
        let halted = u8::from(self.debug_halted[0]) | u8::from(self.debug_halted[1]) << 1;
        self.periph
            .timer
            .set_debug_halted(halted, self.current_tick);
        self.refresh_system_deadline();
    }

    pub fn errata(&self) -> &ErrataSet {
        &self.errata
    }

    pub fn variant(&self) -> ChipVariant {
        self.variant
    }
    pub fn errata_config(&self) -> ErrataConfig {
        self.errata.config(self.variant, ERRATA)
    }

    pub fn leniencies(&self) -> Vec<Leniency> {
        let mut bits = self.periph.leniency;

        if self
            .periph
            .clocks
            .clk_peri_hz(
                &self.periph.pll_sys,
                &self.periph.pll_usb,
                &self.periph.xosc,
                self.time().0,
            )
            .is_none()
            && (self.periph.uart0.is_enabled() || self.periph.uart1.is_enabled())
        {
            bits.record(Leniency::UartFallbackClock);
        }
        if !self.periph.watchdog.tick_configured() && self.current_tick.0 != 0 {
            bits.record(Leniency::TimerWithoutWatchdogTick);
        }
        if !self.periph.watchdog.tick_configured()
            && [
                self.core0.scs.systick.peek(0x10),
                self.core1.scs.systick.peek(0x10),
            ]
            .iter()
            .any(|csr| csr & 5 == 1)
        {
            bits.record(Leniency::SysTickWithoutWatchdogTick);
        }
        if self.periph.uart0.host_drain_bypassed_wire()
            || self.periph.uart1.host_drain_bypassed_wire()
        {
            bits.record(Leniency::HostDrainBypassedWire);
        }
        bits.list()
    }

    /// Load an ELF binary and set up the CPU for execution.
    /// Reads initial SP and reset vector from the vector table (Cortex-M reset sequence).
    pub fn load_elf(
        &mut self,
        elf_data: &[u8],
    ) -> Result<crate::elf::ElfLoadResult, crate::elf::ElfError> {
        let result = if matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_)) {
            crate::elf::load_flash_elf(&mut self.bus, elf_data)?
        } else {
            crate::elf::load_elf(&mut self.bus, elf_data)?
        };
        self.image_loaded = true;
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        if matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_)) {
            return Ok(result);
        }
        self.core0.cpu.pc = result.entry_point;
        self.core0.cpu.sp_main = result.initial_sp;
        self.core0
            .scs
            .write(0xE000ED08, result.vtor, self.current_tick.0);
        self.set_boot_params(result.entry_point, result.initial_sp, result.vtor);
        self.refresh_system_deadline();
        Ok(result)
    }

    /// Active boot path, including the identity of a supplied mask ROM.
    pub fn boot_mode(&self) -> &crate::bootrom::BootMode {
        &self.boot_mode
    }

    /// Select the boot path before loading an image; RomFlash starts erased.
    /// Rejects changes after an image load so no loaded bytes are discarded.
    pub fn set_boot_mode(&mut self, mode: crate::bootrom::BootMode) -> Result<(), String> {
        if self.image_loaded {
            return Err("boot mode must be selected before loading an image".into());
        }
        if matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_))
            && matches!(mode, crate::bootrom::BootMode::DirectElf)
        {
            return Err("a system with a mapped boot ROM must be recreated for DirectElf".into());
        }
        if let crate::bootrom::BootMode::RomFlash(rom) = &mode {
            let index = crate::errata::RP2040_E6;
            if self.errata.has(index) != ERRATA[index.0 as usize].applies_to(self.variant) {
                return Err("RP2040-E6 cannot override the mask ROM image".into());
            }
            let selected = crate::errata::Stepping::from(self.variant).bootrom_version();
            if rom.version() != selected {
                let stepping = |version| match version {
                    1 => "B0",
                    2 => "B1",
                    3 => "B2",
                    _ => "unknown",
                };
                return Err(format!(
                    "boot ROM version {} ({}) differs from selected RP2040 revision {} (ROM version {}); use --revision to select the matching revision",
                    rom.version(),
                    stepping(rom.version()),
                    stepping(selected),
                    selected
                ));
            }
        }
        self.boot_mode = mode;
        self.periph.rom_flash = matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_));
        self.periph.sync_qspi();
        if matches!(self.boot_mode, crate::bootrom::BootMode::DirectElf) {
            self.bus.set_xip_gate(true);
            return Ok(());
        }
        if let crate::bootrom::BootMode::RomFlash(rom) = &self.boot_mode {
            self.bus.rom_mut().load(0, rom.bytes());
            let flash_size = self.bus.flash().size();
            self.bus
                .flash_mut()
                .load(0x1000_0000, &vec![0xff; flash_size]);
            self.bus.set_xip_gate(false);
            self.periph.start_clocks_from_reset(self.current_tick.0);
            self.core0.cpu = crate::cpu::state::CpuState::default();
            self.core0.cpu.pc = rom.reset_pc();
            self.core0.cpu.sp_main = rom.initial_sp();
            self.core0.scs = RpScs::new(self.periph.watchdog.generator().clone(), 0);
            self.refresh_protection();
            self.boot_params = None;
            self.flush_code_caches();
            self.refresh_system_deadline();
        }
        Ok(())
    }

    /// BOOTSEL pulls QSPI SS low while the pad is not driven.
    pub fn set_bootsel(&mut self, pressed: bool) {
        let lo = u64::from(self.gpio_pin_level());
        let old = lo | u64::from(self.periph.sio.gpio_hi_in) << 32;
        self.periph.bootsel = pressed;
        self.periph.sync_qspi();
        let new = lo | u64::from(self.periph.sio.gpio_hi_in) << 32;
        self.periph
            .syscfg
            .inputs
            .edge(self.current_tick.0, old, new);
    }

    /// Current external BOOTSEL input.
    pub fn bootsel(&self) -> bool {
        self.periph.bootsel
    }

    /// Test support for the state immediately before the B2 ROM branches to boot2.
    /// A valid CRC is required because the ROM would otherwise enter USB boot.
    #[doc(hidden)]
    pub fn start_rom_flash_boot2_for_test(&mut self) -> Result<(), String> {
        if !matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_)) {
            return Err("RomFlash mode required".into());
        }
        let block = self
            .bus
            .flash()
            .as_slice()
            .get(..256)
            .ok_or_else(|| "flash is shorter than boot2".to_owned())?
            .to_vec();
        if !crate::boot2::has_valid_boot2(&block) {
            return Err("invalid boot2 CRC".into());
        }
        self.bus.sram_mut().load(0x2004_1f00, &block);
        self.init_flash_spi();
        self.core0.cpu = crate::cpu::state::CpuState::default();
        self.core0.cpu.pc = 0x2004_1f00;
        // B2 ROM's _stacktop is below the boot2 slot. SRAM_END would make
        // boot2 PUSH overwrite its own literal pool (bootrom.ld).
        self.core0.cpu.sp_main = 0x2004_1f00;
        self.core0.cpu.lr = 0;
        self.core0.scs = RpScs::new(self.periph.watchdog.generator().clone(), 0);
        self.refresh_protection();
        self.core0.scs.write(0xE000_ED08, 0, self.current_tick.0);
        self.core0.invalidate_decode_cache();
        self.bus.set_xip_gate(false);
        Ok(())
    }

    pub(crate) fn init_flash_spi(&mut self) {
        // RP2040 bootrom program_flash_generic.c: flash_exit_xip leaves SER
        // selected for boot2, including when called from RAM after an update.
        for (offset, value) in [(0x08, 0), (0x14, 6), (0x00, 7 << 16), (0x10, 1), (0x08, 1)] {
            let handled = sysctrl::write(
                &mut self.periph,
                &mut self.bus,
                &mut self.effects,
                0x1800_0000 + offset,
                value,
                WriteKind::Normal,
                self.current_tick.0,
            );
            debug_assert!(handled);
        }
    }

    /// Save boot parameters for debugger reset. Call this after setting up
    /// the CPU from a non-ELF load (raw binary, UF2, or test setup).
    /// `load_elf()` calls this automatically.
    pub fn set_boot_params(&mut self, entry_point: u32, initial_sp: u32, vtor: u32) {
        if matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_)) {
            return;
        }
        self.periph.direct_adc_pads(self.errata);
        self.boot_params = Some(BootParams {
            entry_point,
            initial_sp,
            vtor,
        });
    }

    /// Load bytes into external flash without changing the ROM reset state.
    pub fn load_flash_bytes(&mut self, address: u32, data: &[u8]) -> Result<(), String> {
        let offset = address.wrapping_sub(0x1000_0000) as usize;
        if offset
            .checked_add(data.len())
            .is_none_or(|end| end > self.bus.flash().size())
        {
            return Err("flash load outside RP2040 XIP array".into());
        }
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        self.bus.flash_mut().load(address, data);
        self.image_loaded = true;
        Ok(())
    }

    /// Launch Core 1 with the given entry point, stack pointer, and VTOR.
    /// Core 1 will begin executing on the next step_one() call.
    pub fn launch_core1(&mut self, entry: u32, sp: u32, vtor: u32) {
        if !self.periph.psm.done(16) {
            return;
        }
        // Reset CPU + NVIC to Cortex-M0+ reset defaults, then set entry/SP/VTOR
        self.core1.cpu = crate::cpu::state::CpuState::default();
        self.core1.cpu.pc = entry & !1; // Clear Thumb bit (PC stores instruction address)
        self.core1.cpu.sp_main = sp;
        self.core1.scs = RpScs::new(self.periph.watchdog.generator().clone(), 0);
        self.core1.scs.write(0xE000ED08, vtor, self.current_tick.0);
        self.refresh_protection();
        // A launched core starts with no pending event or sleep state.
        self.core1.clear_event();
        self.core1.wake();
        self.core1.invalidate_decode_cache();
        self.core1.set_running(true);
        self.select_sleep();
        self.periph.sio.fifo.mark_settle_needed();
        self.refresh_system_deadline();
    }

    /// Execute one step: find the earliest due tick, drain ALL subsystems
    /// due at that tick in SubsystemId order, then advance time.
    ///
    /// Same-tick drain semantics (DESIGN.md §5.2): all subsystems whose
    /// `next_due == winner_tick` are stepped in SubsystemId priority order
    /// (CPU0 → DMA → PIO0 → PIO1 → Timer) before post-step settle and
    /// tick advancement.
    #[inline]
    pub fn step_one(&mut self) -> Option<Tick> {
        if self.halted || self.is_dormant() {
            return self.step_stopped();
        }
        self.step_awake()
    }
    #[inline(always)]
    fn step_awake(&mut self) -> Option<Tick> {
        self.profile.inc_total_steps();
        self.bus.reset_banks();
        self.tick_body::<true, true>();
        Some(self.current_tick)
    }

    /// One tick after the `step_one` prologue: CPU0 (when `RUN_CORE0`),
    /// CPU1 (when `RUN_CORE1`), DMA, PIO, timer, UART RX, ADC, RTC, PWM,
    /// then the post-step settle and `tick + 1`.
    ///
    /// `step_one` runs it with both flags set. The batch path in
    /// `run_until` clears the flag of each core whose instruction it has
    /// already executed on the tick that ended a CPU-only batch (core 0
    /// broke: `RUN_CORE1 = true`; core 1 broke: both false), so both paths
    /// share the exact same tail. The flags are const generics and the CPU
    /// part is inlined into each caller, so `step_one` tests no extra flags;
    /// the tail stays a single out-of-line function so the per-tick
    /// peripheral/settle helpers keep a single call site.
    #[inline(always)]
    fn tick_body<const RUN_CORE0: bool, const RUN_CORE1: bool>(&mut self) {
        // CPU0: always due (unless WFE sleeping, debug-halted, or stalled
        // mid-exception-entry from a previous tick).
        if RUN_CORE0
            && self.core0.is_running()
            && !self.core0.is_sleeping()
            && !self.debug_halted[0]
            && !self.pending_exception_entry[0]
        {
            self.step_cpu(0);
        }

        // CPU1: step if running and not sleeping, debug-halted, or stalled
        // mid-exception-entry from a previous tick. The pending_exception_entry
        // gate models the Cortex-M0+ behavior where a core that has begun the
        // exception-entry sequence cannot run thread code until stacking
        // completes; see `enter_pending_exception` for the defer policy.
        if RUN_CORE1
            && self.core1.is_running()
            && !self.core1.is_sleeping()
            && !self.debug_halted[1]
            && !self.pending_exception_entry[1]
        {
            self.step_cpu(1);
        }
        self.tick_tail();
    }

    /// The part of a tick after the CPUs: DMA, PIO, timer, UART RX, ADC,
    /// RTC, PWM, then the post-step settle and `tick + 1`.
    #[inline(never)]
    fn tick_tail(&mut self) {
        // Each block asks for its gate only when it has work: the gates are
        // normally open, and this function runs on every tick.
        let gated = |sys: &Self, block: u64| sys.periph.clocks.off & block != 0;
        if self.periph.clocks.off != 0 {
            if gated(self, gate::PWM) {
                self.periph.pwm.end_lazy(self.current_tick.0);
            }
            self.periph
                .defer(self.periph.clocks.off, self.current_tick.0, 1);
        }
        // CPU is always due at current_tick — no need to search for earliest.
        // Step subsystems due at current_tick directly in SubsystemId order
        // (CPU0 → DMA → PIO0 → PIO1 → Timer).
        let current_tick = self.current_tick;
        let time = self.time();
        #[cfg(feature = "profile")]
        self.profile.end_lazy_pwm_resolves(current_tick.0);

        // DMA: due when active channels exist
        if self.dma.has_active_channels() && !gated(self, gate::DMA) {
            self.step_dma();
            self.consume_step_effects();
            if self.core0.is_sleeping() && !self.dma.has_active_channels() {
                self.select_sleep();
            }
        }
        self.step_due_pio();

        // Timer
        if self.periph.timer.next_due(current_tick) == Some(current_tick)
            && !gated(self, gate::TIMER)
        {
            self.periph.timer.step(current_tick);
        }

        // Wire transitions precede IRQ settle, so RX, TX, and RT changes
        // become visible to the NVIC on the same virtual tick.
        if self.periph.uart0.next_wire_due() <= time.0
            || self.periph.uart1.next_wire_due() <= time.0
        {
            self.step_uart(time.0);
        }

        // ADC: due when a conversion completes now or earlier.
        if let Some(due) = self.periph.adc.next_due()
            && due <= time
        {
            self.periph.adc.step(time);
        }

        if let Some(due) = self.periph.rtc.next_due()
            && due <= time
        {
            if std::mem::take(&mut self.effects.rtc_lazy) {
                self.periph.rtc.advance_to(time);
            } else {
                self.periph.rtc.step(time);
            }
        }

        // PWM: advance enabled slices each system tick. Stepping is the
        // state-machine half (counter + wrap IRQ); output levels are resolved
        // on demand in resolve_gpio().
        //
        // For B-pin driven DIVMODEs, the SoC layer is responsible for sampling
        // the B-channel input pin (GPIO 2*slice + 1) and forwarding it via
        // observe_b_pin BEFORE step: in BHigh mode this gates the divided
        // clock; in BRising/BFalling modes the transition itself advances the
        // counter inside observe_b_pin (step is a no-op for those modes). A
        // counter edge may change a PWM-driven output pin, so mark GPIO dirty.
        if self.periph.pwm.has_any_enabled() && !gated(self, gate::PWM) {
            // This tail steps current_tick before incrementing it.
            self.periph.pwm.end_lazy(current_tick.0);
            self.observe_pwm_b_pins();
            if self.periph.pwm.needs_stepping() {
                self.periph.pwm.step();
                self.effects.gpio_dirty = true;
            }
            self.dma.pwm_wrap(self.periph.pwm.take_wraps());
        }

        // Post-step settle: runs once after all same-tick subsystems
        // have been stepped.
        //
        // 1. Re-step timer to catch alarms armed by CPU this tick.
        //    Skipped when no alarm is armed (timer.step is a no-op anyway).
        if self.periph.timer.has_armed_alarms() && !gated(self, gate::TIMER) {
            self.periph.timer.step(self.current_tick);
            self.profile.inc_timer_settles();
        }
        // 2. Merge GPIO outputs from all sources, then propagate resolved
        //    pin levels back to SIO GPIO_IN so firmware reads see the
        //    same resolved state that PIO sees.
        //    Skipped when no SIO/PIO/IO_BANK0 write occurred this step.
        self.settle_gpio();
        // 3. Reset bank ownership for the settle phase. Exception entry
        //    stacking writes participate in contention against the *other*
        //    core's stacking (both cores can take IRQs the same tick).
        // instead of bypassing contention, `enter_pending_exception`
        //    runs a stack-frame bank pre-check (8 words at new_sp..new_sp+28).
        //    If any bank is already owned by another master (typically core 0's
        //    just-completed stacking), core 1's exception entry is deferred to
        //    the next tick — the IRQ remains pending and will be retried.
        self.bus.reset_banks();
        // 4. Sync peripheral IRQ lines to NVIC, then check for pending.
        self.settle_timer_irqs();
        self.settle_dma_irqs();
        #[cfg(debug_assertions)]
        if !self.fifo_settle_requested() {
            debug_assert!(!self.sio_fifo_needs_settle());
        }
        if self.fifo_settle_requested() {
            self.settle_sio_fifo_irqs();
            self.periph.sio.fifo.clear_settle_needed();
            self.core0.scs.nvic.clear_latch_dropped();
            self.core1.scs.nvic.clear_latch_dropped();
        }
        self.settle_pio_irqs();

        self.settle_uart_irqs();
        if self.periph.i2c_bus.due() <= self.current_tick.0 {
            self.periph.sync_spi(self.current_tick.0);
            self.effects.gpio_dirty = true;
            self.settle_gpio();
            self.periph.sync_i2c(self.current_tick.0);
            if let Some(reason) = self
                .periph
                .i2c_bus
                .unsupported
                .as_ref()
                .or(self.periph.spi0.unsupported.as_ref())
                .or(self.periph.spi1.unsupported.as_ref())
                .or_else(|| self.periph.spi_bus.unsupported())
            {
                self.halted = true;
                self.halt_reason = Some(reason.clone());
            }
        }
        self.settle_spi_irqs();
        self.settle_i2c_irqs();
        self.settle_adc_irqs();
        if self.periph.usb.due <= time.0 {
            self.periph.step_usb(current_tick.0);
        }
        if self.periph.usb.irq && !gated(self, gate::USB) {
            self.set_irq_pending_both(usb::USBCTRL_IRQ);
        }
        self.settle_pwm_irqs();
        self.settle_rtc_irqs();
        #[cfg(debug_assertions)]
        self.assert_system_deadline();
        #[cfg(debug_assertions)]
        self.periph.sio.fifo.assert_irq_lines_consistent();
        debug_assert!(
            self.rom_send.is_none() || self.periph.sio.fifo.irq_lines() & 1 != 0,
            "a blocked ROM FIFO write needs line 15 high to be retried"
        );
        let watchdog_due =
            self.current_tick.0 >= self.next_system_deadline && self.dispatch_system_deadline();
        self.check_pending_irqs();
        if watchdog_due {
            self.watchdog_reset();
        }

        // Advance time by 1 tick (simplified cycle count)
        self.current_tick.advance_one();
    }

    /// Step PIO0 then PIO1, sampling the current resolved pins separately
    /// for each block. GPIO resolution happens after both have stepped.
    #[inline(always)]
    fn step_due_pio(&mut self) {
        step_due_pio_at(
            &mut self.periph,
            &self.resolved_gpio,
            &mut self.effects,
            self.current_tick,
        );
    }

    #[inline(always)]
    fn sample_strip(&mut self) {
        if !self.periph.strips.is_empty() {
            self.periph.strips.sample(
                self.periph.sys_clock.time(self.current_tick.0),
                self.periph.sio.gpio.input().into(),
            );
        }
    }
    fn settle_gpio(&mut self) {
        let dirty = self.effects.gpio_dirty;
        settle_gpio_with(
            &mut self.periph,
            &mut self.resolved_gpio,
            &mut self.effects,
            &mut self.profile,
        );
        if dirty {
            self.sample_strip();
        }
    }

    /// Run until `limit` tick or halt.
    ///
    /// Equivalent to calling [`Self::step_one`] until `limit`, but executes
    /// runs of quiet CPU ticks (see `Self::window_with`) without the
    /// full per-tick tail. Active DMA, due PIO steps, and GPIO resolution
    /// run inline as needed. `step_one` stays
    /// the reference path; `tests/batch_equivalence.rs` checks both paths.
    pub fn run_until(&mut self, limit: Tick) {
        self.run_while(limit, Tick(u64::MAX));
    }

    /// Run until the time has come or halt. The run ends at the first tick at or after it.
    pub fn run_until_time(&mut self, time: Tick) {
        self.run_while(Tick(u64::MAX), time);
    }

    /// Run until `last` or `time`, whichever comes first.
    fn run_while(&mut self, last: Tick, time: Tick) {
        let limit_at = |sys: &Self| Tick(last.0.min(sys.periph.sys_clock.tick(time.0)));
        let mut limit = limit_at(self);
        if self.lenient_mmio.is_some() {
            while self.current_tick < limit && !self.halted {
                if !(self.is_dormant() && self.wait_dormant(limit)) {
                    self.step_one();
                }
                limit = limit_at(self);
            }
            return;
        }
        // After a refused window, take `step_one` for a growing number of
        // ticks before asking again. Repeated short DMA escapes use the same
        // backoff; a UART/SPI DR transfer can otherwise reopen a window on
        // every tick. DMA-free windows retain their previous schedule.
        // Purely a performance knob: step_one is always a correct substitute.
        let mut backoff = 0u64;
        // Only host writes between calls can leave an unserviced deadline.
        // Within a call, divider zero is naturally due at every window start.
        let mut retry_at = if self
            .periph
            .rtc
            .next_due()
            .is_some_and(|due| due <= self.time())
        {
            self.current_tick.0.saturating_add(1)
        } else {
            0
        };
        let mut short_streak = 0u32;
        let mut hz = self.periph.sys_clock.hz();
        while self.current_tick < limit && !self.halted {
            if self.periph.sys_clock.hz() != hz {
                hz = self.periph.sys_clock.hz();
                limit = limit_at(self);
                continue;
            }
            // One test covers every stopped clock; the rest of the iteration
            // relies on it because only the window or step changes the gates.
            let stopped = self.is_dormant() | (self.periph.clocks.off != 0);
            if stopped
                && self.is_dormant()
                && (self.wait_dormant(limit) || self.periph.sys_clock.hz() != hz)
            {
                continue;
            }
            if self.current_tick.0 >= retry_at {
                let window = if stopped && self.gated_activity() {
                    self.gated_window(limit)
                } else {
                    self.try_batch::<false>(limit)
                };
                if let Some(short_escape) = window {
                    if short_escape {
                        short_streak += 1;
                        if short_streak >= Self::SHORT_BATCH_STREAK {
                            short_streak = 0;
                            backoff = (backoff * 2).clamp(1, Self::MAX_WINDOW_BACKOFF);
                            retry_at = self.current_tick.0 + backoff;
                        }
                    } else {
                        short_streak = 0;
                        backoff = 0;
                    }
                    continue;
                }
                short_streak = 0;
                backoff = (backoff * 2).clamp(1, Self::MAX_WINDOW_BACKOFF);
                retry_at = self.current_tick.0 + backoff;
            }
            // Dormancy was handled at the top of the loop.
            if self.step_awake().is_none() {
                break;
            }
        }
    }

    /// Upper bound (ticks) of the window-retry backoff in `run_until`.
    const MAX_WINDOW_BACKOFF: u64 = 64;
    /// DMA escape batches this short cannot amortize the window setup.
    const SHORT_BATCH_TICKS: u64 = 2;
    /// Ignore a single misaligned short batch after a retry.
    const SHORT_BATCH_STREAK: u32 = 2;

    /// Execute ticks `current_tick..end` with the CPUs followed by active
    /// DMA, due PIO steps, and GPIO resolution. CPU instructions that need
    /// post-step work finish through the full tail. A DMA transfer also ends
    /// the window after its own slot when it touches nonlocal MMIO, modifies
    /// decoded code, or asserts an enabled completion IRQ.
    ///
    /// A sleeping CPU has no bank ownership or instruction effects. With
    /// both CPUs awake, CPU0 retains priority on contended banks and CPU1
    /// must roll back on a conflict. Poll fast-forward requires CPU0 alone.
    fn run_cpu_only(&mut self, end: Tick, inline_pio: bool, inline_dma: bool) -> bool {
        let start = self.current_tick.0;
        self.batch_dma_escaped = false;
        // Monomorphised so the CPU-only loop carries no inline-peripheral checks.
        if inline_dma && self.dma_alone() {
            self.run_sleeping_dma(end);
        } else if inline_dma {
            self.run_cpu_only_ticks::<true, true>(end);
        } else if inline_pio {
            self.run_cpu_only_ticks::<true, false>(end);
        } else {
            self.run_cpu_only_ticks::<false, false>(end);
        }
        self.batched_ticks += self.current_tick.0 - start;
        self.batch_dma_escaped
    }

    /// Ticks run through the CPU-only batch path of `run_until` so far
    /// (including the tick whose instruction ended a batch). Diagnostic
    /// only: `step_one` never counts.
    pub fn batched_ticks(&self) -> u64 {
        self.batched_ticks
    }

    /// Ticks whose CPU0 instruction ran in the fused quiet-tick loop.
    pub fn fused_ticks(&self) -> u64 {
        self.fused_ticks
    }

    /// Ticks that `run_until` skipped by fast-forwarding a proven polling loop
    /// (core 0 spinning on a PIO status, SIO FIFO_ST, or TIMER time read).
    /// Diagnostic only: `step_one` never counts. These ticks are also counted
    /// in `fused_ticks`.
    pub fn poll_ff_ticks(&self) -> u64 {
        self.poll_ff_ticks
    }

    /// Number of fast-forward attempts that reused the cached proven lap
    /// instead of re-running the proof. Diagnostic only: `step_one` never
    /// counts and this never affects results.
    pub fn poll_lap_cache_hits(&self) -> u64 {
        self.poll_lap_cache.hits
    }

    /// Fused ticks with CPU1 awake, including the exiting tick.
    /// Diagnostic only: `step_one` never counts.
    pub fn fused_dual_ticks(&self) -> u64 {
        self.fused_dual_ticks
    }

    /// Ticks that left a CPU-only or fused batch through the slow path.
    pub fn batch_exits(&self) -> u64 {
        self.batch_exits
    }

    /// Number of dirty-code flushes before instruction fetches.
    pub fn code_cache_flushes(&self) -> u64 {
        self.code_cache_flushes
    }

    /// Whether `core` (0 or 1) has begun exception entry on a contended
    /// tick and is stalled until stacking completes (see
    /// `enter_pending_exception`). Diagnostic only.
    pub fn is_exception_entry_pending(&self, core: usize) -> bool {
        self.pending_exception_entry[core]
    }

    /// Run each quiet tick in CPU0 → CPU1 → DMA → PIO0 → PIO1 → GPIO order
    /// when inline peripherals are required. Both cores share one IRQ probe
    /// per tick, even when one sleeps.
    #[inline(always)]
    fn run_cpu_only_ticks<const INLINE_PIO: bool, const INLINE_DMA: bool>(&mut self, end: Tick) {
        // step_one resets bank ownership at the start of every tick and again
        // in its settle phase (nothing writes SRAM in between on a quiet
        // tick), so resetting at the window start and after each quiet tick
        // leaves the same tracker state, and each tick's CPU0 → CPU1
        // contention is evaluated against a fresh tracker.
        self.bus.reset_banks();
        // Core 1 can only be launched by a SIO FIFO write (MMIO), which
        // ends the batch, so its run state is fixed for the window.
        let core1_running = self.core1.is_running();
        while self.current_tick < end {
            debug_assert_eq!(
                core1_running,
                self.core1.is_running(),
                "core 1 run state changed inside a CPU-only batch"
            );
            if !self.core0.is_parked() && self.core1.is_parked() {
                if self.poll_ff_armed {
                    if INLINE_DMA {
                        // Active DMA always implies inline PIO, so INLINE_PIO is true.
                        if self.run_single_quiet::<0, true, true, true, false>(end) {
                            return;
                        }
                    } else if INLINE_PIO {
                        if self.run_single_quiet::<0, true, false, true, false>(end) {
                            return;
                        }
                    } else if self.run_single_quiet::<0, false, false, true, false>(end) {
                        return;
                    }
                } else {
                    let window_ended =
                        self.run_single_quiet::<0, INLINE_PIO, INLINE_DMA, false, false>(end);
                    // An unarmed inline-DMA window arms here, not inside the
                    // loop function: the check there changed the unarmed
                    // inline-DMA loop's codegen (+0.7 to +1.1% Ir/tick on
                    // workloads that never poll). Performance only.
                    if INLINE_DMA && self.effects.poll_hint {
                        self.poll_ff_armed = true;
                    }
                    if window_ended {
                        return;
                    }
                }
                continue;
            }
            if core1_running && !self.core1.is_sleeping() {
                // Both cores' IRQ, exception and SysTick barriers exclude wakes
                // until a DMA escape or instruction exit. SEV/FIFO exits leave
                // only CPU1's slot after CPU0, and no CPU slot after CPU1.
                let window_ended = if self.core0.is_parked() {
                    self.run_single_quiet::<1, INLINE_PIO, INLINE_DMA, false, false>(end)
                } else {
                    self.run_dual_quiet::<INLINE_PIO, INLINE_DMA>(end)
                };
                if window_ended {
                    return;
                }
                continue;
            }
            if self.run_generic_ticks::<INLINE_PIO, INLINE_DMA, false>(end) {
                return;
            }
        }
    }

    #[cold]
    fn window_attention<const P: bool, const D: bool>(&mut self, end: Tick) -> Option<bool> {
        self.flush_dirty();
        if self.bus.attention() == 0 {
            None
        } else if self.bus.protected(0) && !self.core0.is_parked() && self.core1.is_parked() {
            let done = self.run_single_quiet::<0, P, D, false, true>(end);
            // Checked reads must not arm the poll fast-forward, which knows no MPU.
            self.effects.poll_hint = false;
            debug_assert_eq!(self.bus.attention() & 30, self.protection_bits());
            Some(done)
        } else {
            Some(self.run_generic_ticks::<P, D, false>(end))
        }
    }

    #[inline(never)]
    fn run_generic_ticks<const INLINE_PIO: bool, const INLINE_DMA: bool, const GATED: bool>(
        &mut self,
        end: Tick,
    ) -> bool {
        let core1_running = self.core1.is_running();
        let sleep = (self.core0.is_parked(), self.core1.is_sleeping());
        let protected = self.bus.attention() & !1 != 0;
        while self.current_tick < end {
            self.profile.inc_total_steps();
            if !INLINE_PIO && self.core0.is_parked() && self.core1.is_parked() {
                // Every running core sleeps and nothing inside the window
                // can wake one: an actionable NVIC pending bit is excluded
                // by the window, SEV needs an awake core, and FIFO events
                // need MMIO. Skip straight to the window end.
                // (total_steps for this first tick is already counted.)
                self.count_quiet_tick_probes();
                for _ in 1..end.0 - self.current_tick.0 {
                    self.profile.inc_total_steps();
                    self.count_quiet_tick_probes();
                }
                if GATED {
                    self.periph.defer(
                        self.periph.clocks.off,
                        self.current_tick.0,
                        end.0 - self.current_tick.0,
                    );
                }
                self.current_tick = end;
                return true;
            }
            // `batch_break` covers the whole tick: CPU0's break ends the
            // tick through the tail *including* CPU1's instruction (as in
            // step_one), and CPU1 only runs on a tick CPU0 did not break.
            self.effects.batch_break = false;
            if !self.core0.is_parked() {
                self.step_cpu(0);
                if self.effects.waits_for_input {
                    return true;
                }
                if self.effects.batch_break {
                    self.batch_exits += 1;
                    self.tick_body::<false, true>();
                    return true;
                }
            }
            // Re-read the sleep state: CPU0's SEV this tick wakes CPU1.
            if core1_running && !self.core1.is_sleeping() {
                self.step_cpu(1);
                if self.effects.batch_break {
                    self.batch_exits += 1;
                    self.tick_body::<false, false>();
                    return true;
                }
            }
            // An instruction that breaks the batch took tick_body above,
            // including this tick's DMA and PIO steps. Only quiet ticks run
            // those steps inline.
            if INLINE_DMA && self.dma.has_active_channels() && self.step_inline_dma().escape {
                self.batch_dma_escaped = true;
                self.batch_exits += 1;
                self.tick_tail();
                return true;
            }
            // A gate write takes the full tail with the new mask.
            if GATED {
                self.periph
                    .defer(self.periph.clocks.off, self.current_tick.0, 1);
            }
            if INLINE_PIO {
                self.step_due_pio();
                self.settle_gpio();
            }
            self.count_quiet_tick_probes();
            self.bus.reset_banks();
            self.current_tick.advance_one();
            if sleep != (self.core0.is_parked(), self.core1.is_sleeping())
                || (protected && self.bus.attention() & !1 == 0)
            {
                return false;
            }
        }
        true
    }

    /// Run the sole awake CPU with one bus view. A tick requiring post-step
    /// processing leaves the view before using the shared `step_cpu` tail.
    /// `POLL_FF` adds the polling fast-forward call site only once a previous
    /// window has actually seen a pollable PIO status, core 0 FIFO_ST, or
    /// TIMER time read; the false instantiation is the original loop with no
    /// per-tick fast-forward work. With inline DMA the fast-forward replays
    /// each DMA slot and PIO step in the skipped range and returns the
    /// updated DMA slot; with inline PIO but no DMA it runs with `next_pio`
    /// from PIO only, and without inline PIO it runs with
    /// `next_pio == u64::MAX`.
    #[inline(never)]
    fn run_single_quiet<
        const CORE: usize,
        const INLINE_PIO: bool,
        const INLINE_DMA: bool,
        const POLL_FF: bool,
        const CHECKED: bool,
    >(
        &mut self,
        end: Tick,
    ) -> bool
    where
        for<'a> QuietBus<'a>: protection::CpuView<'a, CHECKED>,
    {
        use protection::CpuView;

        debug_assert_eq!(self.bus.attention() & 30, self.protection_bits());
        if !CHECKED
            && self.bus.attention() != 0
            && let Some(done) = self.window_attention::<INLINE_PIO, INLINE_DMA>(end)
        {
            return done;
        }
        let attention = if CHECKED { self.bus.attention() } else { 0 };
        let (tick, slow_result, dma_escaped) = {
            let (core, _other, master) = if CORE == 0 {
                (&mut self.core0, &self.core1, &MasterId::Cpu0)
            } else {
                (&mut self.core1, &self.core0, &MasterId::Cpu1)
            };
            let fused_ticks = if CORE == 0 {
                &mut self.fused_ticks
            } else {
                &mut self.fused_dual_ticks
            };
            let (cpu, nvic, decode_cache) = core.as_parts_mut();
            let sys_bus = QuietBus {
                bus: &mut self.bus,
                nvic,
                ipsr: [cpu.ipsr; 2],
                core_id: CORE as u32,
                periph: &mut self.periph,
                dma: &mut self.dma,
                current_tick: self.current_tick,
                profile: &mut self.profile,
                effects: &mut self.effects,
            };
            let mut bus = <QuietBus as CpuView<CHECKED>>::open(sys_bus, cpu);
            let system = <QuietBus as CpuView<CHECKED>>::system;
            let decode = <QuietBus as CpuView<CHECKED>>::decode;
            let sys_bus = system(&mut bus);
            sys_bus.effects.poll_hint = false;
            sys_bus.effects.poll_timer = false;
            let mut tick = self.current_tick;
            let mut slow_result = None;
            let mut dma_escaped = false;
            let mut next_pio = if INLINE_PIO {
                pio_next_due(sys_bus.periph)
            } else {
                u64::MAX
            };
            let mut batch_dma_next = if INLINE_DMA && sys_bus.dma.has_active_channels() {
                tick.0
            } else {
                u64::MAX
            };
            if INLINE_DMA {
                next_pio = next_pio.min(batch_dma_next);
            }
            let mut quiet_gpio = INLINE_PIO.then(|| QuietGpioResolve::new(sys_bus.periph));
            // A cache miss may fetch from MMIO. Spins first reached mid-window
            // can wait for the next window to avoid a per-instruction check.
            // Keep short poll windows cheap. A later spin after polling arms
            // just runs normally without the shortcut.
            let idle_spin = !CHECKED
                && !POLL_FF
                && INLINE_PIO
                && !INLINE_DMA
                && matches!(
                    decode_cache.lookup(cpu.pc),
                    Some((DecodedInsn::BranchUncond { imm11: -4 }, _))
                );
            // One normal tick establishes bank ownership and the initial PIO sample.
            let loop_end = if idle_spin && tick < end {
                Tick(tick.0 + 1)
            } else {
                end
            };
            // A batch break always exits before the next instruction.
            sys_bus.effects.batch_break = false;
            // A second master can only start through MMIO, which exits the window.
            let track = sys_bus.bus.contention_enabled();
            if !INLINE_DMA {
                sys_bus.bus.set_contention_enabled(false);
            }
            while tick < loop_end {
                let sys_bus = system(&mut bus);
                #[cfg(debug_assertions)]
                {
                    let (nvic0, nvic1) = if CORE == 0 {
                        (&sys_bus.nvic.nvic, &_other.scs.nvic)
                    } else {
                        (&_other.scs.nvic, &sys_bus.nvic.nvic)
                    };
                    debug_assert!(
                        Self::fifo_settle_requested_for(&sys_bus.periph.sio.fifo, nvic0, nvic1)
                            || !Self::sio_fifo_needs_settle_for(
                                sys_bus.periph.sio.fifo.irq_lines(),
                                nvic0,
                                nvic1,
                                CORE == 1 || _other.is_running(),
                            )
                    );
                    // DMA follows the CPUs. With CPU0 asleep CPU1 cannot
                    // stall, so it needs no rollback snapshot.
                    debug_assert!(CORE == 0 || !sys_bus.bus.has_prior_sram_owner());
                }
                if INLINE_DMA {
                    debug_assert_eq!(sys_bus.bus.attention(), attention);
                }
                if INLINE_PIO {
                    debug_assert_eq!(
                        next_pio,
                        if INLINE_DMA {
                            pio_next_due(sys_bus.periph).min(batch_dma_next)
                        } else {
                            pio_next_due(sys_bus.periph)
                        }
                    );
                }
                sys_bus.profile.inc_total_steps();
                sys_bus.profile.inc_cpu_steps();
                sys_bus.current_tick = tick;
                let (insn, width, full) = match decode(&mut bus, decode_cache, cpu, master) {
                    Ok(decoded) => decoded,
                    Err(e) => {
                        slow_result = Some(Err(e));
                        break;
                    }
                };
                let rollback = (CHECKED && full).then(|| TransferRollback::new(cpu, insn));
                if let Err(e) = execute::execute_decoded(cpu, &mut bus, master, insn, width) {
                    if let Some(rollback) = rollback {
                        rollback.on_error(cpu, &e);
                    }
                    slow_result = Some(Err(e));
                    break;
                }
                let sys_bus = system(&mut bus);
                debug_assert!(full || !sys_bus.effects.batch_break);
                if full
                    && (sys_bus.effects.batch_break
                        | (sys_bus.effects.cpu_flags != 0)
                        | (sys_bus.bus.attention() != attention)
                        | (cpu.requests != 0))
                {
                    slow_result = Some(Ok(()));
                    break;
                }
                let poll_hint = POLL_FF && full && sys_bus.effects.poll_hint;
                if INLINE_DMA && batch_dma_next == u64::MAX {
                    debug_assert!(
                        sys_bus
                            .dma
                            .peek_inline(|treq| dreq_asserted(sys_bus.periph, treq))
                            .is_none()
                    );
                }
                if INLINE_PIO && next_pio == tick.0 {
                    if INLINE_DMA && batch_dma_next == tick.0 {
                        let outcome = step_dma_with(
                            sys_bus.bus,
                            sys_bus.periph,
                            sys_bus.dma,
                            sys_bus.effects,
                            sys_bus.profile,
                            tick,
                        );
                        if outcome.escape {
                            dma_escaped = true;
                            break;
                        }
                        batch_dma_next = if outcome.transferred || outcome.stalled {
                            tick.0 + 1
                        } else {
                            u64::MAX
                        };
                    }
                    let pio_due = !INLINE_DMA || pio_next_due(sys_bus.periph) == tick.0;
                    if pio_due {
                        if sys_bus.periph.pio0.next_due_or_max() == tick.0 {
                            sys_bus
                                .periph
                                .pio0
                                .step(tick, gpio_pin_level_of(&self.resolved_gpio));
                        }
                        if sys_bus.periph.pio1.next_due_or_max() == tick.0 {
                            sys_bus
                                .periph
                                .pio1
                                .step(tick, gpio_pin_level_of(&self.resolved_gpio));
                        }
                        if !INLINE_DMA {
                            next_pio = pio_next_due(sys_bus.periph);
                        }
                        quiet_gpio.as_mut().unwrap().settle(
                            sys_bus.periph,
                            &mut self.resolved_gpio,
                            sys_bus.profile,
                            tick,
                        );
                        debug_assert!(!sys_bus.effects.gpio_dirty);
                    }
                    if INLINE_DMA
                        && pio_due
                        && batch_dma_next == u64::MAX
                        && sys_bus.dma.has_active_channels()
                    {
                        batch_dma_next = tick.0 + 1;
                    }
                    if INLINE_DMA {
                        next_pio = pio_next_due(sys_bus.periph).min(batch_dma_next);
                    }
                }
                if sys_bus.periph.timer.has_armed_alarms() {
                    sys_bus.profile.inc_timer_settles();
                }
                sys_bus.profile.inc_irq_checks();
                if INLINE_DMA {
                    sys_bus.bus.reset_banks();
                }
                tick.advance_one();
                if INLINE_DMA && sys_bus.bus.attention() != attention {
                    break;
                }
                // Polling fast-forward (DESIGN.md §12.1). Only in armed
                // windows: a call site costs the loop several Ir/tick even
                // when no firmware ever polls. Inline-DMA windows replay the
                // DMA slots and PIO steps in the skipped range.
                if poll_hint {
                    sys_bus.effects.poll_hint = false;
                    // Too little time for any poll proof, including later reads in this window.
                    if end.0 - tick.0 < POLL_FF_MIN_TICKS {
                        continue;
                    }
                    // Without inline PIO no PIO step can run in the skipped
                    // ticks, so the fast-forward never uses this state.
                    let quiet = if INLINE_PIO {
                        quiet_gpio.unwrap()
                    } else {
                        QuietGpioResolve::new(sys_bus.periph)
                    };
                    let ff = if INLINE_DMA {
                        poll_fast_forward::<true>(
                            cpu,
                            &*decode_cache,
                            sys_bus,
                            &mut self.resolved_gpio,
                            quiet,
                            next_pio,
                            batch_dma_next,
                            tick,
                            end,
                            &mut self.poll_ff_backoff,
                            &mut self.poll_lap_cache,
                        )
                    } else {
                        poll_fast_forward::<false>(
                            cpu,
                            &*decode_cache,
                            sys_bus,
                            &mut self.resolved_gpio,
                            quiet,
                            next_pio,
                            u64::MAX,
                            tick,
                            end,
                            &mut self.poll_ff_backoff,
                            &mut self.poll_lap_cache,
                        )
                    };
                    if let Some(stop) = ff {
                        let skipped = stop.tick.0 - tick.0;
                        self.poll_ff_ticks += skipped;
                        tick = stop.tick;
                        next_pio = stop.next_pio;
                        if INLINE_DMA {
                            batch_dma_next = stop.batch_dma_next;
                        }
                        quiet_gpio = INLINE_PIO.then_some(stop.quiet_gpio);
                        if INLINE_DMA && stop.code_dirty {
                            break;
                        }
                    }
                }
            }
            if !INLINE_DMA {
                system(&mut bus).bus.set_contention_enabled(track);
            }
            if idle_spin && tick == loop_end && tick < end {
                idle_spin_fast_forward(
                    system(&mut bus),
                    &mut self.resolved_gpio,
                    quiet_gpio.unwrap(),
                    next_pio,
                    tick,
                    end,
                );
                // A cached self-branch cannot raise effects or arm polling.
                *fused_ticks += end.0 - self.current_tick.0;
                self.current_tick = end;
                return true;
            }
            // Slow exits leave the current tick for the shared tail.
            *fused_ticks +=
                tick.0 - self.current_tick.0 + u64::from(slow_result.is_some() || dma_escaped);
            (tick, slow_result, dma_escaped)
        };
        // Arm once per unarmed fused window, never per tick: from the next
        // window on, the fast-forward call site is compiled in. This is a
        // performance decision only; both instantiations produce the same CPU
        // and peripheral state. Inline-DMA windows arm in
        // `run_cpu_only_ticks` instead (see there).
        if !CHECKED && CORE == 0 && !POLL_FF && !INLINE_DMA && self.effects.poll_hint {
            self.poll_ff_armed = true;
        }
        self.current_tick = tick;
        if INLINE_DMA && dma_escaped {
            self.batch_dma_escaped = true;
            self.batch_exits += 1;
            self.tick_tail();
            return true;
        }
        if let Some(result) = slow_result {
            if self.effects.waits_for_input {
                return true;
            }
            self.batch_exits += 1;
            self.finish_cpu_step::<CHECKED>(CORE, result);
            if self.effects.batch_break {
                if CORE == 0 {
                    self.tick_body::<false, true>();
                } else {
                    self.tick_body::<false, false>();
                }
                return true;
            }
            if INLINE_PIO {
                if INLINE_DMA && self.dma.has_active_channels() && self.step_inline_dma().escape {
                    self.batch_dma_escaped = true;
                    self.tick_tail();
                    return true;
                }
                self.step_due_pio();
                self.settle_gpio();
            }
            self.count_quiet_tick_probes();
            self.bus.reset_banks();
            self.current_tick.advance_one();
        }
        false
    }

    /// CPU0 then CPU1 with one bus view and a dedicated interpreter site per core.
    /// DMA and due PIO run after both cores. Sleep state stays fixed until an
    /// instruction needs post-processing.
    ///
    /// Three instantiations: (PIO, DMA) = (false, false), (true, false),
    /// and (true, true). The DMA slot stays out of the interpreter body.
    #[inline(never)]
    fn run_dual_quiet<const INLINE_PIO: bool, const INLINE_DMA: bool>(
        &mut self,
        end: Tick,
    ) -> bool {
        let inline_pio = INLINE_PIO;
        let inline_dma = INLINE_DMA;
        debug_assert_eq!(self.bus.attention() & 30, self.protection_bits());
        if self.bus.attention() != 0
            && let Some(done) = self.window_attention::<INLINE_PIO, INLINE_DMA>(end)
        {
            return done;
        }
        debug_assert!(!self.core0.is_sleeping() && !self.core1.is_sleeping());
        let (tick, slow, dma_escaped) = {
            let (cpu0, nvic0, cache0) = self.core0.as_parts_mut();
            let (cpu1, nvic1, cache1) = self.core1.as_parts_mut();
            // Swap references at each core boundary, including sleeping cores.
            // Every complete tick leaves the bus bound to CPU1 again.
            let mut next_nvic = nvic0;
            let mut sys_bus = QuietBus {
                bus: &mut self.bus,
                nvic: nvic1,
                ipsr: [cpu0.ipsr, cpu1.ipsr],
                core_id: 1,
                periph: &mut self.periph,
                dma: &mut self.dma,
                current_tick: self.current_tick,
                profile: &mut self.profile,
                effects: &mut self.effects,
            };
            let mut tick = self.current_tick;
            let mut slow = None;
            let mut dma_escaped = false;
            let mut next_pio = if inline_pio {
                pio_next_due(sys_bus.periph)
            } else {
                u64::MAX
            };
            let mut batch_dma_next = if inline_dma && sys_bus.dma.has_active_channels() {
                tick.0
            } else {
                u64::MAX
            };
            if inline_dma {
                next_pio = next_pio.min(batch_dma_next);
            }
            let mut quiet_gpio = inline_pio.then(|| QuietGpioResolve::new(sys_bus.periph));

            // Quiet instructions cannot set batch_break; a full instruction or
            // fetch that sets it exits below, including on CPU1 rollback.
            sys_bus.effects.batch_break = false;
            'ticks: while tick < end {
                #[cfg(debug_assertions)]
                debug_assert!(
                    Self::fifo_settle_requested_for(
                        &sys_bus.periph.sio.fifo,
                        &next_nvic.nvic,
                        &sys_bus.nvic.nvic,
                    ) || !Self::sio_fifo_needs_settle_for(
                        sys_bus.periph.sio.fifo.irq_lines(),
                        &next_nvic.nvic,
                        &sys_bus.nvic.nvic,
                        true,
                    )
                );
                if INLINE_DMA {
                    debug_assert!(sys_bus.bus.attention() == 0);
                }
                if inline_pio {
                    debug_assert_eq!(next_pio, pio_next_due(sys_bus.periph).min(batch_dma_next));
                }
                sys_bus.profile.inc_total_steps();
                sys_bus.current_tick = tick;
                // Expand two monomorphic execute sites without per-core indexing
                // or tuples of references. Only CPU1 expands the snapshot code.
                macro_rules! step_core {
                    ($core:literal, $master:expr, $cpu:ident, $cache:ident $(, $saved:ident)?) => {
                        'core: {
                            sys_bus.core_id = $core;
                            sys_bus.profile.inc_cpu_steps();
                            let master = $master;
                            let (insn, width, full) =
                                match cached_decode($cache, $cpu, &mut sys_bus, &master) {
                                    Ok(decoded) => decoded,
                                    Err(e) => {
                                        slow = Some(($core, Some(Err(e))));
                                        break 'ticks;
                                    }
                                };
                            $(
                                // Only full instructions can write SRAM. DMA runs after
                                // both CPUs, so CPU0 is the only possible prior owner.
                                // Keep the clone local so rollback only carries a reference.
                                let mut $saved;
                                let snapshot = if full && sys_bus.bus.has_prior_sram_owner() {
                                    $saved = $cpu.clone();
                                    Some(&mut $saved)
                                } else {
                                    None
                                };
                            )?
                            if let Err(e) = execute::execute_decoded(
                                $cpu, &mut sys_bus, &master, insn, width,
                            ) {
                                $(
                                    if let Some($saved) = snapshot
                                        && sys_bus.bus.was_stalled(&master)
                                    {
                                        std::mem::swap($cpu, $saved);
                                        sys_bus.profile.inc_cpu_stalls();
                                        sys_bus.effects.cpu_flags = 0;
                                        if sys_bus.effects.batch_break
                                            || sys_bus.bus.attention() != 0
                                        {
                                            slow = Some(($core, None));
                                            break 'ticks;
                                        }
                                        break 'core;
                                    }
                                )?
                                slow = Some(($core, Some(Err(e))));
                                break 'ticks;
                            }
                            $(
                                debug_assert!(
                                    full || !sys_bus.bus.was_stalled(&master),
                                    "quiet CPU1 instruction stalled without rollback snapshot"
                                );
                                if let Some($saved) = snapshot
                                    && sys_bus.bus.was_stalled(&master)
                                {
                                    std::mem::swap($cpu, $saved);
                                    sys_bus.profile.inc_cpu_stalls();
                                    sys_bus.effects.cpu_flags = 0;
                                    // Partial writes, ownership and code dirtiness persist.
                                    // None means rollback: skip finish_cpu_step entirely.
                                    if sys_bus.effects.batch_break || sys_bus.bus.attention() != 0 {
                                        slow = Some(($core, None));
                                        break 'ticks;
                                    }
                                    break 'core;
                                }
                            )?
                            if full
                                && (sys_bus.effects.batch_break
                                        || sys_bus.effects.cpu_flags != 0
                                        || sys_bus.bus.attention() != 0
                                        || $cpu.requests != 0)
                            {
                                slow = Some(($core, Some(Ok(()))));
                                break 'ticks;
                            }
                            // Also uses this label in the CPU0 expansion.
                            break 'core;
                        }
                    };
                }
                std::mem::swap(&mut sys_bus.nvic, &mut next_nvic);
                step_core!(0, MasterId::Cpu0, cpu0, cache0);
                std::mem::swap(&mut sys_bus.nvic, &mut next_nvic);
                step_core!(1, MasterId::Cpu1, cpu1, cache1, saved_cpu1);
                if inline_dma && batch_dma_next == u64::MAX {
                    debug_assert!(
                        sys_bus
                            .dma
                            .peek_inline(|treq| dreq_asserted(sys_bus.periph, treq))
                            .is_none()
                    );
                }
                if inline_pio && next_pio == tick.0 {
                    if inline_dma
                        && batch_dma_next == tick.0
                        && step_dual_dma_slot(
                            sys_bus.bus,
                            sys_bus.periph,
                            sys_bus.dma,
                            sys_bus.effects,
                            sys_bus.profile,
                            tick,
                            &mut batch_dma_next,
                        )
                    {
                        dma_escaped = true;
                        break;
                    }
                    let pio_due = !inline_dma || pio_next_due(sys_bus.periph) == tick.0;
                    if pio_due {
                        if sys_bus.periph.pio0.next_due_or_max() == tick.0 {
                            sys_bus
                                .periph
                                .pio0
                                .step(tick, gpio_pin_level_of(&self.resolved_gpio));
                        }
                        if sys_bus.periph.pio1.next_due_or_max() == tick.0 {
                            sys_bus
                                .periph
                                .pio1
                                .step(tick, gpio_pin_level_of(&self.resolved_gpio));
                        }
                        if !inline_dma {
                            next_pio = pio_next_due(sys_bus.periph);
                        }
                        quiet_gpio.as_mut().unwrap().settle(
                            sys_bus.periph,
                            &mut self.resolved_gpio,
                            sys_bus.profile,
                            tick,
                        );
                        debug_assert!(!sys_bus.effects.gpio_dirty);
                    }
                    if inline_dma
                        && pio_due
                        && batch_dma_next == u64::MAX
                        && sys_bus.dma.has_active_channels()
                    {
                        batch_dma_next = tick.0 + 1;
                    }
                    if inline_dma {
                        next_pio = pio_next_due(sys_bus.periph).min(batch_dma_next);
                    }
                }
                if sys_bus.periph.timer.has_armed_alarms() {
                    sys_bus.profile.inc_timer_settles();
                }
                sys_bus.profile.inc_irq_checks();
                sys_bus.bus.reset_banks();
                tick.advance_one();
                if INLINE_DMA && sys_bus.bus.attention() != 0 {
                    break;
                }
            }
            debug_assert_eq!(cpu0.ipsr, sys_bus.ipsr[0]);
            debug_assert_eq!(cpu1.ipsr, sys_bus.ipsr[1]);
            (tick, slow, dma_escaped)
        };
        // A slow exit or DMA escape leaves the last tick to the shared tail.
        self.fused_dual_ticks +=
            tick.0 - self.current_tick.0 + u64::from(slow.is_some() || dma_escaped);
        self.current_tick = tick;
        if INLINE_DMA && dma_escaped {
            self.batch_dma_escaped = true;
            self.batch_exits += 1;
            self.tick_tail();
            return true;
        }
        if let Some((core, result)) = slow {
            self.batch_exits += 1;
            if let Some(result) = result {
                self.finish_cpu_step::<false>(core, result);
            }
            if core == 0 {
                if self.effects.batch_break {
                    self.tick_body::<false, true>();
                    return true;
                }
                // SEV may have woken CPU1. step_cpu also flushes code changed
                // by CPU0 before CPU1 fetches on this same tick.
                if !self.core1.is_sleeping() {
                    self.step_cpu(1);
                }
            }
            if self.effects.batch_break {
                self.tick_body::<false, false>();
                return true;
            }
            if inline_pio {
                if inline_dma && self.dma.has_active_channels() && self.step_inline_dma().escape {
                    self.batch_dma_escaped = true;
                    self.tick_tail();
                    return true;
                }
                self.step_due_pio();
                self.settle_gpio();
            }
            self.count_quiet_tick_probes();
            self.bus.reset_banks();
            self.current_tick.advance_one();
        }
        false
    }

    /// Optional profile counters that `step_one` bumps on every quiet tick
    /// (no-ops unless the `profile` feature is on).
    #[inline(always)]
    fn count_quiet_tick_probes(&mut self) {
        #[cfg(debug_assertions)]
        debug_assert!(!self.sio_fifo_needs_settle());
        if self.periph.timer.has_armed_alarms() {
            self.profile.inc_timer_settles();
        }
        self.profile.inc_irq_checks();
    }

    // Only stopped clocks with work or a time base need a separate window.
    #[cold]
    fn gated_activity(&self) -> bool {
        let p = &self.periph;
        let off = p.clocks.off;
        off & (gate::TIMER
            | gate::RTC
            | gate::USB
            | gate::SPI0
            | gate::SPI1
            | gate::I2C0
            | gate::I2C1)
            != 0
            || off & gate::DMA != 0 && self.dma.has_active_channels()
            || off & gate::PWM != 0 && p.pwm.has_any_enabled()
            || off & gate::ADC != 0 && p.adc.next_due().is_some()
            || off & gate::PIO0 != 0 && p.pio0.next_due().is_some()
            || off & gate::PIO1 != 0 && p.pio1.next_due().is_some()
            || off & gate::UART0 != 0 && p.uart0.next_wire_due() != u64::MAX
            || off & gate::UART1 != 0 && p.uart1.next_wire_due() != u64::MAX
    }

    #[cold]
    #[inline(never)]
    fn gated_window(&mut self, limit: Tick) -> Option<bool> {
        self.try_batch::<true>(limit)
    }

    /// Report a short DMA escape so the caller can back off between attempts.
    #[inline(always)]
    fn try_batch<const GATED: bool>(&mut self, limit: Tick) -> Option<bool> {
        let (end, inline_pio, inline_dma, spi_wired) = self.window_with::<GATED>(limit)?;
        let start = self.current_tick.0;
        let off = if GATED { self.periph.clocks.off } else { 0 };
        #[cfg(feature = "profile")]
        if self.periph.pwm.needs_stepping() {
            self.profile.begin_lazy_pwm_resolves(start);
        }
        if off & gate::PWM == 0 && self.periph.pwm.has_any_enabled() {
            self.periph.pwm.begin_lazy(start);
        }
        self.effects.rtc_lazy = off & gate::RTC == 0 && self.periph.rtc.is_active();
        let dma_escape = if !GATED {
            self.run_cpu_only(end, inline_pio, inline_dma)
        } else {
            self.bus.reset_banks();
            self.batch_dma_escaped = false;
            if inline_dma {
                self.run_generic_ticks::<true, true, true>(end);
            } else {
                self.run_generic_ticks::<false, false, true>(end);
            }
            self.batched_ticks += self.current_tick.0 - start;
            self.batch_dma_escaped
        };
        #[cfg(feature = "profile")]
        self.profile.end_lazy_pwm_resolves(self.current_tick.0);
        self.periph.pwm.end_lazy(self.current_tick.0);
        self.effects.sync_rtc(&mut self.periph, self.current_tick);
        if spi_wired {
            self.periph
                .spi_bus
                .pads(&self.periph.io_bank0, self.periph.sio.gpio.input().into());
        }
        debug_assert!(!self.periph.pwm.is_lazy());
        debug_assert!(!self.effects.rtc_lazy);
        Some(
            dma_escape
                && self.current_tick.0 - start <= Self::SHORT_BATCH_TICKS
                && self.current_tick < end,
        )
    }
    /// Initial tick limit before poll detection is armed. Correctness does not depend on it
    /// (the window already stops before every deadline); it only bounds
    /// how long the window's preconditions go unrechecked.
    const BATCH_CAP: u64 = 256;

    /// Exclusive end of the next quiet batch starting at `current_tick`,
    /// or `None` when this tick must take the full `step_one` path.
    ///
    /// The inline flag enables active DMA and, when neither PIO block has
    /// IRQ routing enabled, due PIO and GPIO resolution. The rest of the
    /// tail is inert while:
    /// - neither core 0 nor (when running) core 1 is debug-halted or
    ///   stalled mid-exception-entry;
    /// - enabled PWM B-pin DIVMODE slices refuse a window; free-running PWM
    ///   clamps the deadline to its next pad transition or wrap IRQ; DMA runs inline after both CPUs;
    /// - no GPIO re-resolve is pending (`gpio_dirty`);
    /// - `t` precedes the cached watchdog/SysTick deadline, so sleepers
    ///   can skip directly to the tick that may wake them;
    /// - no peripheral IRQ line is asserted (the settle functions would
    ///   re-pend it) and no NVIC that `check_pending_irqs` looks at has an
    ///   IRQ both pending and enabled (so it does nothing: no exception
    ///   entry or interrupt wake). A pending edge must reach WFE first.
    ///   Shared lines can stay latched on a core that never enables them;
    /// - `t` is before the next timer alarm, UART RX arrival, ADC conversion
    ///   and IRQ-enabled RTC alarm boundary; with PIO IRQ routing, also before either
    ///   block's next PIO step.
    ///
    /// SIO FIFO changes and NVIC changes block a window until the next
    /// settle. FIFO_RD, FIFO_WR, and FIFO_ST writes exit the batch;
    /// FIFO_ST polling reads leave the line unchanged. Exception entry
    /// happens after the tick tail, and exception return exits a quiet
    /// window before the next fetch in both quiet-loop variants.
    ///
    /// With PIO IRQ routing disabled, PIO IRQ/FIFO changes cannot reach NVIC.
    /// DMA readiness is checked at the start of a window and on every tick
    /// after a transfer or bank stall. When no channel is ready, only a PIO
    /// step can assert a DREQ inside the window; it rearms DMA for the next
    /// tick, since DMA precedes PIO. Quiet CPU TXF pushes and RXF pops can
    /// only deassert DREQ. Other DREQ changes occur at MMIO batch exits or
    /// UART/ADC deadline barriers. CPU observation
    /// or a routing-register change uses MMIO, ending the batch on that tick.
    /// Other conditions can likewise change only through MMIO / fault /
    /// exception return, which takes the full tail for that tick.
    #[inline(always)]
    fn window_with<const GATED: bool>(&self, limit: Tick) -> Option<(Tick, bool, bool, bool)> {
        if self.periph.clocks.bus_until > self.current_tick.0
            && (!GATED || self.dma.has_active_channels() || !self.in_deep_sleep())
        {
            return None;
        }
        let off = if GATED { self.periph.clocks.off } else { 0 };
        let spi_wired = self.periph.spi_bus.has_components();
        let inline_dma = self.dma.has_active_channels() && off & gate::DMA == 0;
        let sleeping_dma = inline_dma && self.dma_alone();
        // Sleeping DMA resolves pads after each PIO step. PWM and GPIO IRQ
        // sampling still require the full tick tail.
        if self.periph.qspi.io.bank.irq_enabled() || self.bus.attention() & 32 != 0 {
            return None;
        }
        if sleeping_dma {
            // The sleep clocks take over on the tick that ends the last transfer.
            if self.core0.scs.scb.scr() & 4 != 0 {
                return None;
            }
            if self.periph.io_bank0.irq_enabled() || self.periph.pwm.has_any_enabled() {
                return None;
            }
        } else if (spi_wired
            && self
                .periph
                .spi_bus
                .needs_precise_gpio(&self.periph.io_bank0, false))
            || self.periph.io_bank0.needs_precise_gpio()
            // E6 leaves four inputs disabled on B2. An unmuxed pin held
            // low gives PIO the same sample before and after IE filtering.
            || !self.periph.io_bank0.pads.ie
                & (!self.periph.io_bank0.func_mask(31)
                    | self.periph.io_bank0.pads.floating(0)
                    | u64::from(self.gpio_pin_level()))
                != 0
                && pio_next_due(&self.periph) != u64::MAX
        {
            return None;
        }
        #[cfg(debug_assertions)]
        self.assert_system_deadline();
        #[cfg(debug_assertions)]
        debug_assert!(self.fifo_settle_requested() || !self.sio_fifo_needs_settle());
        let nvic_busy = |nvic: &crate::nvic::Nvic| nvic.pending() & nvic.enabled() != 0;
        if self.periph.syscfg.fifo_nmi()
            || self.debug_halted[0]
            || self.pending_exception_entry[0]
            || self.core0.scs.pending_event()
            || nvic_busy(&self.core0.scs.nvic)
            || self.core0.scs.scb.pending() != 0
            || (self.core1.is_running()
                && (self.debug_halted[1]
                    || self.pending_exception_entry[1]
                    || self.core1.scs.pending_event()
                    || nvic_busy(&self.core1.scs.nvic)
                    || self.core1.scs.scb.pending() != 0))
            || self.effects.gpio_dirty
            || off & gate::PWM == 0 && self.periph.pwm.has_enabled_b_pin_divmode()
        {
            return None;
        }
        let now = self.current_tick.0;
        let clock = &self.periph.sys_clock;
        // Bound the wait for the first poll hint. Once armed, the loop
        // checks hints itself and can amortize admission over longer runs.
        let cap = if self.poll_ff_armed {
            2 * Self::BATCH_CAP
        } else {
            Self::BATCH_CAP
        };
        let mut end = limit.0.min(now.saturating_add(cap));
        if off & gate::PWM == 0
            && self.periph.pwm.has_any_enabled()
            && let Some(steps) = self
                .periph
                .pwm
                .next_event_with_dma(self.dma.pwm_mask(), self.periph.io_bank0.func_mask(4))
        {
            // end is exclusive: the event's step belongs to tick now+steps-1.
            end = end.min(now.saturating_add(steps.saturating_sub(1)));
        }

        let serial = if GATED {
            self.periph.running_serial_due(off)
        } else {
            clock
                .tick(self.periph.usb.due)
                .min(self.periph.i2c_bus.due())
        };
        end = end.min(self.next_system_deadline).min(serial);
        let pio_irq_routed =
            self.periph.pio0.has_irq_enabled() || self.periph.pio1.has_irq_enabled();
        let mut pio_due = u64::MAX;
        if off & gate::PIO0 == 0 {
            pio_due = self.periph.pio0.next_due_or_max();
        }
        if off & gate::PIO1 == 0 {
            pio_due = pio_due.min(self.periph.pio1.next_due_or_max());
        }
        if inline_dma && (GATED || !sleeping_dma) && !self.dma.can_inline() {
            return None;
        }
        let inline_pio = inline_dma || (!pio_irq_routed && pio_due != u64::MAX);
        // Gated CPU-only windows leave running PIO steps to the full tail.
        if (GATED && !inline_dma) || pio_irq_routed || (sleeping_dma && pio_due < now) {
            end = end.min(pio_due);
        }
        if off & gate::UART0 == 0 {
            end = end.min(clock.tick(self.periph.uart0.next_wire_due()));
        }
        if off & gate::UART1 == 0 {
            end = end.min(clock.tick(self.periph.uart1.next_wire_due()));
        }
        if off & gate::ADC == 0
            && let Some(due) = self.periph.adc.next_due()
        {
            end = end.min(clock.tick(due.0));
        }
        if off & gate::RTC == 0
            && let Some(due) = self.periph.rtc.irq_deadline()
        {
            end = end.min(clock.tick(due.0));
        }
        if end <= now.saturating_add(1) {
            return None;
        }
        if off & gate::TIMER == 0
            && let Some(due) = self.periph.timer.next_due(self.current_tick)
        {
            end = end.min(due.0);
        }
        // Batching a single tick saves nothing; leave it to step_one.
        if end <= now.saturating_add(1) || self.any_irq_line_asserted() {
            return None;
        }
        Some((Tick(end), inline_pio, inline_dma, spi_wired))
    }

    /// Whether a line needs a full tick before a CPU-only window.
    fn any_irq_line_asserted(&self) -> bool {
        let p = &self.periph;
        self.fifo_settle_requested()
            || (p.usb.irq && p.clocks.off & gate::USB == 0)
            || (p.timer.has_irq_enabled() && p.timer.debug_read(self.current_tick, 0x40) != 0)
            || (self.dma.has_irq_enabled() && (self.dma.ints0() | self.dma.ints1()) != 0)
            || (p.pio0.has_irq_enabled() && (p.pio0.read_reg(0x134) | p.pio0.read_reg(0x140)) != 0)
            || (p.pio1.has_irq_enabled() && (p.pio1.read_reg(0x134) | p.pio1.read_reg(0x140)) != 0)
            || (p.spi0.has_pending_interrupt() && p.clocks.off & gate::SPI0 == 0)
            || (p.spi1.has_pending_interrupt() && p.clocks.off & gate::SPI1 == 0)
            || p.uart0.has_pending_interrupt()
            || p.uart1.has_pending_interrupt()
            || (p.i2c0.has_pending_interrupt() && p.clocks.off & gate::I2C0 == 0)
            || (p.i2c1.has_pending_interrupt() && p.clocks.off & gate::I2C1 == 0)
            || (p.adc.has_irq_enabled() && p.adc.debug_read(0x20) != 0)
            || (p.pwm.has_irq_enabled() && p.pwm.read(0xB0) != 0)
            || (p.rtc.has_irq_enabled() && p.rtc.debug_read(0x2C) != 0)
    }

    /// Run until `limit` tick or halt, calling `observer` after each step.
    ///
    /// The observer sees the state after the full step (CPU execution,
    /// timer settle, IRQ arbitration, tick+1). This is the "post_step" point.
    pub fn run_until_with<F>(&mut self, limit: Tick, mut observer: F)
    where
        F: FnMut(&Rp2040System),
    {
        while self.current_tick < limit && !self.halted {
            if self.step_one().is_none() {
                break;
            }
            observer(self);
        }
    }

    fn step_cpu(&mut self, core_id: usize) {
        debug_assert_eq!(self.bus.attention() & 30, self.protection_bits());
        if self.bus.attention() != 0 || self.periph.clocks.bus_until > self.current_tick.0 {
            self.step_attention(core_id);
        } else {
            self.step_inner::<false, false>(core_id);
        }
    }

    #[cold]
    fn fetch_blocked(&mut self, core_id: usize) -> bool {
        if self.periph.busctrl.stalled(core_id, self.current_tick.0) {
            return true;
        }
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        let pc = core.cpu.pc;
        if self.periph.busctrl.active() {
            // Route fetches through the same bus as data while arbitration is visible.
            core.as_parts_mut()
                .2
                .invalidate_range(pc, pc.saturating_add(2));
        }
        if self.periph.clocks.blocked & gate::infra(pc) != 0
            || self
                .periph
                .syscfg
                .memory
                .blocked::<false>(pc, self.current_tick.0)
        {
            self.halted = true;
            self.halt_reason = Some(format!(
                "instruction fetch from memory without a clock, in reset or powered down at {pc:#x}"
            ));
            return true;
        }
        false
    }

    #[cold]
    #[inline(never)]
    fn step_attention(&mut self, core_id: usize) {
        let watch = self.periph.clocks.bus_until > self.current_tick.0;
        if watch && self.fetch_blocked(core_id) {
            return;
        }
        if self.bus.attention() & 32 != 0 {
            if self.periph.qspi.resume[core_id] > self.current_tick.0 {
                return;
            }
            self.bus.set_xip_wait(
                self.periph
                    .qspi
                    .resume
                    .iter()
                    .any(|&end| end > self.current_tick.0),
            );
        }
        if self.bus.is_code_dirty() {
            self.flush_dirty();
        }
        match (self.bus.protected(core_id), watch) {
            (true, true) => self.step_inner::<true, true>(core_id),
            (true, false) => self.step_inner::<true, false>(core_id),
            (false, true) => self.step_inner::<false, true>(core_id),
            (false, false) => self.step_inner::<false, false>(core_id),
        }
    }

    #[inline(always)]
    fn step_inner<const CHECKED: bool, const WATCH: bool>(&mut self, core_id: usize) {
        self.profile.inc_cpu_steps();
        let master_id = if core_id == 0 {
            MasterId::Cpu0
        } else {
            MasterId::Cpu1
        };

        // --- Snapshot (CPU1 only) ---
        // CPU0 always wins bank ownership, so only CPU1 can be stalled.
        // CPU1 may retry after SRAM contention, before exception return processing.
        // Bank ownership is NOT snapshotted: partial writes persist in SRAM, so
        // their bank ownership must be kept to prevent DMA from overwriting them.
        let snapshot = if core_id != 0 && self.bus.has_prior_sram_owner() {
            Some(self.core1.cpu.clone())
        } else {
            None
        };

        // Destructure per-core state into disjoint borrows.
        let (cpu, nvic, decode_cache) = if core_id == 0 {
            self.core0.as_parts_mut()
        } else {
            self.core1.as_parts_mut()
        };

        // NOTE: effects.cpu_flags is NOT reset here — the tail (or the
        // rollback path) consumes and clears it, so it is 0 on entry.
        let result = {
            let mut sys_bus = CpuBus::<WATCH> {
                bus: &mut self.bus,
                nvic,
                ipsr: [cpu.ipsr; 2],
                core_id: core_id as u32,
                periph: &mut self.periph,
                dma: &mut self.dma,
                current_tick: self.current_tick,
                profile: &mut self.profile,
                effects: &mut self.effects,
            };
            if CHECKED {
                protection::step(decode_cache, cpu, sys_bus, &master_id)
            } else {
                match cached_decode(decode_cache, cpu, &mut sys_bus, &master_id) {
                    Ok((insn, width, _full)) => {
                        execute::execute_decoded(cpu, &mut sys_bus, &master_id, insn, width)
                    }
                    Err(e) => Err(e),
                }
            }
        };

        // --- Contention check (CPU1 only, right after instruction execution) ---
        // Check BEFORE processing EXC_RETURN, WFE/SEV, or FIFO
        // events so that none of those side effects take place on a stalled tick.
        //
        // Known limitation: write-only bank tracking means reads (including
        // instruction fetch) don't participate in contention. This is correct
        // for our tick-based model with deterministic execution order.
        //
        // Contended SRAM writes are suppressed at the bus level (ArbitratedBus
        // checks bank ownership before performing the write). Multi-write
        // instructions (PUSH/STM) that hit a contended bank on a later word
        // will have earlier non-contended words already written to SRAM, but
        // the contended word is suppressed. On retry, all words are re-written
        // with identical values (CpuState was restored), so the net effect is
        // correct. Non-contended bank ownership is preserved to prevent DMA
        // from accessing those banks this tick.
        if let Some(cpu_snap) = snapshot
            && self.bus.was_stalled(&master_id)
        {
            // Rollback restores the instruction state before post-step effects.
            // Bank ownership is NOT restored — non-contended writes to other
            // banks may have succeeded and their ownership must be kept.
            self.core1.cpu = cpu_snap;
            self.profile.inc_cpu_stalls();
            // Successful writes on other banks persist. ArbitratedBus keeps
            // their dirty signal for the next fetch.
            // Clear ALL effect bits: a pending FIFO event is dropped on a
            // stalled tick (the retried instruction re-fires it), matching
            // the pre-flag behavior of resetting events at step start.
            self.effects.cpu_flags = 0;
            return; // Skip all post-execution processing
        }

        self.finish_cpu_step::<CHECKED>(core_id, result);
    }

    #[cold]
    #[inline(never)]
    fn retry_unmapped_cpu_step(
        &mut self,
        core_id: usize,
        error: execute::CpuError,
    ) -> Result<(), execute::CpuError> {
        let execute::CpuError::BusError(BusError::Unmapped { address }) = error else {
            return Err(error);
        };
        let checked = self.bus.protected(core_id);
        // The checked step has already offered this address to the MPU.
        let scs_window = !checked && in_scs_fallback(address);
        if self.lenient_mmio.is_none() && !scs_window {
            return Err(error);
        }
        let master_id = if core_id == 0 {
            MasterId::Cpu0
        } else {
            MasterId::Cpu1
        };
        let (cpu, nvic, decode_cache) = if core_id == 0 {
            self.core0.as_parts_mut()
        } else {
            self.core1.as_parts_mut()
        };
        let decoded = {
            let mut fetch_bus = SystemBus {
                bus: &mut self.bus,
                nvic: &mut *nvic,
                ipsr: [cpu.ipsr; 2],
                core_id: core_id as u32,
                periph: &mut self.periph,
                dma: &mut self.dma,
                current_tick: self.current_tick,
                profile: &mut self.profile,
                effects: &mut self.effects,
            };
            if checked {
                protection::ScsBus(fetch_bus)
                    .protected(cpu)
                    .fetch(decode_cache, cpu.pc, &master_id)
            } else {
                cached_decode(decode_cache, cpu, &mut fetch_bus, &master_id)
                    .map(|(i, w, _)| (i.clone(), w))
            }
        };
        let Ok((insn, width)) = decoded else {
            return Err(error);
        };
        // A straddling LDM with its base in the list passes this guard only if an earlier word loads the fault address into the base.
        match &insn {
            DecodedInsn::Push { register_list, lr } => {
                if address != cpu.sp() {
                    return Err(error);
                }
                let count = register_list.count_ones() + u32::from(*lr);
                let original_sp = cpu.sp().wrapping_add(count * 4);
                cpu.set_sp(original_sp);
            }
            DecodedInsn::Pop { .. } if address != cpu.sp() => return Err(error),
            DecodedInsn::Stm { rn, .. } | DecodedInsn::Ldm { rn, .. }
                if address != cpu.read_reg(*rn) =>
            {
                return Err(error);
            }
            _ => {}
        }
        let execute_bus = SystemBus {
            bus: &mut self.bus,
            nvic,
            ipsr: [cpu.ipsr; 2],
            core_id: core_id as u32,
            periph: &mut self.periph,
            dma: &mut self.dma,
            current_tick: self.current_tick,
            profile: &mut self.profile,
            effects: &mut self.effects,
        };
        let bus = protection::ScsBus(execute_bus);
        let Some(store) = self.lenient_mmio.as_mut() else {
            return execute::execute_decoded(cpu, &mut { bus }, &master_id, &insn, width);
        };
        let policy = RpPolicy {
            lookup: crate::silicon_map::slave_for_address,
            exclusive_write_success: true,
        };
        let now = self.current_tick.0;
        let (result, accessed) = if checked {
            let bus = bus.protected(cpu);
            let mut wrapper = LenientBus::new(bus, store, cpu.pc, now, policy);
            (
                execute_checked(cpu, &mut wrapper, &master_id, &insn, width),
                wrapper.accessed,
            )
        } else {
            let mut wrapper = LenientBus::new(bus, store, cpu.pc, now, policy);
            (
                execute::execute_decoded(cpu, &mut wrapper, &master_id, &insn, width),
                wrapper.accessed,
            )
        };
        debug_assert!(!accessed || !self.bus.was_stalled(&master_id));
        result
    }

    /// Whether [`Self::fix_sys_clock`] is in effect.
    pub fn sys_clock_fixed(&self) -> bool {
        self.periph.sys_clock.fixed()
    }

    /// Keeps clk_sys at its nominal frequency whatever the firmware selects. The setting
    /// survives resets and firmware loads.
    pub fn fix_sys_clock(&mut self, fixed: bool) {
        self.periph.fix_sys_clock(self.current_tick.0, fixed);
        self.refresh_system_deadline();
    }

    /// Solders an erased flash of this type to the QSPI bus.
    pub fn set_flash(&mut self, chip: mimop::components::spi_nor::FlashChip) {
        let old = &self.periph.qspi.flash;
        if (old.capacity, old.jedec_id) == (chip.bytes, chip.jedec) {
            return;
        }
        self.periph.qspi.set_flash(chip);
        let erased = if self.periph.rom_flash { 0xff } else { 0 };
        self.bus.resize_flash(chip.bytes, erased);
        self.periph.sync_qspi();
    }
    pub fn flash_chip(&self) -> mimop::components::spi_nor::FlashChip {
        let flash = &self.periph.qspi.flash;
        mimop::components::spi_nor::FlashChip {
            bytes: flash.capacity,
            jedec: flash.jedec_id,
        }
    }

    pub fn configure_xip_cache(&mut self, exact: bool, strict: bool) {
        self.periph.qspi.configure_cache(exact, strict);
        self.bus.set_xip_gate(
            !self.periph.qspi.needs_lookup()
                && (!self.periph.rom_flash
                    || self.periph.qspi.readiness()
                        == mimop_rp_common::dw_apb_ssi::XipReadiness::Ready),
        );
    }
    fn handle_cpu_error(&mut self, core_id: usize, e: execute::CpuError) {
        if let Some(a) = self.periph.qspi.fault() {
            self.halted = true;
            self.halt_reason = Some(format!("stale XIP read at {a:#010x}"));
            return;
        }
        if matches!(e, execute::CpuError::Breakpoint { imm8: 0 })
            && !self.periph.rom_flash
            && let Some(result) = self.rom_call(core_id)
        {
            if let Err(reason) = result {
                self.halted = true;
                self.halt_reason = Some(reason);
            }
            self.effects.batch_break = true;
            return;
        }
        if matches!(e, execute::CpuError::Breakpoint { .. })
            && (self.gdb_execution || self.core_debug[core_id].debug_enabled())
        {
            self.halt(core_id as CoreId);
            self.effects.batch_break = true;
            return;
        }
        let e = match e {
            execute::CpuError::BusError(BusError::Unmapped { address })
                if self.periph.unreachable(address) =>
            {
                execute::CpuError::BusError(BusError::AccessViolation { address })
            }
            e => e,
        };
        let retried = self.retry_unmapped_cpu_step(core_id, e);
        if let Some(message) = self.effects.mpu_error.take() {
            self.invalid_mpu(core_id, message);
            return;
        }
        let e = match retried {
            Ok(()) => return,
            Err(e) => e,
        };
        if let execute::CpuError::BusError(BusError::Unmapped { address }) = &e
            && matches!(*address & !0x3fff, 0x4001_8000 | 0x4002_0000)
        {
            self.halted = true;
            self.halt_reason =
                Some("unsupported: IO_QSPI interrupt requires bit-level XIP traffic".into());
            self.effects.batch_break = true;
            return;
        }
        if let execute::CpuError::BusError(BusError::Unmapped { address }) = &e
            && matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_))
            && matches!(
                *address & 0xff00_0000,
                0x1000_0000 | 0x1100_0000 | 0x1200_0000 | 0x1300_0000
            )
            && self.bus.xip().size() == 0
        {
            self.halt_reason = Some(format!(
                "XIP read while SSI not configured for XIP: {:?} at {address:#010x}",
                self.periph.qspi.readiness()
            ));
            self.halted = true;
            self.effects.batch_break = true;
            return;
        }
        if self.fault_policy == FaultPolicy::Deliver
            && (execute::classify(&e) == execute::FaultClass::HardFault
                || matches!(
                    e,
                    execute::CpuError::BusError(
                        BusError::Unmapped { .. } | BusError::ReadOnly { .. }
                    )
                ))
        {
            let scs = if core_id == 0 {
                &self.core0.scs
            } else {
                &self.core1.scs
            };
            self.apply_fault_outcome(core_id, fault::escalate_fault(scs), &format!("{e:?}"), None);
        } else {
            let cpu = if core_id == 0 {
                &self.core0.cpu
            } else {
                &self.core1.cpu
            };
            let detail = match e {
                execute::CpuError::BusError(BusError::AccessViolation { address })
                    if self.periph.unreachable(address) =>
                {
                    format!("access to {address:#010x} without a clock or in reset")
                }
                execute::CpuError::BusError(
                    BusError::AccessViolation { address }
                    | BusError::PrivilegeViolation { address },
                ) => format!("{e:?} at {address:#010x}"),
                _ => format!("{e:?}"),
            };
            self.halt_reason = Some(format!(
                "{detail} at core {core_id} PC={:#010x}, tick={}",
                cpu.pc,
                self.periph.sys_clock.time(self.current_tick.0)
            ));
            self.halted = true;
        }
        self.effects.batch_break = true;
    }

    #[cold]
    #[inline(never)]
    fn lock_up(
        &mut self,
        core_id: usize,
        cause: &str,
        report_cause: Option<&str>,
        active_before_return: Option<u8>,
    ) {
        let cpu = if core_id == 0 {
            &self.core0.cpu
        } else {
            &self.core1.cpu
        };
        self.halt_reason =
            Some(crate::cpu::exception::Lockup::new(core_id, cpu.pc, cause).to_string());
        let mut report =
            Self::make_lockup_report(core_id, cpu, report_cause.unwrap_or(cause).into());
        if let Some(active) = active_before_return {
            report.active_exception = active as u16;
            report.active_name = if active == 2 { "NMI" } else { "HardFault" }.into();
        }
        self.lockup_report = Some(report);
        self.halted = true;
    }

    #[cold]
    #[inline(never)]
    fn apply_fault_outcome(
        &mut self,
        core_id: usize,
        outcome: FaultOutcome,
        cause: &str,
        active_before_return: Option<u8>,
    ) {
        match outcome {
            FaultOutcome::PendHardFault => {
                let core = if core_id == 0 {
                    &mut self.core0
                } else {
                    &mut self.core1
                };
                core.scs.scb.set_pending(Exception::HardFault);
            }
            FaultOutcome::Lockup => self.lock_up(core_id, cause, None, active_before_return),
        }
    }

    fn handle_cpu_requests(&mut self, core_id: usize) {
        // Handle WFE/SEV requests from CPU execution.
        // Read and clear flags first to avoid borrow conflicts with core0/core1.
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        let requests = core.cpu.take_requests();
        let sev_requested = requests & CpuState::SEV_REQUEST != 0;
        let wfe_requested = requests & CpuState::WFE_REQUEST != 0;
        let wfi_requested = requests & CpuState::WFI_REQUEST != 0;
        let svc_requested = requests & CpuState::SVC_REQUEST != 0;
        // One instruction can raise only one of these requests.
        if svc_requested {
            let core = if core_id == 0 {
                &self.core0
            } else {
                &self.core1
            };
            let outcome = fault::svc_outcome(&core.scs, core.cpu.primask);
            match outcome {
                SvcOutcome::PendSvCall => {
                    let core = if core_id == 0 {
                        &mut self.core0
                    } else {
                        &mut self.core1
                    };
                    core.scs.scb.set_pending(Exception::SvCall);
                }
                SvcOutcome::PendHardFault | SvcOutcome::Lockup
                    if self.fault_policy == FaultPolicy::HaltBeforeDelivery =>
                {
                    self.halt_reason = Some(format!(
                        "SVC cannot preempt at core {core_id} PC={:#010x}, tick={}",
                        core.cpu.pc,
                        self.periph.sys_clock.time(self.current_tick.0)
                    ));
                    self.halted = true;
                }
                SvcOutcome::PendHardFault => self.apply_fault_outcome(
                    core_id,
                    FaultOutcome::PendHardFault,
                    "SVC cannot preempt",
                    None,
                ),
                SvcOutcome::Lockup => self.apply_fault_outcome(
                    core_id,
                    FaultOutcome::Lockup,
                    "SVC in NMI or HardFault",
                    None,
                ),
            }
            self.effects.batch_break = true;
        } else if sev_requested {
            // A sleeping core 1 woken here must still execute on this tick.
            // `batch_break` sends a batch exit through `tick_body`, which runs
            // it (core 0 woken by core 1 runs on the next tick anyway). This
            // lets `run_single_quiet` run windows in which core 1 sleeps.
            self.effects.batch_break |=
                core_id == 0 && self.core1.is_running() && self.core1.is_sleeping();
            // SEV sets event register for ALL cores and wakes sleeping cores
            self.core0.signal_event();
            self.core1.signal_event();
            if self.periph.clocks.asleep {
                self.select_sleep();
            }
        } else if wfi_requested {
            let core = if core_id == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            core.set_wfi_sleeping(true);
            self.effects.batch_break |= core.scs.scb.scr() & 4 != 0;
            core.cpu.pc = core.cpu.pc.wrapping_sub(2);
        } else if wfe_requested {
            let core = if core_id == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            if core.event_register() {
                // Event was pending — consume it, continue execution
                core.clear_event();
            } else {
                // No event pending — enter WFE sleep, rewind PC to re-execute WFE on wake
                core.set_wfe_sleeping(true);
                self.effects.batch_break |= core.scs.scb.scr() & 4 != 0;
                core.cpu.pc = core.cpu.pc.wrapping_sub(2); // WFE is 2-byte Thumb instruction
            }
        } else if requests & CpuState::PRIVILEGE_REQUEST != 0 {
            self.refresh_protection();
            self.effects.batch_break = true;
        }
        if wfi_requested || wfe_requested {
            self.select_sleep();
        }
    }

    #[inline(always)]
    fn finish_cpu_step<const CHECKED: bool>(
        &mut self,
        core_id: usize,
        result: Result<(), execute::CpuError>,
    ) {
        if let Err(e) = result {
            if self.effects.waits_for_input {
                return;
            }
            self.handle_cpu_error(core_id, e);
        }
        let requests = if core_id == 0 {
            self.core0.cpu.requests
        } else {
            self.core1.cpu.requests
        };
        if requests != 0 {
            self.finish_cpu_requests::<CHECKED>(core_id);
        }

        // Consume per-step effect bits — one load + branch on the hot path.
        // Code writes are tracked by ArbitratedBus until the next fetch.
        self.consume_step_effects();

        // NOTE: IRQ arbitration is NOT done here. It is deferred to step_one()
        // after all peripherals (timer, etc.) have been stepped, so that all
        // pending bits are visible before the single arbitration point.
    }

    #[inline(never)]
    fn finish_cpu_requests<const CHECKED: bool>(&mut self, core_id: usize) {
        let master_id = if core_id == 0 {
            MasterId::Cpu0
        } else {
            MasterId::Cpu1
        };
        let (cpu, scs) = if core_id == 0 {
            (&mut self.core0.cpu, &mut self.core0.scs)
        } else {
            (&mut self.core1.cpu, &mut self.core1.scs)
        };

        // Only BX and POP{pc} request exception return.
        let mut pending_fault = None;
        let did_exception_return = if cpu.has_request(CpuState::EXC_RETURN_REQUEST) {
            cpu.requests &= !CpuState::EXC_RETURN_REQUEST;
            // Exception return changes the execution priority (and may
            // fault): settle this tick through the full step_one tail.
            self.effects.batch_break = true;
            let exc_return = cpu.pc;
            use crate::cpu::exception::{self, ExceptionError, ReturnOutcome};
            let bus = &mut usb::FrameBus {
                memory: &mut self.bus,
                usb: &mut self.periph.usb,
            };
            let outcome = if CHECKED {
                let checked = match self.fault_policy {
                    FaultPolicy::Deliver => exception::return_exception_checked,
                    FaultPolicy::HaltBeforeDelivery => {
                        exception::return_exception_halting_on_unstacking_fault
                    }
                };
                checked(cpu, bus, &master_id, scs, exc_return)
            } else {
                exception::return_exception(cpu, bus, &master_id, scs, exc_return).map(|r| {
                    if r {
                        ReturnOutcome::Returned
                    } else {
                        ReturnOutcome::NotExceptionReturn
                    }
                })
            };
            match outcome {
                Ok(ReturnOutcome::TailChained(exception)) => {
                    self.profile.inc_irq_entries();
                    if let Some(observe) = self.observe.as_deref_mut() {
                        observe.cores[core_id].entry(
                            exception.number() as u16,
                            cpu.exc_return_pc,
                            cpu.pc,
                        );
                    }
                    true
                }
                Err(ExceptionError::Unstacking(address)) if CHECKED => {
                    cpu.pc = cpu.exc_return_pc;
                    self.halt_reason = Some(format!(
                        "MPU unstacking fault at {address:#010x} on core {core_id} PC={:#010x}, exception={}, tick={}",
                        cpu.pc,
                        cpu.ipsr,
                        self.periph.sys_clock.time(self.current_tick.0)
                    ));
                    self.halted = true;
                    return;
                }
                Err(ExceptionError::Lockup) if CHECKED => {
                    self.lock_up(core_id, "unstacking fault", None, None);
                    return;
                }
                Ok(outcome) => {
                    let returned = matches!(outcome, ReturnOutcome::Returned);
                    if returned && let Some(observe) = self.observe.as_deref_mut() {
                        observe.cores[core_id].return_to(cpu.pc);
                    }
                    returned
                }
                Err(e) => {
                    if matches!(
                        e,
                        crate::cpu::exception::ExceptionError::InvalidReturn
                            | crate::cpu::exception::ExceptionError::InvalidState
                    ) {
                        cpu.pc = cpu.exc_return_pc;
                        if self.fault_policy == FaultPolicy::HaltBeforeDelivery {
                            self.halt_reason = Some(format!(
                                "exception return error: {e:?} at core {core_id} PC={:#010x}, tick={}",
                                cpu.pc,
                                self.periph.sys_clock.time(self.current_tick.0)
                            ));
                            self.halted = true;
                        } else {
                            pending_fault =
                                Some((fault::escalate_fault(scs), format!("{e:?}"), None));
                        }
                    } else {
                        self.halt_reason = Some(format!(
                            "exception return bus error: {:?} at core {} PC={:#010x}, tick={}",
                            e,
                            core_id,
                            cpu.pc,
                            self.periph.sys_clock.time(self.current_tick.0)
                        ));
                        self.halted = true;
                    }
                    false
                }
            }
        } else {
            false
        };

        let has_requests = cpu.requests != 0;
        // ARMv6-M B1-230: ExceptionReturn() calls SetEventRegister()
        if did_exception_return {
            self.periph.sio.fifo.mark_settle_needed();
            if !cpu.epsr_t {
                let outcome = fault::invalid_return_state(scs);
                pending_fault = Some((
                    outcome,
                    "INVSTATE on exception return".to_owned(),
                    (outcome == FaultOutcome::Lockup).then_some(cpu.ipsr),
                ));
            }
            let core = if core_id == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            core.signal_event();
            if core.cpu.ipsr == 0 && core.scs.scb.scr() & 2 != 0 && pending_fault.is_none() {
                core.sleep_on_exit();
                self.select_sleep();
                self.effects.batch_break = true;
            }
        }

        if let Some((outcome, cause, active)) = pending_fault {
            self.apply_fault_outcome(core_id, outcome, &cause, active);
        }

        if has_requests {
            self.handle_cpu_requests(core_id);
        }
    }

    /// Cold path for core resets and SIO FIFO events.
    #[cold]
    #[inline(never)]
    fn handle_step_effects(&mut self, flags: u32) {
        if flags & CPU_EFFECT_PSM_STAGES != 0 {
            let stages = std::mem::take(&mut self.effects.psm_stages);
            self.enter_psm_stages(stages);
        }
        if flags & CPU_EFFECT_PAD_WRITE != 0 {
            // A pad write precedes this tick's PIO snapshot.
            self.settle_gpio();
            if self.periph.i2c_bus.wired() {
                self.periph.sync_i2c(self.current_tick.0);
            }
        }
        if flags & CPU_EFFECT_PSM_PROC0_RESET != 0 {
            if let Some(observe) = self.observe.as_deref_mut() {
                observe.reset_commits[0] = observe.reset_commits[0].wrapping_add(1);
            }
            self.core0 = Core::new(false);
            if let crate::bootrom::BootMode::RomFlash(rom) = &self.boot_mode {
                self.core0.cpu.pc = rom.reset_pc();
                self.core0.cpu.sp_main = rom.initial_sp();
            } else if let Some(params) = &self.boot_params {
                self.core0.cpu.pc = params.entry_point;
                self.core0.cpu.sp_main = params.initial_sp;
                self.core0
                    .scs
                    .write(0xe000ed08, params.vtor, self.current_tick.0);
            }
            self.pending_exception_entry[0] = false;
            self.flush_code_caches();
            self.refresh_protection();
        }
        if flags & CPU_EFFECT_PSM_PROC0_RELEASE != 0 && self.periph.psm.done(15) {
            self.core0.set_running(true);
        }
        if flags & usb::HOST_MODE != 0 {
            self.halted = true;
            self.halt_reason = Some("unsupported: USBCTRL host transfer direction".into());
        }
        if flags & CPU_EFFECT_PSM_PROC1_RESET != 0 {
            if let Some(observe) = self.observe.as_deref_mut() {
                observe.reset_commits[1] = observe.reset_commits[1].wrapping_add(1);
            }
            self.core1 = Core::new(false);
            self.refresh_protection();
            self.boot_protocol = Core1BootProtocol::new();
            self.rom_send = None;
            // A deferred entry would outlive the reset and stall the
            // relaunched core: its fresh NVIC never retries the entry.
            self.pending_exception_entry[1] = false;
            self.periph.sio.fifo.mark_settle_needed();
        }
        if flags & CPU_EFFECT_PSM_PROC1_RELEASE != 0 && self.periph.psm.done(16) {
            self.enter_core1_rom_wait();
        }
        // An emptied core 0 RX FIFO unblocks the ROM's write; the settle
        // path only retries it while line 15 is high.
        if flags & CPU_EFFECT_SIO_RESET != 0 && self.rom_send.is_some() {
            self.run_core1_rom();
        }
        // FIFO WR triggers SEV-like event on the receiving core
        if flags & CPU_EFFECT_FIFO_CORE0 != 0 {
            self.handle_fifo_event(0);
        }
        if flags & CPU_EFFECT_FIFO_CORE1 != 0 {
            self.handle_fifo_event(1);
        }
        if flags & CPU_EFFECT_SIO_SETTLE != 0 {
            self.periph.sio.fifo.mark_settle_needed();
        }
        if flags & CPU_EFFECT_SYSTEM_DEADLINE_DIRTY != 0 {
            self.consume_sysreset_request();
        }
        if flags & (CPU_EFFECT_SYSTEM_DEADLINE_DIRTY | CPU_EFFECT_PSM_PROC1_RESET) != 0 {
            self.refresh_system_deadline();
        }
    }

    fn consume_step_effects(&mut self) {
        let flags = std::mem::take(&mut self.effects.cpu_flags);
        if flags != 0 {
            self.handle_step_effects(flags);
        }
    }

    #[cold]
    #[inline(never)]
    fn flush_code_caches(&mut self) {
        self.core0.invalidate_decode_cache();
        self.core1.invalidate_decode_cache();
        self.bus.clear_code_lines();
        self.finish_code_flush();
    }

    fn finish_code_flush(&mut self) {
        self.poll_ff_backoff = PollFfBackoff {
            pc: u32::MAX,
            skip: 0,
            backoff: 0,
        };
        self.poll_lap_cache.lap = None;
        self.code_cache_flushes += 1;
    }

    fn step_inline_dma(&mut self) -> DmaStepOutcome {
        step_dma_with(
            &mut self.bus,
            &mut self.periph,
            &mut self.dma,
            &mut self.effects,
            &mut self.profile,
            self.current_tick,
        )
    }

    /// Assemble DREQ bitmask from PIO and UART FIFO states.
    ///
    /// DREQ mapping (RP2040 Datasheet §2.5.3):
    /// - 0-3: PIO0 TX SM0-3 (not full)
    /// - 4-7: PIO0 RX SM0-3 (not empty)
    /// - 8-11: PIO1 TX SM0-3 (not full)
    /// - 12-15: PIO1 RX SM0-3 (not empty)
    /// - 16: SPI0 TX (space available)
    /// - 17: SPI0 RX (data available)
    /// - 18: SPI1 TX (space available)
    /// - 19: SPI1 RX (data available)
    /// - 20: UART0 TX (space available)
    /// - 21: UART0 RX (data available)
    /// - 22: UART1 TX (space available)
    /// - 23: UART1 RX (data available)
    /// - 36: ADC (FCS.DREQ_EN set and FIFO non-empty)
    #[cfg(test)]
    fn assemble_dreq(&self) -> u64 {
        assemble_dreq_from(&self.periph)
    }

    /// Check for pending IRQs and enter exception if one is actionable.
    fn check_pending_irqs(&mut self) {
        self.profile.inc_irq_checks();
        // Skip IRQ processing for debug-halted cores — their register/stack
        // state must remain frozen while the debugger is inspecting them.
        if !self.debug_halted[0] {
            self.check_pending_irqs_for_core(0);
        }
        if self.core1.is_running() && !self.debug_halted[1] {
            self.check_pending_irqs_for_core(1);
        }
    }

    fn check_pending_irqs_for_core(&mut self, core_id: usize) {
        let scs = if core_id == 0 {
            &self.core0.scs
        } else {
            &self.core1.scs
        };
        let pending = scs.nvic.pending();
        let system_pending = scs.scb.pending();
        if !scs.pending_event()
            && (pending & scs.nvic.enabled()) | system_pending == 0
            && (pending | system_pending == 0 || !self.pending_exception_entry[core_id])
        {
            return;
        }
        self.service_pending_irqs(core_id);
    }

    #[cold]
    #[inline(never)]
    fn service_pending_irqs(&mut self, core_id: usize) {
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        if core.scs.take_pending_event() {
            if core.is_wfe_sleeping() {
                core.wake();
                core.cpu.pc = core.cpu.pc.wrapping_add(2);
            } else {
                core.set_event();
            }
        }
        self.enter_pending_exception(core_id);
        if self.periph.clocks.asleep {
            self.select_sleep();
        }
    }

    /// Handle pending IRQs: exception entry, WFE/WFI wake, event signaling.
    ///
    /// Separated from `check_pending_irqs_for_core` so that this heavy code
    /// stays out of `step_one`'s inlined hot path, stabilizing code layout.
    #[cold]
    #[inline(never)]
    fn enter_pending_exception(&mut self, core_id: usize) {
        use crate::core::SleepKind;
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        let sleep = core.sleep_kind();
        let (cpu, scs) = (&mut core.cpu, &mut core.scs);
        let pending_irq = scs.highest_pending(cpu.primask);
        let wakes = match sleep {
            Some(SleepKind::Wfe) => pending_irq.is_some(),
            Some(_) => scs.highest_pending_for_wake().is_some(),
            None => false,
        };

        // ReturnAddress() points past the completed WFE or WFI on interrupt wake.
        let advance_pc = wakes && sleep != Some(SleepKind::ExceptionReturn);
        if advance_pc {
            cpu.pc = cpu.pc.wrapping_add(2);
        }

        let master_id = if core_id == 0 {
            MasterId::Cpu0
        } else {
            MasterId::Cpu1
        };
        // Stacking requires all frame banks to be available in the same tick.
        if pending_irq.is_some() {
            let frame_new_sp = crate::cpu::exception::exception_frame_sp(cpu.sp());
            if !self.bus.exception_stack_available(frame_new_sp, &master_id) {
                // A deferred entry must retry with the PC still at the sleep instruction.
                if advance_pc {
                    cpu.pc = cpu.pc.wrapping_sub(2);
                }
                // P2: model the Cortex-M0+ behavior where a core
                // that has entered the exception-entry sequence stalls until
                // stacking completes. Setting this flag causes `step_one` to
                // skip this core's CPU step on the retry tick(s), preventing
                // a thread-mode instruction from sneaking in between the
                // deferred entry and its eventual retry.
                self.pending_exception_entry[core_id] = true;
                // cpu_stalls semantics (extended): incremented on per-step
                // bank-contention rollbacks in `step_cpu` AND on deferred
                // exception entries here. See `ProfileCounters::cpu_stalls`
                // doc for the full definition.
                self.profile.inc_cpu_stalls();
                return;
            }
        }
        // We are about to actually attempt (and either succeed at, or hard-fault
        // out of) exception entry: clear the "stalled mid-entry" gate. If entry
        // halts the core via bus error, `halted` will be set and step_one's
        // top-level guard short-circuits anyway.
        self.pending_exception_entry[core_id] = false;
        let entered_exception = if let Some(exception) = pending_irq {
            let return_address = cpu.pc;
            use crate::cpu::exception::{self, ExceptionError};
            let protected = self.bus.protected(core_id);
            let bus = &mut usb::FrameBus {
                memory: &mut self.bus,
                usb: &mut self.periph.usb,
            };
            let result = if protected {
                let checked = match self.fault_policy {
                    FaultPolicy::Deliver => exception::take_exception_checked,
                    FaultPolicy::HaltBeforeDelivery => {
                        exception::take_exception_halting_on_stacking_fault
                    }
                };
                checked(cpu, bus, &master_id, scs, exception, return_address)
            } else {
                exception::take_exception(cpu, bus, &master_id, scs, exception, return_address)
                    .map(|()| exception)
            };
            match result {
                Ok(exception) => {
                    self.profile.inc_irq_entries();
                    if let Some(observe) = self.observe.as_deref_mut() {
                        observe.cores[core_id].entry(
                            exception.number() as u16,
                            return_address,
                            cpu.pc,
                        );
                    }
                    true
                }
                Err(ExceptionError::Stacking(address)) => {
                    self.halt_reason = Some(format!(
                        "MPU stacking fault at {address:#010x} on core {core_id} PC={:#010x}, exception={}, tick={}",
                        cpu.pc,
                        exception.number(),
                        self.periph.sys_clock.time(self.current_tick.0)
                    ));
                    self.halted = true;
                    self.effects.batch_break = true;
                    return;
                }
                Err(e) => {
                    if e == crate::cpu::exception::ExceptionError::Lockup && cpu.epsr_t {
                        self.lock_up(core_id, "stacking fault", None, None);
                    } else if e == crate::cpu::exception::ExceptionError::Lockup {
                        self.lock_up(
                            core_id,
                            "INVSTATE: invalid HardFault vector",
                            Some("InvalidState"),
                            None,
                        );
                    } else {
                        self.halt_reason = Some(format!(
                            "exception_entry bus error: {:?} at core {} PC={:#010x}, exception={}, tick={}",
                            e,
                            core_id,
                            cpu.pc,
                            exception.number(),
                            self.periph.sys_clock.time(self.current_tick.0)
                        ));
                        self.halted = true;
                    }
                    false
                }
            }
        } else {
            false
        };

        // ARMv6-M B1-226: ExceptionTaken() calls SetEventRegister()
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        if entered_exception {
            self.periph.sio.fifo.mark_settle_needed();
            core.signal_event();
        }

        if wakes {
            core.wake();
        }
        if entered_exception && !core.cpu.epsr_t {
            if self.fault_policy == FaultPolicy::HaltBeforeDelivery {
                self.halt_reason = Some(format!(
                    "InvalidState at core {core_id} PC={:#010x}, tick={}",
                    core.cpu.pc,
                    self.periph.sys_clock.time(self.current_tick.0)
                ));
                self.halted = true;
            } else {
                let exception = Exception::from_number(core.cpu.ipsr)
                    .expect("entered exception has an architectural number");
                let outcome = fault::invalid_vector_state(exception);
                let cause = if outcome == FaultOutcome::Lockup {
                    "INVSTATE in NMI vector"
                } else {
                    "InvalidState"
                };
                self.apply_fault_outcome(core_id, outcome, cause, None);
                if outcome == FaultOutcome::PendHardFault {
                    self.enter_pending_exception(core_id);
                }
            }
        }
    }

    /// CPU register snapshot (core 0) for CLI/debug output.
    pub fn cpu_registers(&self) -> Box<dyn mimop::board::Registers> {
        Box::new(self.core0.cpu.reg.clone())
    }

    /// Read `width.byte_count()` bytes from `addr` (little-endian) for
    /// the assertion DSL. Wraps `DebugTarget::read_memory`,
    /// which goes through ROM / XIP / SRAM / peripheral debug path.
    /// Returns `None` if any byte is unmapped.
    pub fn read_memory_u64(&self, addr: u64, width: mimop::assert_dsl::MemWidth) -> Option<u64> {
        use mimop::debug::DebugTarget;
        if addr > u32::MAX as u64 {
            return None;
        }
        let n = width.byte_count() as usize;
        let mut buf = [0u8; 8];
        let read = DebugTarget::read_memory(self, addr as u32, &mut buf[..n]);
        if read != n {
            return None;
        }
        Some(u64::from_le_bytes(buf))
    }

    /// Physical pin levels after resolve_gpio().
    ///
    /// This is the canonical view of pin state that external circuit layers
    /// should use (rather than re-deriving from resolved_gpio fields).
    /// Output-enabled pins see driven value, input pins see external.
    pub fn pin_levels(&self) -> u32 {
        self.gpio_pin_level()
    }

    /// Compute the actual pin level seen by GPIO_IN readers (SIO, PIO).
    ///
    /// For output-enabled pins, the pin level is the driven output value.
    /// For input-only pins, the pin level is the external input value.
    /// This is resolved from the current resolved_gpio state.
    fn gpio_pin_level(&self) -> u32 {
        gpio_pin_level_of(&self.resolved_gpio)
    }

    /// Forward the current B-channel input pin level to each enabled,
    /// non-free-running PWM slice. Required before [`Pwm::step`] so that
    /// `BHigh` slices gate correctly and `BRising` / `BFalling` slices see
    /// the transition that advances their counter.
    ///
    /// RP2040 mapping: slice `S` channel B corresponds to GPIO `2*S + 1`.
    /// The B-pin level always uses the current pin level (resolved input,
    /// matching what SIO/PIO would see), independent of IO_BANK0 FUNCSEL —
    /// PWM samples the pad input regardless of which peripheral drives it.
    fn observe_pwm_b_pins(&mut self) {
        let pin_levels = self.periph.peripheral_input(self.gpio_pin_level());
        let mut counter_advanced = false;
        for slice in 0..crate::pwm::NUM_SLICES {
            if !self.periph.pwm.slice_enabled(slice) {
                continue;
            }
            // Free-running mode (raw DIVMODE=0) does not consume the B pin;
            // skip the observation to avoid pointless state updates.
            if self.periph.pwm.slice_divmode_raw(slice) == 0 {
                continue;
            }
            let b_pin = (2 * slice + 1) as u32;
            let high = (pin_levels >> b_pin) & 1 != 0;
            if self.periph.pwm.observe_b_pin(slice, high) {
                counter_advanced = true;
            }
        }
        // BRising / BFalling slices advance their counter entirely inside
        // observe_b_pin (step() is a no-op for them), so `needs_stepping()`
        // does not cover that path. Mark GPIO dirty here so PWM-driven
        // outputs are re-resolved when an edge moves the counter.
        if counter_advanced {
            self.effects.gpio_dirty = true;
        }
    }

    /// Merge GPIO output sources into resolved physical pin state.
    ///
    /// On real RP2040, IO_BANK0 FUNCSEL selects which peripheral drives each pin:
    /// func 5 = SIO (default after gpio_init), func 6 = PIO0, func 7 = PIO1.
    fn resolve_gpio(&mut self) {
        resolve_gpio_with(&self.periph, &mut self.resolved_gpio, &mut self.profile);
    }

    #[inline]
    fn fifo_settle_requested(&self) -> bool {
        Self::fifo_settle_requested_for(
            &self.periph.sio.fifo,
            &self.core0.scs.nvic,
            &self.core1.scs.nvic,
        )
    }

    #[inline]
    fn fifo_settle_requested_for(
        fifo: &InterCoreFifo,
        nvic0: &crate::nvic::Nvic,
        nvic1: &crate::nvic::Nvic,
    ) -> bool {
        fifo.settle_needed() || nvic0.latch_dropped() || nvic1.latch_dropped()
    }

    /// Whether a high FIFO line could change a running NVIC on settle.
    #[cfg(any(debug_assertions, test))]
    fn sio_fifo_needs_settle(&self) -> bool {
        Self::sio_fifo_needs_settle_for(
            self.periph.sio.fifo.irq_lines(),
            &self.core0.scs.nvic,
            &self.core1.scs.nvic,
            self.core1.is_running(),
        )
    }

    #[cfg(any(debug_assertions, test))]
    fn sio_fifo_needs_settle_for(
        lines: u8,
        nvic0: &crate::nvic::Nvic,
        nvic1: &crate::nvic::Nvic,
        core1_running: bool,
    ) -> bool {
        for core in 0..2 {
            if lines & (1 << core) == 0 {
                continue;
            }
            let irq = 15 + core;
            let bit = 1u32 << irq;
            if (!nvic0.is_active(irq) && nvic0.pending() & bit == 0)
                || (core1_running && !nvic1.is_active(irq) && nvic1.pending() & bit == 0)
            {
                return true;
            }
        }
        false
    }

    /// RP2040 §2.3.1.4 and §2.3.2: both FIFO lines reach both NVICs.
    fn settle_sio_fifo_irqs(&mut self) {
        // A blocked ROM write implies a full core 0 RX FIFO, so line 15 is
        // high whenever it is pending: retrying it here costs no tick test.
        if self.rom_send.is_some() {
            self.run_core1_rom();
        }
        #[cfg(debug_assertions)]
        self.periph.sio.fifo.assert_irq_lines_consistent();
        self.settle_fifo_lines();
    }

    fn settle_fifo_lines(&mut self) {
        let lines = self.periph.sio.fifo.irq_lines();
        if lines & 1 != 0 {
            self.set_irq_pending_both(15);
        }
        if lines & 2 != 0 {
            self.set_irq_pending_both(16);
        }
    }

    /// Post-step settle: sync timer IRQ lines to NVIC.
    ///
    /// RP2040 timer IRQs are level-triggered: INTS asserted means the IRQ
    /// line is high. Only set pending for non-active IRQs to avoid spurious
    /// re-entry when the handler clears the source.
    // IRQ lines are shared between both cores (matches real RP2040 hardware).
    // Both NVICs see the pending signal; each core's NVIC enable register
    // determines whether it handles the IRQ. This broadcast is correct.
    fn settle_timer_irqs(&mut self) {
        if !self.periph.timer.has_irq_enabled() {
            return;
        }
        let ints = self.periph.timer.read(self.current_tick, 0x40);
        for i in 0..4u8 {
            if ints & (1 << i) != 0 {
                self.set_irq_pending_both(i);
            }
        }
    }

    /// Sync DMA IRQ lines to NVIC.
    /// DMA_IRQ_0 = NVIC IRQ 11, DMA_IRQ_1 = NVIC IRQ 12.
    // DMA IRQ lines are shared between both cores. Per-core routing is
    // controlled by each core's NVIC enable, not by the DMA controller.
    fn settle_dma_irqs(&mut self) {
        if !self.dma.has_irq_enabled() {
            return;
        }
        if self.dma.ints0() != 0 {
            self.set_irq_pending_both(11);
        }
        if self.dma.ints1() != 0 {
            self.set_irq_pending_both(12);
        }
    }

    /// Sync PIO IRQ lines to NVIC.
    /// PIO0_IRQ_0 = NVIC IRQ 7, PIO0_IRQ_1 = NVIC IRQ 8.
    /// PIO1_IRQ_0 = NVIC IRQ 9, PIO1_IRQ_1 = NVIC IRQ 10.
    // PIO IRQ lines are shared between both cores. Per-core routing is
    // controlled by each core's NVIC enable, not by the PIO block.
    fn settle_pio_irqs(&mut self) {
        if self.periph.pio0.has_irq_enabled() {
            let pio0_ints0 = self.periph.pio0.read_reg(0x134); // IRQ0_INTS
            if pio0_ints0 != 0 {
                self.set_irq_pending_both(7);
            }
            let pio0_ints1 = self.periph.pio0.read_reg(0x140); // IRQ1_INTS
            if pio0_ints1 != 0 {
                self.set_irq_pending_both(8);
            }
        }
        if self.periph.pio1.has_irq_enabled() {
            let pio1_ints0 = self.periph.pio1.read_reg(0x134); // IRQ0_INTS
            if pio1_ints0 != 0 {
                self.set_irq_pending_both(9);
            }
            let pio1_ints1 = self.periph.pio1.read_reg(0x140); // IRQ1_INTS
            if pio1_ints1 != 0 {
                self.set_irq_pending_both(10);
            }
        }
    }

    /// Sync SPI (PL022) IRQ lines to NVIC.
    /// SPI0_IRQ = NVIC IRQ 18, SPI1_IRQ = NVIC IRQ 19 (RP2040 datasheet §2.3.2).
    ///
    /// The combined SSP interrupt (SSPMIS != 0) is level-triggered; the line
    /// is high while any masked interrupt is pending. Routing across cores is
    /// controlled by each core's NVIC enable, so the line is broadcast to both.
    fn settle_spi_irqs(&mut self) {
        if self.periph.spi0.has_pending_interrupt() && self.periph.clocks.off & gate::SPI0 == 0 {
            self.set_irq_pending_both(18);
        }
        if self.periph.spi1.has_pending_interrupt() && self.periph.clocks.off & gate::SPI1 == 0 {
            self.set_irq_pending_both(19);
        }
    }

    /// PL011 MIS drives level IRQ 20/21 on both RP2040 cores.
    fn settle_uart_irqs(&mut self) {
        if self.periph.uart0.has_pending_interrupt() {
            self.set_irq_pending_both(20);
        }
        if self.periph.uart1.has_pending_interrupt() {
            self.set_irq_pending_both(21);
        }
    }

    /// Sync I2C (DW_apb_i2c) IRQ lines to NVIC.
    /// I2C0_IRQ = NVIC IRQ 23, I2C1_IRQ = NVIC IRQ 24 (RP2040 datasheet §2.3.2).
    ///
    /// The combined I2C interrupt (IC_INTR_STAT != 0) is level-triggered; the
    /// line is high while any masked interrupt is pending. Routing across cores
    /// is controlled by each core's NVIC enable, so the line is broadcast.
    fn settle_i2c_irqs(&mut self) {
        if self.periph.i2c0.has_pending_interrupt() && self.periph.clocks.off & gate::I2C0 == 0 {
            self.set_irq_pending_both(23);
        }
        if self.periph.i2c1.has_pending_interrupt() && self.periph.clocks.off & gate::I2C1 == 0 {
            self.set_irq_pending_both(24);
        }
    }

    /// Sync ADC FIFO IRQ line to NVIC.
    /// ADC_IRQ_FIFO = NVIC IRQ 22.
    // ADC IRQ line is shared between both cores. Per-core routing is
    // controlled by each core's NVIC enable, not by the ADC.
    fn settle_adc_irqs(&mut self) {
        if !self.periph.adc.has_irq_enabled() {
            return;
        }
        // INTS (offset 0x20) is the masked interrupt status.
        if self.periph.adc.debug_read(0x20) != 0 {
            self.set_irq_pending_both(22);
        }
    }

    /// Sync the PWM wrap IRQ line to NVIC.
    ///
    /// RP2040 has a single PWM_IRQ_WRAP line (NVIC IRQ 4) shared by all 8
    /// slices; INTS (per-slice masked status) ORs into that one line. The line
    /// is level-triggered, so only set pending when not already active.
    fn settle_pwm_irqs(&mut self) {
        if !self.periph.pwm.has_irq_enabled() {
            return;
        }
        // INTS (0xB0) is non-zero when any enabled slice has a pending wrap.
        if self.periph.pwm.read(0xB0) != 0 {
            self.set_irq_pending_both(4);
        }
    }

    /// Sync the RTC IRQ line to NVIC.
    ///
    /// RP2040 has a single RTC_IRQ line (NVIC IRQ 25) — the alarm match. The
    /// line is level-triggered, so we only assert pending when the RTC's
    /// masked INTS is non-zero and the IRQ is not already active.
    fn settle_rtc_irqs(&mut self) {
        if !self.periph.rtc.has_irq_enabled() {
            return;
        }
        // INTS (offset 0x2C) is the masked interrupt status.
        if self.periph.rtc.debug_read(0x2C) != 0 {
            self.set_irq_pending_both(25);
        }
    }

    /// Set an IRQ pending on both NVICs (shared IRQ line).
    fn set_irq_pending_both(&mut self, irq: u8) {
        Self::assert_irq(&mut self.core0, self.periph.syscfg.read(0), irq);
        if self.core1.is_running() {
            Self::assert_irq(&mut self.core1, self.periph.syscfg.read(4), irq);
        }
    }

    fn assert_irq(core: &mut Core, mask: u32, irq: u8) {
        if !core.scs.nvic.is_active(irq) {
            core.scs.nvic.set_pending(irq);
        }
        if mask & (1 << irq) != 0 && !core.scs.is_active(Exception::Nmi) {
            core.scs.scb.set_pending(Exception::Nmi);
        }
    }

    #[inline(never)]
    fn step_uart(&mut self, now: u64) {
        if self.periph.io_bank0.modem_active() {
            let pads = u64::from(self.gpio_pin_level());
            let p = &mut self.periph;
            p.io_bank0
                .wire_boundary(now, pads, &mut p.uart0, &mut p.uart1);
        }
        if self.periph.uart0.next_wire_due() <= now {
            crate::uart::step_wire(&mut self.periph.uart0, now);
        }
        if self.periph.uart1.next_wire_due() <= now {
            crate::uart::step_wire(&mut self.periph.uart1, now);
        }
        if self.periph.io_bank0.modem_active() {
            self.effects.gpio_dirty = true;
            self.periph.sample_modem(self.current_tick.0);
        }
    }

    fn sample_gpio_irq(&mut self) {
        let pads = self.gpio_pin_level();
        let p = &mut self.periph;
        p.io_bank0.sample_with_uart(
            pads.into(),
            self.resolved_gpio.input().into(),
            p.sys_clock.time(self.current_tick.0),
            [&p.uart0, &p.uart1],
        );
    }

    fn merge_gpio_drives(&mut self) {
        // Preserve the board API's wired-OR convention for conflicting sources.
        let a = self.board_gpio_input;
        let b = self.external_gpio_input;
        self.periph.io_bank0.pads.external(
            (a.mask | b.mask | self.circuit_gpio_input).into(),
            (a.level | b.level | self.circuit_gpio_input).into(),
        );
    }

    /// Eagerly propagate merged GPIO input (board | circuit | external) so
    /// GPIO_IN reads see changes before the next step_one().
    fn refresh_gpio_input(&mut self) {
        self.merge_gpio_drives();
        let previous = self.gpio_pin_level();
        self.resolved_gpio
            .set_input(self.periph.io_bank0.pads.floating(previous.into()) as u32);
        if self.periph.io_bank0.irq_enabled() {
            self.sample_gpio_irq();
        }
        self.enter_pin_levels(previous, self.current_tick.0);
        self.periph
            .spi_bus
            .pads(&self.periph.io_bank0, self.gpio_pin_level().into());
        self.sample_strip();
        if self.periph.i2c_bus.wired() {
            self.periph.sync_i2c(self.current_tick.0);
        }
        self.periph.sample_usb_power();
    }

    /// Bring new pad levels to GPIO_IN and the UART receivers as of `tick`.
    fn enter_pin_levels(&mut self, previous: u32, tick: u64) {
        let pin_levels = self.gpio_pin_level();
        let hi = u64::from(self.periph.sio.gpio_hi_in) << 32;
        self.periph
            .syscfg
            .inputs
            .edge(tick, hi | u64::from(previous), hi | u64::from(pin_levels));
        self.periph.sio.gpio.set_input(pin_levels);
        let p = &mut self.periph;
        let time = p.sys_clock.time(tick);
        p.io_bank0
            .sample_uart_inputs(time, pin_levels.into(), &mut p.uart0, &mut p.uart1);
    }

    /// Queue a byte on UART `index`'s RX wire, paced at the firmware-
    /// programmed baud rate (WF-E). See [`BoardInput::push_uart_rx_paced`].
    ///
    /// [`BoardInput::push_uart_rx_paced`]: mimop::board::BoardInput::push_uart_rx_paced
    pub fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        if self.uart_stopped(index) {
            return UartRxAccept::ReceiverDisabled;
        }
        self.periph.refresh_uart_clock_if_due(self.current_tick.0);
        let now = self.time().0;
        let uart = match index {
            0 => &mut self.periph.uart0,
            1 => &mut self.periph.uart1,
            _ => return UartRxAccept::UnknownPort,
        };
        uart_enqueue_to_accept(uart.enqueue_rx_paced(byte, now))
    }

    pub fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop::fault::UartLineError,
    ) -> UartRxAccept {
        if self.uart_stopped(index) {
            return UartRxAccept::ReceiverDisabled;
        }
        if error == mimop::fault::UartLineError::Noise {
            return UartRxAccept::UnsupportedError;
        }
        self.periph.refresh_uart_clock_if_due(self.current_tick.0);
        let now = self.time().0;
        let uart = match index {
            0 => &mut self.periph.uart0,
            1 => &mut self.periph.uart1,
            _ => return UartRxAccept::UnknownPort,
        };
        uart_enqueue_to_accept(uart.enqueue_rx_paced_error(byte, error, now))
    }

    /// Pin UART `index`'s paced RX arrival rate to `baud`, ignoring the
    /// firmware-programmed divisors (`None` restores register-derived
    /// pacing). Intended for fixtures and replay.
    pub fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        match index {
            0 => self.periph.uart0.set_rx_baud_override(baud),
            1 => self.periph.uart1.set_rx_baud_override(baud),
            _ => {}
        }
    }

    /// Inject test/CLI GPIO input. This layer is for manual injection in
    /// tests and CLI tools. External circuit runtime uses
    /// `set_circuit_gpio_input()` instead. Both layers are OR-merged.
    pub fn set_gpio_input(&mut self, value: u32) {
        self.set_gpio_drive(0x3fff_ffff, value);
    }

    pub fn set_gpio_drive(&mut self, mask: u32, level: u32) {
        self.external_gpio_input = Drive {
            mask,
            level: level & mask,
        };
        self.refresh_gpio_input();
    }

    /// Update specific bits of board-level GPIO input (e.g., VBUS sense).
    ///
    /// `mask` selects which bits to update; `value` provides their new values.
    /// Bits outside `mask` are preserved. This avoids exposing the full
    /// `board_gpio_input` word to external crates.
    ///
    /// Example: set bit 24 high for USB VBUS sense:
    ///   `system.update_board_gpio_input(1 << 24, 1 << 24);`
    /// Clear bit 24:
    ///   `system.update_board_gpio_input(1 << 24, 0);`
    pub fn update_board_gpio_input(&mut self, mask: u32, value: u32) {
        self.board_gpio_input.mask |= mask;
        self.board_gpio_input.level = (self.board_gpio_input.level & !mask) | (value & mask);
        self.refresh_gpio_input();
    }

    /// Set circuit-level GPIO input (from external circuit runtime).
    /// This is a separate layer from external_gpio_input (test/CLI) and
    /// board_gpio_input (fixed wiring). All three are OR-merged.
    pub fn set_circuit_gpio_input(&mut self, value: u64) {
        debug_assert!(
            value <= u32::MAX as u64,
            "RP2040 has 30 GPIO pins; bits above 31 are invalid (got {:#x})",
            value
        );
        self.circuit_gpio_input = value as u32;
        self.refresh_gpio_input();
    }

    /// Write a SIO register by offset, automatically marking GPIO dirty
    /// when a GPIO output/OE register is modified.
    ///
    /// Use this instead of `sio.write()` when accessing SIO outside the bus
    /// (e.g., from tests or board-level code) to ensure `resolve_gpio()` runs.
    pub fn write_sio(&mut self, offset: u32, value: u32) {
        self.write_sio_core(0, offset, value);
    }

    /// Write a SIO register for the given core, handling all side effects.
    ///
    /// Processes GPIO dirty marking and FIFO events (boot protocol or
    /// inter-core signaling) immediately. Use this from tests when
    /// bypassing the CPU instruction bus path.
    pub fn write_sio_core(&mut self, core_id: u32, offset: u32, value: u32) {
        let effect = self.periph.sio.write(core_id, offset, value);
        if (0x30..0x50).contains(&offset) {
            self.periph.sync_qspi();
        }
        match effect {
            crate::sio::SioWriteEffect::GpioDirty => self.effects.gpio_dirty = true,
            crate::sio::SioWriteEffect::FifoEvent { target_core } => {
                self.handle_fifo_event(target_core);
            }
            crate::sio::SioWriteEffect::None => {}
        }
    }

    /// Handle a FIFO event: boot protocol (if Core 1 not running) or inter-core signaling.
    fn handle_fifo_event(&mut self, target_core: u32) {
        if target_core == 1 && !self.periph.psm.done(16) {
            return;
        }
        if target_core == 1 && !self.core1.is_running() {
            self.run_core1_rom();
        } else {
            let target = if target_core == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            target.signal_event();
            if self.periph.clocks.asleep {
                self.select_sleep();
            }
        }
    }

    fn enter_core1_rom_wait(&mut self) {
        self.refresh_protection();
        // The real ROM takes several cycles to drain RX and send its ready
        // zero. Model those cycles as instantaneous, but retain its blocking
        // FIFO write when core 0's RX is full.
        self.periph.sio.fifo.drain_rx(1);
        self.rom_send = Some(RomSend {
            word: 0,
            launch: None,
        });
        self.run_core1_rom();
    }

    /// Advance the core 1 boot ROM (`wait_for_vector`) as far as the FIFOs
    /// allow: finish a blocked write to core 0, then answer the words core 0
    /// queued, oldest first. Each reply (echo, or 0 on a restart) is a
    /// blocking FIFO_WR plus SEV; core 1 starts only after its ENTRY echo is
    /// written.
    fn run_core1_rom(&mut self) {
        loop {
            if let Some(send) = self.rom_send {
                if self.periph.sio.read(1, 0x050) & 2 == 0 {
                    return;
                }
                self.periph.sio.fifo.push_rx(0, send.word);
                self.rom_send = None;
                if let Some((entry, sp, vtor)) = send.launch {
                    self.launch_core1(entry, sp, vtor);
                    self.core0.signal_event();
                    return;
                }
                self.core0.signal_event();
            }
            if self.core1.is_running() {
                return;
            }
            let Some(value) = self.periph.sio.fifo.pop_front_rx(1) else {
                return;
            };
            self.rom_send = Some(match self.boot_protocol.process(value) {
                BootAction::Reply(reply) => RomSend {
                    word: reply,
                    launch: None,
                },
                BootAction::Launch { entry, sp, vtor } => RomSend {
                    word: entry,
                    launch: Some((entry, sp, vtor)),
                },
            });
        }
    }

    /// Write an IO_BANK0 register, automatically marking GPIO dirty.
    ///
    /// FUNCSEL changes affect GPIO resolution, so this ensures the dirty
    /// flag is set for the next `step_one()` call.
    pub fn write_io_bank0(&mut self, addr: u32, value: u32) {
        self.periph
            .write_io(addr, value, WriteKind::Normal, self.current_tick.0);
        self.refresh_system_deadline();
        self.effects.gpio_dirty = true;
    }

    pub fn is_halted(&self) -> bool {
        self.halted
    }

    /// Check if a breakpoint is set at the given address.
    pub fn has_breakpoint_at(&self, addr: u32) -> bool {
        self.breakpoints.contains_key(&addr)
    }

    /// Returns whether the given core is in WFE sleep.
    pub fn is_wfe_sleeping(&self, core_id: usize) -> bool {
        if core_id == 0 {
            self.core0.is_wfe_sleeping()
        } else {
            self.core1.is_wfe_sleeping()
        }
    }

    /// Whether the core is suspended by WFE or WFI.
    pub fn is_sleeping(&self, core_id: usize) -> bool {
        if core_id == 0 {
            self.core0.is_sleeping()
        } else {
            self.core1.is_sleeping()
        }
    }

    /// Returns the event register state for the given core.
    pub fn event_register(&self, core_id: usize) -> bool {
        if core_id == 0 {
            self.core0.event_register()
        } else {
            self.core1.event_register()
        }
    }

    pub(crate) fn uart_stopped(&self, index: u8) -> bool {
        index < 2
            && (self.is_dormant() || self.periph.clocks.off & (gate::UART0 << (index * 2)) != 0)
    }
    pub fn is_dormant(&self) -> bool {
        self.periph.xosc.power != mimop_rp_common::Dormant::Running
    }
    #[cold]
    #[inline(never)]
    fn step_stopped(&mut self) -> Option<Tick> {
        if self.halted {
            None
        } else if self.wait_dormant(Tick(self.current_tick.0.saturating_add(1))) {
            Some(self.current_tick)
        } else {
            self.step_awake()
        }
    }
    #[cold]
    #[inline(never)]
    fn wait_dormant(&mut self, limit: Tick) -> bool {
        use mimop_rp_common::Dormant;
        let now = self.current_tick.0;
        let time = self.time().0;
        let mut end = limit.0;
        let mut external = self.periph.external_rtc();
        if let Dormant::ClockLost(next) = self.periph.xosc.power {
            if next <= now {
                self.periph.clocks.resus.expire(time);
                self.periph.refresh_sys_clock(now);
                self.refresh_system_deadline();
                return false;
            }
            end = end.min(next);
            // The RTC counts clk_rtc, not clk_sys.
            external = true;
        }
        if self.periph.xosc.power.waiting() {
            self.sample_gpio_irq();
            if external && self.periph.rtc.debug_read(0x2c) != 0
                || self.periph.io_bank0.pending_pins(2) != 0
                || self.periph.qspi.io.bank.pending_pins(2) != 0
            {
                let ready = if self.periph.xosc.power == Dormant::Xosc {
                    self.periph.xosc.write(
                        8,
                        0x77616b65,
                        mimop_rp_common::write_kind::WriteKind::Normal,
                        time,
                    );
                    self.periph.xosc.stable_at().unwrap_or(time + 1)
                } else {
                    time + self.periph.rosc.wake()
                };
                let ready = self.periph.sys_clock.tick(ready);
                self.periph.xosc.power = Dormant::Starting(ready);
            }
        }
        if let Dormant::Starting(ready) = self.periph.xosc.power {
            end = end.min(ready);
        }
        if external {
            if let Some(due) = self.periph.rtc.irq_deadline() {
                end = end.min(self.periph.sys_clock.tick(due.0).max(now));
            }
            self.periph
                .rtc
                .advance_to(Tick(self.periph.sys_clock.time(end)));
        }
        let n = end - now;
        self.periph
            .defer(if external { !gate::RTC } else { u64::MAX }, now, n);
        let span = self.periph.sys_clock.span(now, n);
        self.periph.usb.defer(span);
        self.periph.rosc.defer(time, span);
        self.core0.scs.systick.defer(now, n);
        self.core1.scs.systick.defer(now, n);
        self.periph.watchdog.defer(now, n);

        self.current_tick = Tick(end);
        if self.periph.xosc.power == Dormant::Starting(end) {
            self.periph.xosc.power = Dormant::Running;
            self.periph.refresh_sys_clock(end);
        }
        self.refresh_system_deadline();
        n != 0
    }
    fn waiting_external(&self) -> bool {
        self.clock_lost()
            || self.periph.xosc.power.held()
            || self.periph.xosc.power.waiting()
                && !(self.periph.external_rtc() && self.periph.rtc.irq_deadline().is_some())
                && self.periph.io_bank0.pending_pins(2) == 0
                && self.periph.qspi.io.bank.pending_pins(2) == 0
    }
    fn clock_lost(&self) -> bool {
        self.periph.xosc.power == mimop_rp_common::Dormant::ClockLost(u64::MAX)
    }
    pub fn halt_reason(&self) -> Option<&str> {
        self.halt_reason.as_deref().or_else(|| {
            use mimop_rp_common::Dormant;
            self.waiting_external().then_some(if self.clock_lost() {
                Dormant::CLOCK_LOST
            } else if self.periph.xosc.power.held() {
                Dormant::HELD
            } else {
                Dormant::EXTERNAL_WAIT
            })
        })
    }

    fn gdb_step(&mut self) -> Option<Tick> {
        self.gdb_execution = true;
        let result = self.step_one();
        self.gdb_execution = false;
        result
    }

    /// Returns a debug summary useful for test failure messages.
    /// Includes PC, tick, halt status, and UART TX buffer contents.
    pub fn debug_summary(&self) -> String {
        let mut s = format!(
            "core0: PC={:#010x} sleep={}",
            self.core0.cpu.pc,
            self.core0.is_sleeping()
        );
        if self.core1.is_running() {
            s.push_str(&format!(
                " | core1: PC={:#010x} sleep={}",
                self.core1.cpu.pc,
                self.core1.is_sleeping()
            ));
        }
        s.push_str(&format!(
            " | tick={} halted={}",
            self.current_tick.0, self.halted
        ));
        if let Some(reason) = &self.halt_reason {
            s.push_str(&format!(" reason={}", reason));
        }
        s.push_str(&format!(
            " gpio_out={:#010x} gpio_oe={:#010x}",
            self.resolved_gpio.out(),
            self.resolved_gpio.oe()
        ));
        s
    }

    pub(crate) fn debug_io_write(&mut self, core: usize, address: u32, bytes: &[u8]) -> bool {
        mimop_rp_common::write_kind::bus_transfers(address, bytes)
            .all(|(address, b)| self.debug_io_transfer(core, address, b))
    }

    fn debug_io_transfer(&mut self, core: usize, address: u32, bytes: &[u8]) -> bool {
        let (nvic, master) = if core == 0 {
            (&mut self.core0.scs, MasterId::Cpu0)
        } else {
            (&mut self.core1.scs, MasterId::Cpu1)
        };
        let mut bus = SystemBus {
            bus: &mut self.bus,
            nvic,
            ipsr: [0; 2],
            core_id: core as u32,
            periph: &mut self.periph,
            dma: &mut self.dma,
            current_tick: self.current_tick,
            profile: &mut ProfileCounters::new(),
            effects: &mut self.effects,
        };
        let result = match bytes {
            [v] => bus.write8(&master, address, *v),
            [lo, hi] if address.is_multiple_of(2) => {
                bus.write16(&master, address, u16::from_le_bytes([*lo, *hi]))
            }
            [a, b, c, d] if address.is_multiple_of(4) => {
                bus.write32(&master, address, u32::from_le_bytes([*a, *b, *c, *d]))
            }
            _ => return false,
        };
        self.consume_step_effects();
        self.settle_gpio();
        if self.periph.i2c_bus.wired() {
            self.periph.sync_i2c(self.current_tick.0);
        }
        if self.periph.io_bank0.irq_enabled() {
            self.sample_gpio_irq();
        }
        self.refresh_system_deadline();
        result.is_ok()
    }

    /// Non-destructive peripheral register read for debugger access.
    /// Returns `None` for unmapped addresses. Does NOT pop FIFOs,
    /// clear read-clear bits, or latch timer values.
    /// Debugger read policy over [`decode_mmio`]: full visibility but
    /// strictly side-effect-free — no SIO spinlock acquire / FIFO pop, no
    /// UART DR pop, no timer latch.
    fn debug_read_peripheral(&self, address: u32) -> Option<u32> {
        match decode_mmio(address) {
            // TODO: use selected core_id when DebugTarget::read_memory
            // gains a core parameter (applies to Sio and Ppb arms).
            MmioRegion::Sio { offset: 4 } => {
                Some(self.periph.peripheral_input(self.periph.sio.gpio.input()))
            }
            MmioRegion::Sio { offset } => Some(self.periph.sio.debug_read(0, offset)),
            MmioRegion::Ppb => self
                .core0
                .scs
                .peek_with_ipsr(address, self.current_tick.0, self.core0.cpu.ipsr)
                .or_else(|| ppb_fallback(&self.core0.scs, address)),
            // debug_read_reg peeks the RX FIFO instead of popping it.
            MmioRegion::Pio { index, offset, .. } => {
                let pio = if index == 0 {
                    &self.periph.pio0
                } else {
                    &self.periph.pio1
                };
                Some(pio.debug_read_reg(offset))
            }
            MmioRegion::Dma { offset, .. } => Some(self.dma.read_reg(offset)),
            // debug_read: no latch side effect.
            MmioRegion::Timer { offset, .. } => {
                Some(self.periph.timer.debug_read(self.current_tick, offset))
            }
            // debug_read peeks the FIFO instead of popping it.
            MmioRegion::Adc { offset, .. } => Some(self.periph.adc.debug_read(offset)),
            MmioRegion::Pwm { offset, .. } => {
                debug_assert!(!self.periph.pwm.is_lazy());
                Some(self.periph.pwm.debug_read(offset))
            }
            MmioRegion::Rtc { offset, .. } => Some(self.periph.rtc.debug_read(offset)),
            // read() is non-destructive for every offset incl. DR (peeks).
            MmioRegion::Uart { index, offset, .. } => {
                let uart = if index == 0 {
                    &self.periph.uart0
                } else {
                    &self.periph.uart1
                };
                Some(uart.read(offset))
            }
            // read() is non-destructive (DR peeks the RX FIFO front).
            MmioRegion::Spi { index, offset, .. } => {
                let spi = if index == 0 {
                    &self.periph.spi0
                } else {
                    &self.periph.spi1
                };
                Some(spi.read(offset))
            }
            // read() is non-destructive (IC_DATA_CMD peeks the RX FIFO front;
            // IC_CLR_* peeks as cleared sources).
            MmioRegion::I2c { index, offset, .. } => {
                let i2c = if index == 0 {
                    &self.periph.i2c0
                } else {
                    &self.periph.i2c1
                };
                Some(i2c.read(offset))
            }
            MmioRegion::Other { addr, .. } => {
                if self.periph.io_bank0.contains(addr) {
                    return Some(self.periph.read_io(addr));
                }
                sysctrl::read(&self.periph, addr, self.current_tick.0)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// DebugTarget implementation
// ---------------------------------------------------------------------------

/// ARM Cortex-M0+ register count for DebugTarget.
/// 0-15: r0-r15, 16: xPSR, 17: MSP, 18: PSP, 19: PRIMASK,
/// 20: BASEPRI (stub 0), 21: FAULTMASK (stub 0), 22: CONTROL.
const ARM_CM0_REGISTER_COUNT: RegisterId = 23;

impl DebugTarget for Rp2040System {
    fn halt(&mut self, core: CoreId) {
        if (core as usize) < 2 {
            self.debug_halted[core as usize] = true;
            self.refresh_watchdog_debug_pause();
        }
    }

    fn resume(&mut self, core: CoreId) {
        let idx = core as usize;
        if idx < 2 {
            // If the core is currently at a breakpoint, set skip flag so
            // run_until_stop() executes the instruction before re-checking.
            let pc = if idx == 0 {
                self.core0.cpu.pc
            } else {
                self.core1.cpu.pc
            };
            if self.breakpoints.contains_key(&pc) {
                self.skip_bp_once[idx] = true;
            }
            self.debug_halted[idx] = false;
            self.refresh_watchdog_debug_pause();
        }
    }

    fn single_step(&mut self, core: CoreId) -> StopReason {
        if self.is_dormant() {
            return StopReason::Dormant;
        }
        let core_idx = core as usize;
        if core_idx >= 2 {
            return StopReason::Error("invalid core ID".into());
        }

        // Halt the OTHER core to ensure only the selected core advances.
        let other = 1 - core_idx;
        let other_was_halted = self.debug_halted[other];
        self.debug_halted[other] = true;
        self.refresh_watchdog_debug_pause();

        // Check if the target core is not running (core1 not yet launched).
        if core_idx == 1 && !self.core1.is_running() {
            self.debug_halted[other] = other_was_halted;
            self.refresh_watchdog_debug_pause();
            return StopReason::Error("core is not running".into());
        }

        // Debug single-step must make progress from either WFE or WFI.
        if core_idx == 0 {
            self.core0.wake();
        } else {
            self.core1.wake();
        }

        // Clear halt on the selected core so step_cpu runs.
        self.select_sleep();
        // Also temporarily disable breakpoints to allow stepping over
        // an active breakpoint at the current PC.
        self.debug_halted[core_idx] = false;
        self.refresh_watchdog_debug_pause();
        let saved_breakpoints = std::mem::take(&mut self.breakpoints);

        // Run one full system step
        let result = if self.gdb_step().is_none() {
            StopReason::Error(
                self.halt_reason
                    .clone()
                    .unwrap_or_else(|| "system halted".into()),
            )
        } else if self.debug_halted[core_idx] {
            StopReason::Breakpoint(self.read_register(core, 15).unwrap())
        } else {
            StopReason::SingleStep
        };

        // Restore breakpoints and halt states
        self.breakpoints = saved_breakpoints;
        self.debug_halted[core_idx] = true;
        self.debug_halted[other] = other_was_halted;
        self.refresh_watchdog_debug_pause();
        result
    }

    fn reset(&mut self) {
        // Save memory image and boot parameters so the loaded firmware
        // survives. Debugger reset restarts from the reset vector.
        //
        // Note: current SRAM contents (including runtime modifications) are
        // preserved, matching real hardware behavior — a hardware reset does
        // NOT clear RAM. The firmware's crt0/startup code is responsible for
        // re-initializing .bss and .data from flash on restart.
        let rom_snapshot = self.bus.rom().clone();
        let xip_snapshot = self.bus.flash().clone();
        let flash_model = self.periph.qspi.flash.clone();
        let (exact, strict) = self.periph.qspi.cache_options();
        let sram_snapshot = self.bus.sram().clone();
        let boot_params = self.boot_params.take();
        let boot_mode = self.boot_mode.clone();
        let image_loaded = self.image_loaded;
        // Preserve externally injected GPIO state — reset disconnects the
        // SoC, not the external wiring (board, circuit, test harness).
        let now = self.time().0;
        let mut strips = std::mem::take(&mut self.periph.strips);
        strips.rebase(now);
        let spi_bus = std::mem::take(&mut self.periph.spi_bus);
        let mut i2c_bus = std::mem::take(&mut self.periph.i2c_bus);
        let usb = std::mem::take(&mut self.periph.usb);
        let old_clock = self.periph.sys_clock.clone();
        let ext_gpio = self.external_gpio_input;
        let board_gpio = self.board_gpio_input;
        let circuit_gpio = self.circuit_gpio_input;
        let errata = self.errata;
        let variant = self.variant;
        let fault_policy = self.fault_policy;
        let bootsel = self.periph.bootsel;
        let mut lenient_mmio = self.lenient_mmio.take();
        if let Some(store) = &mut lenient_mmio {
            store.clear_values();
        }

        *self = Rp2040System::with_errata(errata.config(variant, ERRATA))
            .expect("preserved RP2040 variant");
        self.periph.strips = strips;
        self.periph.spi_bus = spi_bus;
        self.periph.i2c_bus.inherit_targets(&mut i2c_bus);
        self.periph.usb = usb;
        self.periph.reset_usb(0);
        self.boot_mode = boot_mode;
        self.image_loaded = image_loaded;
        self.periph.rom_flash = matches!(self.boot_mode, crate::bootrom::BootMode::RomFlash(_));
        self.periph.bootsel = bootsel;
        self.periph.sys_clock.set_fixed(0, old_clock.fixed());
        if self.periph.rom_flash {
            self.periph.start_clocks_from_reset(0);
        }
        self.periph.qspi.flash = flash_model;
        self.periph.qspi.reset_xip_ctrl();
        self.periph.sync_qspi();
        self.fault_policy = fault_policy;
        self.lenient_mmio = lenient_mmio;
        self.errata = errata;
        self.periph
            .watchdog
            .set_decrement(if errata.has(RP2040_E1) { 2 } else { 1 }, 0);

        // Restore memory contents
        *self.bus.rom_mut() = rom_snapshot;
        *self.bus.flash_mut() = xip_snapshot;
        self.configure_xip_cache(exact, strict);
        *self.bus.sram_mut() = sram_snapshot;
        // Restore GPIO inputs
        self.external_gpio_input = ext_gpio;
        self.board_gpio_input = board_gpio;
        self.circuit_gpio_input = circuit_gpio;
        self.merge_gpio_drives();

        // Restore boot parameters (entry point, SP, VTOR)
        if let Some(params) = &boot_params {
            self.periph.direct_adc_pads(self.errata);
            self.core0.cpu.pc = params.entry_point;
            self.core0.cpu.sp_main = params.initial_sp;
            self.core0
                .scs
                .write(0xE000ED08, params.vtor, self.current_tick.0);
        }
        self.boot_params = boot_params;
        if let crate::bootrom::BootMode::RomFlash(rom) = &self.boot_mode {
            self.core0.cpu.pc = rom.reset_pc();
            self.core0.cpu.sp_main = rom.initial_sp();
            self.core0.scs.write(0xE000ED08, 0, self.current_tick.0);
            self.boot_params = None;
        }

        // Propagate restored GPIO inputs into resolved state so the first
        // instruction after reset sees correct pin levels.
        self.refresh_protection();
        self.resolve_gpio();
        let pin_levels = self.gpio_pin_level();
        self.periph.sio.gpio.set_input(pin_levels);
        let time = self.time().0;
        let p = &mut self.periph;
        p.io_bank0
            .sample_uart_inputs(time, pin_levels.into(), &mut p.uart0, &mut p.uart1);
        self.periph
            .spi_bus
            .pads(&self.periph.io_bank0, pin_levels.into());
        self.sample_strip();
    }

    fn is_halted(&self, core: CoreId) -> bool {
        let core_idx = core as usize;
        if core_idx >= 2 {
            return true;
        }
        self.debug_halted[core_idx] || self.halted
    }

    fn read_register(&self, core: CoreId, reg: RegisterId) -> Option<u32> {
        let cpu = match core {
            0 => &self.core0.cpu,
            1 => &self.core1.cpu,
            _ => return None,
        };
        mimop_cortex_m::v6m::debug_regs::read_debug_register(cpu, reg)
    }

    fn write_register(&mut self, core: CoreId, reg: RegisterId, value: u32) -> bool {
        let cpu = match core {
            0 => &mut self.core0.cpu,
            1 => &mut self.core1.cpu,
            _ => return false,
        };
        let ok = mimop_cortex_m::v6m::debug_regs::write_debug_register(cpu, reg, value);
        self.refresh_protection();
        ok
    }

    fn register_count(&self) -> RegisterId {
        ARM_CM0_REGISTER_COUNT
    }

    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let mut count = 0;
        for (i, byte) in buf.iter_mut().enumerate() {
            let a = addr.wrapping_add(i as u32);
            if let Some(v) = self
                .bus
                .rom()
                .read8(a)
                .or_else(|| self.bus.peek_xip8(a))
                .or_else(|| self.bus.sram().read8(a))
            {
                *byte = v;
                count += 1;
            } else if let Some(word) = self.debug_read_peripheral(a & !3) {
                // MMIO: extract the requested byte from the 32-bit register
                let byte_idx = a & 3;
                *byte = (word >> (byte_idx * 8)) as u8;
                count += 1;
            } else {
                break;
            }
        }
        count
    }

    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        if addr >= 0x4000_0000 {
            return if self.debug_io_write(0, addr, data) {
                data.len()
            } else {
                0
            };
        }
        let mut count = 0;
        for (i, &byte) in data.iter().enumerate() {
            let a = addr.wrapping_add(i as u32);
            // Debug writes bypass read-only (software breakpoints in flash/XIP).
            // Try ROM, flash, then SRAM.
            if self.bus.rom_mut().debug_write8(a, byte)
                || self.bus.flash_mut().debug_write8(a, byte)
                || self.bus.sram_mut().debug_write8(a, byte)
            {
                count += 1;
            } else {
                break;
            }
        }
        if count > 0 {
            // Memory writes may invalidate decode cache
            self.core0.invalidate_decode_cache();
            self.core1.invalidate_decode_cache();
            self.poll_lap_cache.lap = None;
        }
        count
    }

    fn set_breakpoint(&mut self, addr: u32) -> Option<BreakpointId> {
        if self.breakpoints.contains_key(&addr) {
            return None; // Already set at this address
        }
        // Reject addresses that are not in executable memory regions.
        let executable = self.bus.rom().read8(addr).is_some()
            || self.bus.peek_xip8(addr).is_some()
            || self.bus.sram().read8(addr).is_some();
        if !executable {
            return None;
        }
        let id = BreakpointId(self.next_bp_id);
        self.next_bp_id += 1;
        self.breakpoints.insert(addr, id);
        Some(id)
    }

    fn clear_breakpoint(&mut self, id: BreakpointId) -> bool {
        if let Some(addr) = self
            .breakpoints
            .iter()
            .find(|&(_, &v)| v == id)
            .map(|(&k, _)| k)
        {
            self.breakpoints.remove(&addr);
            true
        } else {
            false
        }
    }

    fn core_count(&self) -> CoreId {
        2
    }

    fn current_tick(&self) -> Tick {
        self.time()
    }

    fn run_until_stop(&mut self, limit: Tick) -> StopReason {
        // NOTE: Currently single-threaded — `halt()` cannot be called while
        // this loop is running. Async halt (e.g., GDB Ctrl+C) requires an
        // atomic halt_requested flag, for a
        // (GDB RSP server with non-blocking I/O).
        while self.time() < limit && !self.halted {
            if self.is_dormant() {
                if self.waiting_external() {
                    return StopReason::Dormant;
                }
                if self.wait_dormant(Tick(self.periph.sys_clock.tick(limit.0))) {
                    continue;
                }
            }
            // Check breakpoints before stepping (skip if resume just cleared
            // the halt at this address — allows continuing past a breakpoint).
            if !self.debug_halted[0] && self.breakpoints.contains_key(&self.core0.cpu.pc) {
                if self.skip_bp_once[0] {
                    self.skip_bp_once[0] = false;
                } else {
                    self.debug_halted[0] = true;
                    self.refresh_watchdog_debug_pause();
                    return StopReason::Breakpoint(self.core0.cpu.pc);
                }
            } else {
                self.skip_bp_once[0] = false;
            }
            if self.core1.is_running()
                && !self.debug_halted[1]
                && self.breakpoints.contains_key(&self.core1.cpu.pc)
            {
                if self.skip_bp_once[1] {
                    self.skip_bp_once[1] = false;
                } else {
                    self.debug_halted[1] = true;
                    self.refresh_watchdog_debug_pause();
                    return StopReason::Breakpoint(self.core1.cpu.pc);
                }
            } else {
                self.skip_bp_once[1] = false;
            }

            // If all active cores are debug-halted, return halt
            let core0_stopped = self.debug_halted[0];
            let core1_stopped = !self.core1.is_running() || self.debug_halted[1];
            if core0_stopped && core1_stopped {
                return StopReason::HaltRequest;
            }

            if self.gdb_step().is_none() {
                return StopReason::Error(
                    self.halt_reason
                        .clone()
                        .unwrap_or_else(|| "system halted".into()),
                );
            }
            if !core0_stopped && self.debug_halted[0] {
                return StopReason::Breakpoint(self.core0.cpu.pc);
            }
            if !core1_stopped && self.debug_halted[1] {
                return StopReason::Breakpoint(self.core1.cpu.pc);
            }
        }
        // Final breakpoint check — catches hits that land on the tick-limit boundary.
        if !self.debug_halted[0] && self.breakpoints.contains_key(&self.core0.cpu.pc) {
            self.debug_halted[0] = true;
            self.refresh_watchdog_debug_pause();
            return StopReason::Breakpoint(self.core0.cpu.pc);
        }
        if self.core1.is_running()
            && !self.debug_halted[1]
            && self.breakpoints.contains_key(&self.core1.cpu.pc)
        {
            self.debug_halted[1] = true;
            self.refresh_watchdog_debug_pause();
            return StopReason::Breakpoint(self.core1.cpu.pc);
        }
        StopReason::HaltRequest
    }
}

// ---------------------------------------------------------------------------
fn io_data(value: u32, width: u32) -> u32 {
    mimop_rp_common::write_kind::io_data(0, value, width)
}

// Only validated memory and PIO FIFO slots enter this path.
struct LocalDmaBus<'a> {
    bus: &'a mut ArbitratedBus,
    periph: &'a mut Peripherals,
    current_tick: Tick,
}
impl LocalDmaBus<'_> {
    fn read32(&mut self, address: u32) -> Option<u32> {
        // Memory (ROM, SRAM)
        if let Ok(v) = self.bus.read32(&MasterId::Dma, address) {
            return Some(v);
        }
        // Peripherals
        self.route_read32(address)
    }

    fn read16(&mut self, address: u32) -> Option<u16> {
        if let Ok(v) = self.bus.read16(&MasterId::Dma, address) {
            return Some(v);
        }
        if let Some(word) = self.route_read32(address & !3) {
            let hw_idx = (address >> 1) & 1;
            return Some((word >> (hw_idx * 16)) as u16);
        }
        None
    }

    fn read8(&mut self, address: u32) -> Option<u8> {
        if let Ok(v) = self.bus.read8(&MasterId::Dma, address) {
            return Some(v);
        }
        if let Some(word) = self.route_read32(address & !3) {
            let byte_idx = address & 3;
            return Some((word >> (byte_idx * 8)) as u8);
        }
        None
    }

    fn write32(&mut self, address: u32, value: u32) -> bool {
        if self.bus.write32(&MasterId::Dma, address, value).is_ok() {
            return true;
        }
        self.route_write32(address, value)
    }

    fn write16(&mut self, address: u32, value: u16) -> bool {
        if self.bus.write16(&MasterId::Dma, address, value).is_ok() {
            return true;
        }
        self.route_write32(address & !3, io_data(value.into(), 2))
    }

    fn write8(&mut self, address: u32, value: u8) -> bool {
        if self.bus.write8(&MasterId::Dma, address, value).is_ok() {
            return true;
        }
        self.route_write32(address & !3, io_data(value.into(), 1))
    }

    fn route_read32(&mut self, address: u32) -> Option<u32> {
        let MmioRegion::Pio { index, offset, .. } = decode_mmio(address) else {
            return None;
        };
        let pio = if index == 0 {
            &mut self.periph.pio0
        } else {
            &mut self.periph.pio1
        };
        Some(pio.cpu_read(offset))
    }
    fn route_write32(&mut self, address: u32, value: u32) -> bool {
        let MmioRegion::Pio {
            index,
            offset,
            write_kind,
        } = decode_mmio(address)
        else {
            return false;
        };
        let pio = if index == 0 {
            &mut self.periph.pio0
        } else {
            &mut self.periph.pio1
        };
        pio.write_reg(offset, value, write_kind, self.current_tick);
        true
    }
}
// SystemBus — CPU's view of the bus fabric
// ---------------------------------------------------------------------------

/// Decode-cache lookup that fills a miss from the bus first, so each
/// execute loop has a single `execute_decoded` call site (`execute_insn` is
/// `#[inline(always)]`, so every call site is a full interpreter copy).
///
/// A miss marks the instruction's SRAM line(s) before it executes: a store
/// can rewrite this very instruction on its first execution, and the
/// resulting `code_dirty` flushes the entry inserted here before the next
/// fetch.
#[inline(always)]
fn cached_decode<'c, const WATCH: bool>(
    cache: &'c mut DecodeCache,
    cpu: &CpuState,
    bus: &mut CpuBus<'_, WATCH>,
    master: &MasterId,
) -> Result<(&'c DecodedInsn, u32, bool), execute::CpuError> {
    let mut slot = cache.slot(cpu.pc);
    if !slot.hit() {
        fill_decode_entry(&mut slot, cpu, bus, master)?;
        let (insn, width, full) = slot.into_decoded();
        // A fetch from MMIO breaks this tick's batch even for a quiet instruction.
        // Keep the cached flag unchanged: a hit does not fetch from the bus.
        return Ok((insn, width, full || bus.effects.batch_break));
    }
    Ok(slot.into_decoded())
}

/// A miss fetches, marks, and writes the selected slot in one cold call.
/// Fetch errors leave the old slot untouched.
#[cold]
#[inline(never)]
fn fill_decode_entry<const WATCH: bool>(
    slot: &mut crate::cpu::decode_cache::Slot<'_>,
    cpu: &CpuState,
    bus: &mut CpuBus<'_, WATCH>,
    master: &MasterId,
) -> Result<(), execute::CpuError> {
    let (insn, width) = execute::fetch_decode(cpu, bus, master)?;
    bus.bus.mark_code(cpu.pc, width);
    slot.fill(insn, width);
    Ok(())
}

/// System bus wrapper that routes accesses to the correct peripheral.
/// This implements `BusAccessor<MasterId>` to give the CPU access to
/// all memory and peripherals.
type SystemBus<'a> = CpuBus<'a, true>;
// Window admission excludes bus observers. MMIO writes can arm them
// during a multi-store, so its subsequent MMIO beats still check the deadline.
type QuietBus<'a> = CpuBus<'a, false>;

struct CpuBus<'a, const WATCH: bool> {
    bus: &'a mut ArbitratedBus,
    nvic: &'a mut RpScs,
    /// Per-core IPSR for ICSR.VECTACTIVE, captured when the bus is built. It
    /// is constant within a fused window: exception entry happens in the tick
    /// tail and an exception return leaves the window before the next fetch.
    ipsr: [u8; 2],
    core_id: u32,
    periph: &'a mut Peripherals,
    dma: &'a mut DmaController,
    current_tick: Tick,
    profile: &'a mut ProfileCounters,
    /// Bus side effects (GPIO dirty, code written, SIO FIFO events)
    /// propagated back to the step loop.
    effects: &'a mut StepEffects,
}

impl<'a, const WATCH: bool> CpuBus<'a, WATCH> {
    #[inline(always)]
    fn direct_pio_index(address: u32) -> Option<usize> {
        if (address & 0xFFEF_C000) == 0x5020_0000 {
            Some(((address >> 20) & 1) as usize)
        } else {
            None
        }
    }

    #[inline(always)]
    fn is_memory_candidate(address: u32) -> bool {
        // RP2040_MEMORY_MAP and ArbitratedBus's SimpleBus contain only ROM,
        // XIP and SRAM, all below the peripheral address space.
        address < 0x4000_0000
    }

    #[inline(always)]
    fn pio_access_stays_local(&self, region: &MmioRegion, is_write: bool) -> bool {
        if let MmioRegion::Pio { index, offset, .. } = region {
            let pio = if *index == 0 {
                &self.periph.pio0
            } else {
                &self.periph.pio1
            };
            pio.cpu_access_stays_local(*offset, is_write)
        } else {
            false
        }
    }

    fn write_narrow(&mut self, address: u32, value: u32, width: u32) -> Result<(), BusError> {
        if address >= 0xe000_0000 {
            return Err(BusError::Unmapped { address });
        }
        let word = address & !3;
        let data = if usb::DPRAM.contains(&address) {
            let shift = (address & 3) * 8;
            let mask = (u32::MAX >> (32 - width * 8)) << shift;
            (self.periph.usb.word(word).unwrap() & !mask) | (value << shift)
        } else {
            io_data(value, width)
        };
        self.route_write32(word, data)
            .then_some(())
            .ok_or(BusError::Unmapped { address })
    }

    /// CPU read policy over [`decode_mmio`]: full visibility, destructive
    /// reads (SIO FIFO pop, UART DR pop, timer latch). A GPIO_IN or FIFO_ST read
    /// is side-effect free and window-local: it never breaks the batch, and a
    /// core 0 read arms the polling fast-forward. TIMER time reads
    /// (TIMEHR/TIMELR/TIMERAWH/TIMERAWL) are likewise pure functions of the
    /// tick and stay window-local, with a core 0 read setting the timer
    /// dispatch hint.
    fn route_read32(&mut self, address: u32) -> Option<u32> {
        if self.current_tick.0 >= self.effects.inputs_known_until.0 && !self.effects.allows(address)
        {
            return None;
        }
        if self.periph.clocks.off != 0 && self.periph.clocks.off & gate::endpoint(address) != 0 {
            return None;
        }
        if let Some(index) = Self::direct_pio_index(address) {
            let offset = address & 0xFFF;
            let pio = if index == 0 {
                &mut self.periph.pio0
            } else {
                &mut self.periph.pio1
            };
            self.effects.batch_break |= !pio.cpu_access_stays_local(offset, false);
            self.effects.poll_hint |= PioBlock::is_poll_register(offset);
            return Some(pio.cpu_read(offset));
        }
        let region = decode_mmio(address);
        let sio_poll = matches!(region, MmioRegion::Sio { offset: 4 | 0x050 });
        let uart_poll = matches!(region, MmioRegion::Uart { offset: UARTFR, .. })
            && self.periph.uart_clock_refresh_at.is_none();
        let timer_time = matches!(
            region,
            MmioRegion::Timer {
                offset: 0x08 | 0x0C | 0x24 | 0x28,
                ..
            }
        );
        self.effects.batch_break |=
            !(sio_poll | uart_poll | timer_time) && !self.pio_access_stays_local(&region, false);
        if (sio_poll | uart_poll) && self.core_id == 0 {
            self.effects.poll_hint = true;
        }
        if timer_time && self.core_id == 0 {
            self.effects.poll_hint = true;
            self.effects.poll_timer = true;
        }
        match region {
            MmioRegion::Sio { offset: 4 | 8 } => {
                let shift = if address & 8 != 0 { 32 } else { 0 };
                let cfg = &self.periph.syscfg;
                let live = if shift == 0 {
                    self.periph.peripheral_input(self.periph.sio.gpio.input())
                } else {
                    self.periph.sio.read(self.core_id, 8)
                };
                Some(
                    (cfg.inputs.sample(
                        self.current_tick.0,
                        (live as u64) << shift,
                        (cfg.read(8 + (address & 0xfff)) as u64) << shift,
                    ) >> shift) as u32,
                )
            }
            MmioRegion::Sio { offset } => Some(self.periph.sio.read(self.core_id, offset)),
            MmioRegion::Ppb => {
                self.effects.cpu_flags |= CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
                self.nvic.read_with_ipsr(
                    address,
                    self.current_tick.0,
                    self.ipsr[self.core_id as usize],
                )
            }
            MmioRegion::Pio { index, offset, .. } => {
                let pio = if index == 0 {
                    &mut self.periph.pio0
                } else {
                    &mut self.periph.pio1
                };
                Some(pio.read_reg_mut(offset))
            }
            MmioRegion::Dma { offset, .. } => Some(self.dma.read_reg(offset)),
            MmioRegion::Timer { offset, .. } => {
                Some(self.periph.timer.read(self.current_tick, offset))
            }
            MmioRegion::Adc { offset, .. } => Some(self.periph.adc.read(offset)),
            MmioRegion::Pwm { offset, .. } => {
                self.periph.pwm.sync_lazy(self.current_tick.0);
                Some(self.periph.pwm.read(offset))
            }
            MmioRegion::Rtc { offset, .. } => {
                self.effects.sync_rtc(self.periph, self.current_tick);
                Some(self.periph.rtc.read(offset))
            }
            MmioRegion::Uart { index, offset, .. } => {
                self.periph.refresh_uart_clock_if_due(self.current_tick.0);
                let uart = if index == 0 {
                    &mut self.periph.uart0
                } else {
                    &mut self.periph.uart1
                };
                if offset == 0x000 {
                    let word = uart.read_dr();
                    if self.periph.io_bank0.modem_active() {
                        self.effects.gpio_dirty = true;
                        self.periph.sample_modem(self.current_tick.0);
                    }
                    Some(word)
                } else {
                    Some(uart.read(offset))
                }
            }
            MmioRegion::Spi { index, offset, .. } => {
                let spi = if index == 0 {
                    &mut self.periph.spi0
                } else {
                    &mut self.periph.spi1
                };
                if !spi.check_access(offset, None) {
                    self.periph.refresh_spi_due();
                    return Some(0);
                }
                if offset == SPI_DR_OFFSET {
                    let value = spi.read_dr();
                    if spi.rx_available() {
                        self.periph.sync_spi(self.current_tick.0)
                    } else {
                        self.periph.refresh_spi_due()
                    }
                    Some(value)
                } else {
                    Some(spi.read(offset))
                }
            }
            MmioRegion::I2c { index, offset, .. } => {
                let i2c = if index == 0 {
                    &mut self.periph.i2c0
                } else {
                    &mut self.periph.i2c1
                };
                if offset == IC_DATA_CMD {
                    let value = i2c.read_data_cmd();
                    self.periph.sync_i2c(self.current_tick.0);
                    Some(value)
                } else if i2c_offset_has_read_side_effect(offset) {
                    let value = i2c.read_clear(offset);
                    self.periph.sync_i2c(self.current_tick.0);
                    Some(value)
                } else {
                    Some(i2c.read(offset))
                }
            }
            MmioRegion::Other { addr, .. } => {
                if self.periph.io_bank0.contains(addr) {
                    return Some(self.periph.read_io(addr));
                }
                if (0x10..=0x15).contains(&(addr >> 24)) {
                    let offset = (addr & 0xffffff) % self.bus.flash().size() as u32;
                    self.periph.qspi.charge_read(
                        self.core_id as usize,
                        addr,
                        self.current_tick.0,
                        offset,
                    );
                    if self.periph.qspi.resume[self.core_id as usize] > self.current_tick.0 {
                        self.bus.set_xip_wait(true);
                    }
                }
                sysctrl::read_timed(self.periph, self.bus, addr, self.current_tick.0)
            }
        }
    }

    /// CPU write policy over [`decode_mmio`]: full visibility; SIO write
    /// effects (GPIO dirty, FIFO events) propagate to the step loop.
    fn route_write32(&mut self, address: u32, value: u32) -> bool {
        self.effects.wrote = true;
        if self.current_tick.0 >= self.effects.inputs_known_until.0 && !self.effects.allows(address)
        {
            return false;
        }
        if self.periph.clocks.off != 0 && self.periph.clocks.off & gate::endpoint(address) != 0 {
            return false;
        }
        if let Some(index) = Self::direct_pio_index(address) {
            let offset = address & 0xFFF;
            let write_kind = match (address >> 12) & 3 {
                1 => WriteKind::Xor,
                2 => WriteKind::Set,
                3 => WriteKind::Clr,
                _ => WriteKind::Normal,
            };
            let pio = if index == 0 {
                &mut self.periph.pio0
            } else {
                &mut self.periph.pio1
            };
            self.effects.batch_break |= !pio.cpu_access_stays_local(offset, true);
            pio.write_reg(offset, value, write_kind, self.current_tick);
            return true;
        }
        let region = decode_mmio(address);
        self.effects.batch_break |= !self.pio_access_stays_local(&region, true);
        match region {
            MmioRegion::Sio { offset } => {
                let effect = self.periph.sio.write(self.core_id, offset, value);
                if (0x30..0x50).contains(&offset) {
                    self.periph.sync_qspi();
                }
                match effect {
                    crate::sio::SioWriteEffect::GpioDirty => self.effects.gpio_dirty = true,
                    crate::sio::SioWriteEffect::FifoEvent { target_core } => {
                        // target_core is 0 or 1 (SIO FIFO is a 2-core mailbox)
                        self.effects.cpu_flags |= CPU_EFFECT_FIFO_CORE0 << target_core;
                    }
                    crate::sio::SioWriteEffect::None => {}
                }
                true
            }
            MmioRegion::Ppb => {
                self.effects.cpu_flags |= CPU_EFFECT_SYSTEM_DEADLINE_DIRTY | CPU_EFFECT_SIO_SETTLE;
                self.nvic.write(address, value, self.current_tick.0)
            }
            MmioRegion::Pio {
                index,
                offset,
                write_kind,
            } => {
                let pio = if index == 0 {
                    &mut self.periph.pio0
                } else {
                    &mut self.periph.pio1
                };
                pio.write_reg(offset, value, write_kind, self.current_tick);
                true
            }
            MmioRegion::Dma { offset, write_kind } => {
                self.dma
                    .write_reg_at(offset, value, write_kind, self.current_tick);
                true
            }
            MmioRegion::Timer { offset, write_kind } => {
                self.periph
                    .timer
                    .write_kind(self.current_tick, offset, value, write_kind);
                true
            }
            MmioRegion::Adc { offset, write_kind } => {
                let effective = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(
                        self.periph.adc.debug_read(offset)
                            & !mimop_rp_common::adc::w1c_mask(offset),
                        value,
                    )
                };
                let time = Tick(self.periph.sys_clock.time(self.current_tick.0));
                self.periph.adc.write(time, offset, effective);
                true
            }
            MmioRegion::Pwm { offset, write_kind } => {
                self.periph.pwm.sync_lazy(self.current_tick.0);
                let effective = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(
                        if offset == 0xa4 {
                            0
                        } else {
                            self.periph.pwm.read(offset)
                        },
                        value,
                    )
                };
                self.periph.pwm.write(offset, effective);
                // PWM outputs may have changed; re-resolve GPIO this step.
                self.effects.gpio_dirty = true;
                true
            }
            MmioRegion::Rtc { offset, write_kind } => {
                self.effects.sync_rtc(self.periph, self.current_tick);
                let effective = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(self.periph.rtc.debug_read(offset), value)
                };
                if offset == 12 && effective & 1 != 0 {
                    self.periph.refresh_rtc(self.current_tick.0);
                }
                let time = Tick(self.periph.sys_clock.time(self.current_tick.0));
                self.periph.rtc.write(time, offset, effective);
                true
            }
            MmioRegion::Uart {
                index,
                offset,
                write_kind,
            } => {
                self.periph.refresh_uart_clock_if_due(self.current_tick.0);
                let uart = if index == 0 {
                    &mut self.periph.uart0
                } else {
                    &mut self.periph.uart1
                };
                let effective = if write_kind == WriteKind::Normal || offset == 0 {
                    value
                } else {
                    write_kind.apply(uart.read(offset), value)
                };
                uart.write(offset, effective);
                if offset != 0 && self.periph.io_bank0.modem_active() {
                    self.effects.gpio_dirty = true;
                    self.periph.sample_modem(self.current_tick.0);
                }
                true
            }
            MmioRegion::Spi {
                index,
                offset,
                write_kind,
            } => {
                let spi = if index == 0 {
                    &mut self.periph.spi0
                } else {
                    &mut self.periph.spi1
                };
                // DR has read side effects -> never RMW; write raw.
                let effective = if write_kind == WriteKind::Normal || offset == SPI_DR_OFFSET {
                    value
                } else {
                    write_kind.apply(spi.read(offset), value)
                };
                if !spi.check_access(offset, Some(effective)) {
                    self.periph.refresh_spi_due();
                    return true;
                }
                spi.write(offset, effective);
                if offset != SPI_DR_OFFSET || !spi.shifting() {
                    self.periph.sync_spi(self.current_tick.0);
                    self.effects.gpio_dirty = true;
                }
                true
            }
            MmioRegion::I2c {
                index,
                offset,
                write_kind,
            } => {
                let i2c = if index == 0 {
                    &mut self.periph.i2c0
                } else {
                    &mut self.periph.i2c1
                };
                // IC_DATA_CMD has read side effects -> never RMW; write raw.
                let effective =
                    if write_kind == WriteKind::Normal || i2c_offset_has_read_side_effect(offset) {
                        value
                    } else {
                        write_kind.apply(i2c.read(offset), value)
                    };
                i2c.write(offset, effective);
                self.periph.sync_i2c(self.current_tick.0);
                true
            }
            MmioRegion::Other { addr, write_kind } => {
                let pins = &self.periph.qspi.io;
                let off = addr & 0xfff;
                let needs_flash = match addr & !0xfff {
                    0x4001_8000 => pins.needs_flash(off, value, write_kind),
                    0x4002_0000 => pins.pad_needs_flash(
                        off,
                        write_kind.apply(self.periph.qspi.peek(addr, self.periph.bootsel), value),
                    ),
                    _ => false,
                };
                if needs_flash {
                    // Route through the standard lenient warning/retry path.
                    return false;
                }
                if self.periph.io_bank0.contains(addr) {
                    self.periph
                        .write_io(addr, value, write_kind, self.current_tick.0);
                    self.effects.cpu_flags |= CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
                    if self.periph.i2c_bus.wired() {
                        self.periph.sync_i2c(self.current_tick.0);
                    }
                    self.effects.gpio_dirty = true;
                    return true;
                }
                {
                    if Watchdog::contains(addr) {
                        self.effects.cpu_flags |= CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
                    }
                    sysctrl::write(
                        self.periph,
                        self.bus,
                        self.effects,
                        addr,
                        value,
                        write_kind,
                        self.current_tick.0,
                    )
                }
            }
        }
    }
}

impl<const WATCH: bool> CpuBus<'_, WATCH> {
    #[inline(never)]
    fn read32_mmio(&mut self, address: u32) -> Result<u32, mimop::bus::BusError> {
        self.route_read32(address)
            .ok_or(mimop::bus::BusError::Unmapped { address })
    }
}

impl<const WATCH: bool> CpuBus<'_, WATCH> {
    #[cold]
    fn check_bus(&mut self, ctx: &MasterId, address: u32, dma: u8) -> Result<(), BusError> {
        if self.periph.clocks.blocked != 0 && self.periph.clocks.blocked & gate::infra(address) != 0
            || self.periph.syscfg.memory.until > self.current_tick.0
                && self
                    .periph
                    .syscfg
                    .memory
                    .blocked::<false>(address, self.current_tick.0)
        {
            return Err(BusError::AccessViolation { address });
        }
        if self.periph.busctrl.active() {
            self.periph.busctrl.access(
                self.current_tick.0,
                match *ctx {
                    MasterId::Cpu0 => 0,
                    MasterId::Cpu1 => 1,
                    MasterId::Dma => dma,
                },
                address,
            );
        }
        Ok(())
    }
}

impl<'a, const WATCH: bool> BusAccessor<MasterId> for CpuBus<'a, WATCH> {
    #[inline(always)]
    fn before_transfer(
        &mut self,
        _ctx: &MasterId,
        address: u32,
        words: u32,
    ) -> Result<(), BusError> {
        if !Self::is_memory_candidate(address)
            && self.current_tick.0 >= self.effects.inputs_known_until.0
            && !(0..words).all(|i| self.effects.allows(address.wrapping_add(i * 4)))
        {
            return Err(BusError::Unmapped { address });
        }
        Ok(())
    }

    fn read8(&mut self, ctx: &MasterId, address: u32) -> Result<u8, mimop::bus::BusError> {
        if WATCH && self.periph.clocks.bus_until > self.current_tick.0 {
            self.check_bus(ctx, address, 2)?;
        }
        self.profile.inc_bus_reads();
        // Memory is the common case; peripherals bypass its region scan.
        if Self::is_memory_candidate(address)
            && let Ok(v) = self.bus.read8(ctx, address)
        {
            return Ok(v);
        }
        // Try peripherals (read32 and extract byte)
        if let Some(word) = self.route_read32(address & !3) {
            let byte_idx = address & 3;
            return Ok((word >> (byte_idx * 8)) as u8);
        }
        Err(mimop::bus::BusError::Unmapped { address })
    }

    fn read16(&mut self, ctx: &MasterId, address: u32) -> Result<u16, mimop::bus::BusError> {
        if WATCH && self.periph.clocks.bus_until > self.current_tick.0 {
            self.check_bus(ctx, address, 2)?;
        }
        self.profile.inc_bus_reads();
        if Self::is_memory_candidate(address)
            && let Ok(v) = self.bus.read16(ctx, address)
        {
            return Ok(v);
        }
        if let Some(word) = self.route_read32(address & !3) {
            let hw_idx = (address >> 1) & 1;
            return Ok((word >> (hw_idx * 16)) as u16);
        }
        Err(mimop::bus::BusError::Unmapped { address })
    }

    // Memory reads belong in the execution loop. Whether that happens must not
    // depend on how large the peripheral route is.
    #[inline(always)]
    fn read32(&mut self, ctx: &MasterId, address: u32) -> Result<u32, mimop::bus::BusError> {
        if WATCH && self.periph.clocks.bus_until > self.current_tick.0 {
            self.check_bus(ctx, address, 2)?;
        }
        self.profile.inc_bus_reads();
        if Self::is_memory_candidate(address)
            && let Some(v) = self.bus.peek_read32(address)
        {
            return Ok(v);
        }
        self.read32_mmio(address)
    }

    #[inline(never)]
    fn write8(
        &mut self,
        ctx: &MasterId,
        address: u32,
        value: u8,
    ) -> Result<(), mimop::bus::BusError> {
        if (WATCH || !Self::is_memory_candidate(address))
            && self.periph.clocks.bus_until > self.current_tick.0
        {
            self.check_bus(ctx, address, 3)?;
        }
        self.profile.inc_bus_writes();
        if Self::is_memory_candidate(address) && self.bus.write8(ctx, address, value).is_ok() {
            return Ok(());
        }
        self.write_narrow(address, value.into(), 1)
    }

    #[inline(never)]
    fn write16(
        &mut self,
        ctx: &MasterId,
        address: u32,
        value: u16,
    ) -> Result<(), mimop::bus::BusError> {
        if (WATCH || !Self::is_memory_candidate(address))
            && self.periph.clocks.bus_until > self.current_tick.0
        {
            self.check_bus(ctx, address, 3)?;
        }
        self.profile.inc_bus_writes();
        if Self::is_memory_candidate(address) && self.bus.write16(ctx, address, value).is_ok() {
            return Ok(());
        }
        self.write_narrow(address, value.into(), 2)
    }

    fn write32(
        &mut self,
        ctx: &MasterId,
        address: u32,
        value: u32,
    ) -> Result<(), mimop::bus::BusError> {
        if (WATCH || !Self::is_memory_candidate(address))
            && self.periph.clocks.bus_until > self.current_tick.0
        {
            self.check_bus(ctx, address, 3)?;
        }
        self.profile.inc_bus_writes();
        if Self::is_memory_candidate(address) && self.bus.write32(ctx, address, value).is_ok() {
            return Ok(());
        }
        if self.route_write32(address, value) {
            return Ok(());
        }
        Err(mimop::bus::BusError::Unmapped { address })
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Strip APB SET/CLR/XOR alias bits for addresses in the APB range.
/// Address-decode result for the RP2040 MMIO space (everything the
/// `ArbitratedBus` memory regions don't claim).
///
/// The decode is shared by the three bus masters' routing paths — CPU
/// (`SystemBus`), DMA (`LocalDmaBus`) and the debugger
/// (`debug_read_peripheral`) — so the address map has a single source of
/// truth. Which regions a master may access, and whether its reads are
/// destructive, deliberately stays in each path's `match` arms: the three
/// paths have different *policies* over the same *map* (X-B0;
/// smart-friend review 2026-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MmioRegion {
    /// SIO (0xD0000000..0xD0000200): register offset. CPU-only; SIO has
    /// its own SET/CLR/XOR *register offsets*, not address aliases.
    Sio { offset: u32 },
    /// PPB / SCS (>= 0xE0000000). The per-core SCS decodes the full
    /// address, so no offset is extracted. CPU-only.
    Ppb,
    /// PIO0/PIO1 (4KB register blocks with their own atomic-alias scheme).
    Pio {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// DMA controller registers (0x50000000, 4KB).
    Dma { offset: u32, write_kind: WriteKind },
    /// TIMER registers (0x40054000, 4KB).
    Timer { offset: u32, write_kind: WriteKind },
    /// ADC registers (0x4004c000, 4KB).
    Adc { offset: u32, write_kind: WriteKind },
    /// PWM registers (0x40050000, 4KB).
    Pwm { offset: u32, write_kind: WriteKind },
    /// RTC registers (0x4005c000, 4KB).
    Rtc { offset: u32, write_kind: WriteKind },
    /// UART0/UART1 registers. Offset 0x000 is the side-effect DR.
    Uart {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// SPI0/SPI1 (PL022) registers. Offset 0x008 is the side-effect DR.
    Spi {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// I2C0/I2C1 (DW_apb_i2c) registers. Offset 0x010 (IC_DATA_CMD) and the
    /// IC_CLR_* registers (0x40..0x68) have read side effects.
    I2c {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// Anything else: alias-stripped address for the IO_BANK0 / CLOCKS /
    /// stub `contains()` scans (and ultimately "unmapped").
    Other { addr: u32, write_kind: WriteKind },
}

/// SSPDR offset within a PL022 SPI block. Reads/writes here have FIFO
/// side effects, so they bypass read-modify-write alias semantics.
const SPI_DR_OFFSET: u32 = 0x008;

/// Whether an I2C register offset has read side effects (RX FIFO pop on
/// IC_DATA_CMD, latched-source clear on IC_CLR_*). Such reads must be routed
/// through the destructive accessors and never participate in RMW aliasing.
fn i2c_offset_has_read_side_effect(offset: u32) -> bool {
    // IC_DATA_CMD (0x10): destructive RX FIFO pop.
    // IC_CLR_INTR (0x40) .. IC_CLR_GEN_CALL (0x68): clear-on-read.
    offset == IC_DATA_CMD
        || offset == mimop_rp_common::dw_apb_i2c::IC_CLR_RESTART_DET
        || (0x40..=0x68).contains(&offset)
}

/// Decode an MMIO address into its region + register offset + atomic-alias
/// write semantics. Pure address math — no peripheral access.
fn decode_mmio(address: u32) -> MmioRegion {
    if (0xD0000000..0xD0000200).contains(&address) {
        return MmioRegion::Sio {
            offset: address - 0xD0000000,
        };
    }
    if address >= 0xE0000000 {
        return MmioRegion::Ppb;
    }
    if address & !0x3fff == 0x5000_0000 {
        let (write_kind, addr) = WriteKind::from_apb_address(address);
        return MmioRegion::Dma {
            offset: addr - 0x5000_0000,
            write_kind,
        };
    }
    // PIO blocks sit above the APB alias range and carry their own
    // +0x1000/+0x2000/+0x3000 alias scheme.
    if (0x50200000..0x50204000).contains(&address) {
        let (offset, write_kind) = pio_decode_alias(address, 0x50200000);
        return MmioRegion::Pio {
            index: 0,
            offset,
            write_kind,
        };
    }
    if (0x50300000..0x50304000).contains(&address) {
        let (offset, write_kind) = pio_decode_alias(address, 0x50300000);
        return MmioRegion::Pio {
            index: 1,
            offset,
            write_kind,
        };
    }
    // APB atomic-alias decode (XOR/SET/CLR at +0x1000/+0x2000/+0x3000).
    let (write_kind, addr) = if (0x40000000..0x50200000).contains(&address)
        && !(0x5010_0000..0x5011_0000).contains(&address)
    {
        WriteKind::from_apb_address(address)
    } else {
        (WriteKind::Normal, address)
    };
    if (0x40054000..0x40055000).contains(&addr) {
        return MmioRegion::Timer {
            offset: addr - 0x40054000,
            write_kind,
        };
    }
    if (ADC_BASE..ADC_BASE + ADC_SIZE).contains(&addr) {
        return MmioRegion::Adc {
            offset: addr - ADC_BASE,
            write_kind,
        };
    }
    if (0x40050000..0x40051000).contains(&addr) {
        return MmioRegion::Pwm {
            offset: addr - 0x40050000,
            write_kind,
        };
    }
    if (RTC_BASE..RTC_BASE + RTC_SIZE).contains(&addr) {
        return MmioRegion::Rtc {
            offset: addr - RTC_BASE,
            write_kind,
        };
    }
    if (UART0_BASE..UART0_BASE + UART_SIZE).contains(&addr) {
        return MmioRegion::Uart {
            index: 0,
            offset: addr - UART0_BASE,
            write_kind,
        };
    }
    if (UART1_BASE..UART1_BASE + UART_SIZE).contains(&addr) {
        return MmioRegion::Uart {
            index: 1,
            offset: addr - UART1_BASE,
            write_kind,
        };
    }
    if (SPI0_BASE..SPI0_BASE + SPI_SIZE).contains(&addr) {
        return MmioRegion::Spi {
            index: 0,
            offset: addr - SPI0_BASE,
            write_kind,
        };
    }
    if (SPI1_BASE..SPI1_BASE + SPI_SIZE).contains(&addr) {
        return MmioRegion::Spi {
            index: 1,
            offset: addr - SPI1_BASE,
            write_kind,
        };
    }
    if (I2C0_BASE..I2C0_BASE + I2C_SIZE).contains(&addr) {
        return MmioRegion::I2c {
            index: 0,
            offset: addr - I2C0_BASE,
            write_kind,
        };
    }
    if (I2C1_BASE..I2C1_BASE + I2C_SIZE).contains(&addr) {
        return MmioRegion::I2c {
            index: 1,
            offset: addr - I2C1_BASE,
            write_kind,
        };
    }
    // §2.6.3. SSI and XIP control use the same atomic address bits.
    if matches!(address & !0x3fff, 0x1400_0000 | 0x1800_0000) {
        let (write_kind, addr) = WriteKind::from_apb_address(address);
        return MmioRegion::Other { addr, write_kind };
    }
    MmioRegion::Other { addr, write_kind }
}

/// Decode PIO alias address to (register_offset, WriteKind).
/// PIO blocks use +0x1000/+0x2000/+0x3000 for SET/CLR/XOR aliases
/// (outside normal APB alias range).
fn pio_decode_alias(address: u32, base: u32) -> (u32, WriteKind) {
    let relative = address - base;
    let alias_block = relative / 0x1000;
    let offset = relative % 0x1000;
    let write_kind = match alias_block {
        0 => WriteKind::Normal,
        1 => WriteKind::Xor,
        2 => WriteKind::Set,
        3 => WriteKind::Clr,
        _ => WriteKind::Normal,
    };
    (offset, write_kind)
}

#[cfg(test)]
mod tests {
    mod gpio_irq;
    mod gpio_overrides;
    use super::{BusAccessor, DecodedInsn, MasterId, Rp2040System};

    const SRAM: u32 = 0x2000_0000;
    const FLASH: u32 = 0x1000_0000;

    mod dma_pwm;

    #[test]
    fn cold_loop_stays_resident() {
        // Period 31 distinguishes aliases at both 8 and 16 KiB.
        let mut code: Vec<u16> = (0..12 * 1024).map(|i| 0x3001 + i % 31).collect();
        code.push(0x4738); // BX r7
        let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
        let mut sys = Rp2040System::new();
        sys.bus.sram_mut().load(SRAM, &bytes);
        sys.core0.cpu.pc = SRAM;
        sys.core0.cpu.r[7] = SRAM | 1;
        sys.run_until(mimop::time::Tick(code.len() as u64));
        assert_eq!(sys.core0.cpu.pc, SRAM);
        let cache = sys.core0.as_parts_mut().2;
        for i in 0..code.len() {
            let pc = SRAM + 2 * i as u32;
            assert!(cache.lookup(pc).is_some(), "miss at {pc:#x}");
        }
    }

    #[test]
    fn adjacent_store_preserves_flash_and_other_sram_lines() {
        let mut sys = Rp2040System::new();
        sys.flush_dirty();
        for pc in [SRAM, SRAM + 32, FLASH + 64] {
            sys.bus.mark_code(pc, 2);
            sys.core0.as_parts_mut().2.insert(pc, DecodedInsn::Nop, 2);
        }
        sys.bus.write8(&MasterId::Cpu0, SRAM + 31, 1).unwrap();
        sys.flush_dirty();
        let cache = sys.core0.as_parts_mut().2;
        assert!(cache.lookup(SRAM).is_none());
        assert!(cache.lookup(FLASH + 64).is_some());
        assert!(cache.lookup(SRAM + 32).is_some());
        assert!(!sys.bus.dma_write_hits_code(SRAM, 1));
        assert!(sys.bus.dma_write_hits_code(SRAM + 32, 1));
        sys.bus.write8(&MasterId::Cpu0, SRAM + 31, 2).unwrap();
        assert!(!sys.bus.is_code_dirty());
    }

    proptest::proptest! {
        #[test]
        fn cached_bytes_remain_marked(
            ops in proptest::collection::vec(
                (0..5u32, 0..128u32, proptest::bool::ANY, proptest::bool::ANY),
                1..100,
            )
        ) {
            let mut sys = Rp2040System::new();
            sys.flush_dirty();
            for (op, offset, wide, flash) in ops {
                let written = if op < 2 {
                    let pc = (if flash { FLASH } else { SRAM }) + (offset & !1);
                    let width = if wide { 4 } else { 2 };
                    sys.bus.mark_code(pc, width);
                    let core = if op == 0 { &mut sys.core0 } else { &mut sys.core1 };
                    core.as_parts_mut().2.insert(pc, DecodedInsn::Nop, width);
                    0..0
                } else {
                    let width = 1 << (op - 2);
                    let addr = SRAM + (offset & !(width - 1));
                    match width {
                        1 => sys.bus.write8(&MasterId::Cpu0, addr, 1),
                        2 => sys.bus.write16(&MasterId::Cpu0, addr, 1),
                        _ => sys.bus.write32(&MasterId::Cpu0, addr, 1),
                    }.unwrap();
                    sys.flush_dirty();
                    addr..addr + width
                };
                for core in [&mut sys.core0, &mut sys.core1] {
                    let cache = core.as_parts_mut().2;
                    for pc in (SRAM..SRAM + 128).step_by(2) {
                        if let Some((_, width)) = cache.lookup(pc) {
                            for byte in pc..pc + width {
                                proptest::prop_assert!(sys.bus.dma_write_hits_code(byte, 1));
                                proptest::prop_assert!(!written.contains(&byte));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn dma_bus_fault_visible_through_mmio_and_saved_state() {
        use mimop::fault::DmaBusErrorKind;
        use mimop::state::SaveState;
        let mut sys = super::Rp2040System::new();
        sys.dma
            .write_reg(0x10, 1 | (63 << 15) | (1 << 21), super::WriteKind::Normal);
        sys.dma.write_reg(8, 5, super::WriteKind::Normal);
        sys.dma
            .write_reg(0x3c, 0x2000_0100, super::WriteKind::Normal);
        assert_ne!(
            sys.debug_read_peripheral(0x5000_000c).unwrap() & (1 << 24),
            0
        );
        sys.dma.inject_bus_error(0, DmaBusErrorKind::Read).unwrap();
        assert_eq!(
            sys.debug_read_peripheral(0x5000_000c).unwrap() & ((1 << 31) | (1 << 30) | (1 << 24)),
            (1 << 31) | (1 << 30)
        );
        assert_eq!(sys.debug_read_peripheral(0x5000_0400), Some(1));
        assert_eq!(sys.debug_read_peripheral(0x5000_0008), Some(5));
        let saved = sys.save_state().unwrap();
        let mut restored = super::Rp2040System::new();
        restored.restore_state(&saved).unwrap();
        assert_eq!(
            restored.debug_read_peripheral(0x5000_000c),
            sys.debug_read_peripheral(0x5000_000c)
        );
    }

    #[test]
    fn dma_error_saved_state_at_each_busy_point() {
        use mimop::fault::DmaBusErrorKind;
        use mimop::state::SaveState;
        for committed in 0..7 {
            let mut sys = super::Rp2040System::new();
            sys.dma
                .write_reg(0x10, 1 | (63 << 15), super::WriteKind::Normal);
            sys.dma.write_reg(8, 8, super::WriteKind::Normal);
            sys.dma
                .write_reg(0x3c, 0x2000_0100, super::WriteKind::Normal);
            for _ in 0..committed {
                sys.dma.commit_transfer(0);
            }
            if committed % 2 == 1 {
                sys.dma.write_reg(0x444, 1, super::WriteKind::Normal);
            }
            sys.dma.inject_bus_error(0, DmaBusErrorKind::Read).unwrap();
            assert!(sys.dma.valid_saved_state());
            let saved = sys.save_state().unwrap();
            let mut restored = super::Rp2040System::new();
            restored.restore_state(&saved).unwrap();
            assert!(restored.dma.valid_saved_state());
            assert_eq!(saved, restored.save_state().unwrap());
        }
    }
    #[test]
    fn fork_retains_software_breakpoint_session() {
        let mut source = super::Rp2040System::new();
        source
            .breakpoints
            .insert(0x2000_0100, super::BreakpointId(7));
        source.next_bp_id = 8;
        source.skip_bp_once = [true, false];
        let fork = source.fork().unwrap();
        assert_eq!(fork.breakpoints, source.breakpoints);
        assert_eq!(fork.next_bp_id, source.next_bp_id);
        assert_eq!(fork.skip_bp_once, source.skip_bp_once);
    }

    #[test]
    fn systick_deadline_and_wfi_sleep() {
        let mut sys = Rp2040System::new();
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xE7FEu16.to_le_bytes());
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys.core0.cpu.primask = true;
        sys.core0.scs.write(0xE000_E014, 2, 0);
        sys.core0.scs.write(0xE000_E010, 7, 0);
        sys.refresh_system_deadline();
        assert_eq!(sys.next_system_deadline, 3);
        for _ in 0..3 {
            sys.step_one();
        }
        assert!(
            !sys.core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
        sys.step_one();
        assert!(
            sys.core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
                || sys.core0.cpu.ipsr == 15
        );
    }

    fn systick_sleep_system(primask: bool) -> Rp2040System {
        let mut sys = Rp2040System::new();
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0xBF30u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0102, &0x2042u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0200, &0x4770u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_003c, &0x2000_0201u32.to_le_bytes());
        sys.core0.cpu.pc = 0x2000_0100;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys.core0.cpu.primask = primask;
        sys.core0.scs.write(0xE000_ED08, 0x2000_0000, 0);
        sys.core0.scs.write(0xE000_E014, 2, 0);
        sys.core0.scs.write(0xE000_E010, 7, 0);
        sys.refresh_system_deadline();
        sys
    }

    #[test]
    fn wfi_wakes_on_exact_systick_tick() {
        let mut sys = systick_sleep_system(false);
        sys.step_one();
        assert!(sys.core0.is_sleeping());
        for _ in 1..3 {
            sys.step_one();
            assert!(sys.core0.is_sleeping());
        }
        sys.step_one();
        assert_eq!(sys.current_tick.0, 4);
        assert!(!sys.core0.is_sleeping());
        assert_eq!(sys.core0.cpu.ipsr, 15);
        assert_eq!(
            sys.bus.sram().read32(sys.core0.cpu.sp_main + 24),
            Some(0x2000_0102)
        );
    }

    #[test]
    fn wfi_primask_wakes_without_entering_handler() {
        let mut sys = systick_sleep_system(true);
        for _ in 0..4 {
            sys.step_one();
        }
        assert!(!sys.core0.is_sleeping());
        assert_eq!(sys.core0.cpu.pc, 0x2000_0102);
        assert_eq!(sys.core0.cpu.ipsr, 0);
        sys.step_one();
        assert_eq!(sys.core0.cpu.r[0], 0x42);
    }

    #[test]
    fn cvr_write_on_due_tick_cancels_firing() {
        let mut sys = systick_sleep_system(true);
        for _ in 0..3 {
            sys.step_one();
        }
        assert_eq!(sys.current_tick.0, 3);
        sys.core0.scs.write(0xE000_E018, 0, 3);
        sys.refresh_system_deadline();
        assert_eq!(sys.next_system_deadline, 6);
        sys.step_one();
        assert!(
            !sys.core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
    }

    #[test]
    fn due_tick_csr_and_rvr_writes_use_new_configuration() {
        let mut disabled = systick_sleep_system(true);
        for _ in 0..3 {
            disabled.step_one();
        }
        disabled.write_ppb(0, 0xE000_E010, 5);
        disabled.step_one();
        assert!(
            !disabled
                .core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );

        let mut reloaded = systick_sleep_system(true);
        for _ in 0..3 {
            reloaded.step_one();
        }
        reloaded.write_ppb(0, 0xE000_E014, 7);
        assert_eq!(reloaded.next_system_deadline, 3);
        reloaded.step_one();
        assert!(
            reloaded
                .core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
    }

    #[test]
    fn cpu_cvr_write_on_due_tick_cancels_firing() {
        let mut sys = hardfault_system(&[0xBF00, 0xBF00, 0xBF00, 0x6008, 0xE7FE], &[0xE7FE]);
        sys.core0.cpu.primask = true;
        sys.core0.cpu.r[0] = 0;
        sys.core0.cpu.r[1] = 0xE000_E018;
        sys.write_ppb(0, 0xE000_E014, 2);
        sys.write_ppb(0, 0xE000_E010, 7);
        for _ in 0..4 {
            sys.step_one();
        }
        assert!(
            !sys.core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
        assert_eq!(sys.next_system_deadline, 6);
    }

    #[test]
    fn external_systick_uses_microsecond_grid() {
        let mut sys = systick_sleep_system(true);
        sys.core0.scs.write(0xE000_E010, 3, 0);
        sys.refresh_system_deadline();
        assert_eq!(sys.next_system_deadline, 375);
        for _ in 0..375 {
            sys.step_one();
            assert!(
                !sys.core0
                    .scs
                    .scb
                    .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
            );
        }
        sys.step_one();
        assert!(
            sys.core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
    }

    fn hardfault_system(code: &[u16], handler: &[u16]) -> Rp2040System {
        let mut sys = Rp2040System::new();
        let code_bytes: Vec<u8> = code.iter().flat_map(|v| v.to_le_bytes()).collect();
        let handler_bytes: Vec<u8> = handler.iter().flat_map(|v| v.to_le_bytes()).collect();
        sys.bus.sram_mut().load(0x2000_0100, &code_bytes);
        sys.bus.sram_mut().load(0x2000_0200, &handler_bytes);
        sys.bus
            .sram_mut()
            .load(0x2000_000c, &0x2000_0201u32.to_le_bytes());
        sys.core0.cpu.pc = 0x2000_0100;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys.write_ppb(0, 0xE000_ED08, 0x2000_0000);
        sys
    }

    #[test]
    fn exception_precheck_uses_aligned_frame_start() {
        let mut sys = hardfault_system(&[0xDF00], &[0xE7FE]);
        sys.bus
            .sram_mut()
            .load(0x2000_002c, &0x2000_0201u32.to_le_bytes());
        sys.core0.cpu.sp_main = 0x2004_0004;
        let expected = crate::cpu::exception::exception_frame_sp(sys.core0.cpu.sp());
        assert_eq!(expected, 0x2003_ffe0);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 11);
        assert_eq!(sys.core0.cpu.sp_main, expected);
        assert_eq!(sys.bus.sram().read32(expected + 24), Some(0x2000_0102));
        assert_ne!(sys.bus.sram().read32(expected + 28).unwrap() & (1 << 9), 0);
    }

    #[test]
    fn exception_precheck_does_not_probe_bank_after_aligned_frame() {
        let mut sys = hardfault_system(&[0xBF00], &[0xE7FE]);
        sys.bus
            .sram_mut()
            .load(0x2000_002c, &0x2000_0201u32.to_le_bytes());
        sys.core0.cpu.sp_main = 0x2004_0004;
        sys.core0
            .scs
            .scb
            .set_pending(mimop_cortex_m::v6m::scs::Exception::SvCall);
        sys.bus
            .restore_bank_state([None, None, None, None, Some(MasterId::Cpu1), None]);
        sys.enter_pending_exception(0);
        assert_eq!(sys.core0.cpu.ipsr, 11);
        assert_eq!(sys.core0.cpu.sp_main, 0x2003_ffe0);
        assert!(!sys.is_exception_entry_pending(0));
    }

    #[test]
    fn svc_stacks_next_pc_and_returns_to_thread() {
        let mut sys = hardfault_system(&[0xDF64, 0x202A, 0xE7FE], &[0xE7FE]);
        sys.bus
            .sram_mut()
            .load(0x2000_002c, &0x2000_0301u32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0300, &0x4770u16.to_le_bytes());
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 11);
        assert_eq!(
            sys.bus.sram().read32(sys.core0.cpu.sp_main + 24),
            Some(0x2000_0102)
        );
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 0);
        assert_eq!(sys.core0.cpu.pc, 0x2000_0102);
        sys.step_one();
        assert_eq!(sys.core0.cpu.r[0], 42);
    }

    #[test]
    fn bx_even_enters_hardfault_with_invalid_stacked_t() {
        let mut sys = hardfault_system(&[0x4700], &[0xE7FE]);
        sys.core0.cpu.r[0] = 0x2000_0300;
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 3);
        assert_eq!(
            sys.bus.sram().read32(sys.core0.cpu.sp_main + 24),
            Some(0x2000_0300)
        );
        assert_eq!(
            sys.bus.sram().read32(sys.core0.cpu.sp_main + 28).unwrap() & (1 << 24),
            0
        );
    }

    #[test]
    fn udf_delivers_or_halts_by_policy() {
        let mut deliver = hardfault_system(&[0xDE00], &[0xE7FE]);
        deliver.step_one();
        assert_eq!(deliver.core0.cpu.ipsr, 3);
        let mut halt = hardfault_system(&[0xDE00], &[0xE7FE]);
        halt.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        halt.step_one();
        assert!(halt.is_halted());
        assert!(halt.halt_reason().unwrap().contains("UndefinedInstruction"));
        assert!(halt.lockup_report().is_none());
    }

    #[test]
    fn invalid_nmi_vector_locks_up() {
        let mut sys = hardfault_system(&[0xE7FE], &[0xE7FE]);
        sys.core0
            .scs
            .scb
            .set_pending(mimop_cortex_m::v6m::scs::Exception::Nmi);
        sys.step_one();
        assert!(sys.is_halted());
        assert_eq!(sys.lockup_report().unwrap().active_exception, 2);
    }

    #[test]
    fn bkpt_escalates_then_locks_up() {
        let mut sys = hardfault_system(&[0xbeab], &[0xbe00]);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 3);
        assert_eq!(
            sys.bus.sram().read32(sys.core0.cpu.sp() + 24),
            Some(0x20000100)
        );
        sys.step_one();
        assert_eq!(sys.lockup_report().unwrap().active_exception, 3);
    }

    #[test]
    fn bkpt_debug_enable_is_per_core() {
        for core in 0..2 {
            let mut sys = hardfault_system(&[0xbe42], &[0xe7fe]);
            sys.launch_core1(0x20000101, 0x20030000, 0x20000000);
            sys.core_debug[core].write_dhcsr(0xa05f0001);
            sys.step_one();
            assert!(sys.debug_halted[core]);
            assert_eq!(sys.read_register(core as u8, 15), Some(0x20000100));
            assert_eq!(sys.read_register(1 - core as u8, 15), Some(0x20000200));
        }
    }

    #[test]
    fn gdb_bkpt_preserves_pending_exception() {
        for step in [true, false] {
            let mut sys = hardfault_system(&[0xbe42], &[0xe7fe]);
            assert!(sys.write_ppb(0, 0xe000_ed04, 1 << 28));
            let stop = if step {
                sys.halt(0);
                sys.single_step(0)
            } else {
                sys.run_until_stop(Tick(5))
            };
            assert_eq!(stop, StopReason::Breakpoint(0x2000_0100));
            assert_eq!((sys.core0.cpu.pc, sys.core0.cpu.ipsr), (0x2000_0100, 0));
            assert!(
                sys.core0
                    .scs
                    .scb
                    .is_pending(mimop_cortex_m::v6m::scs::Exception::PendSv)
            );
        }
    }

    #[test]
    fn gdb_bkpt_in_firmware() {
        let mut sys = hardfault_system(&[0xbeab, 0x202a, 0xbe00], &[0xe7fe]);
        assert_eq!(
            sys.run_until_stop(Tick(5)),
            StopReason::Breakpoint(0x20000100)
        );
        assert_eq!(sys.single_step(0), StopReason::Breakpoint(0x20000100));
        assert!(sys.write_register(0, 15, 0x20000102));
        sys.resume(0);
        assert_eq!(
            sys.run_until_stop(Tick(10)),
            StopReason::Breakpoint(0x20000104)
        );
        assert_eq!(sys.core0.cpu.r[0], 42);
    }

    #[test]
    fn fault_in_hardfault_reports_lockup() {
        let mut sys = hardfault_system(&[0xDE00], &[0xDE00]);
        sys.step_one();
        sys.step_one();
        assert!(sys.is_halted());
        let report = sys.lockup_report().unwrap();
        assert_eq!(report.active_exception, 3);
        assert_eq!((report.cfsr, report.hfsr), (0, 0));
    }

    #[test]
    fn svc_under_primask_escalates_to_hardfault() {
        let mut sys = hardfault_system(&[0xDF00], &[0xE7FE]);
        sys.core0.cpu.primask = true;
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 3);
    }

    #[test]
    fn svc_beats_equal_priority_pendsv_on_entry() {
        let mut sys = hardfault_system(&[0xDF00], &[0xE7FE]);
        sys.bus
            .sram_mut()
            .load(0x2000_002c, &0x2000_0301u32.to_le_bytes());
        sys.core0
            .scs
            .scb
            .set_pending(mimop_cortex_m::v6m::scs::Exception::PendSv);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 11);
    }

    #[test]
    fn svc_in_handler_requires_strictly_higher_priority() {
        for (svc_priority, expected) in [(0xC0, 3), (0x00, 11)] {
            let mut sys = hardfault_system(&[0xE7FE], &[0xDF00]);
            sys.bus
                .sram_mut()
                .load(0x2000_003c, &0x2000_0201u32.to_le_bytes());
            sys.bus
                .sram_mut()
                .load(0x2000_002c, &0x2000_0301u32.to_le_bytes());
            sys.bus
                .sram_mut()
                .load(0x2000_0300, &0xE7FEu16.to_le_bytes());
            sys.write_ppb(0, 0xE000_ED1C, svc_priority << 24);
            sys.write_ppb(0, 0xE000_ED20, 0xC000_0000);
            sys.core0
                .scs
                .scb
                .set_pending(mimop_cortex_m::v6m::scs::Exception::SysTick);
            sys.step_one();
            assert_eq!(sys.core0.cpu.ipsr, 15);
            sys.step_one();
            assert_eq!(sys.core0.cpu.ipsr, expected);
        }
    }

    #[test]
    fn software_irq_26_and_31_reach_vectors_and_have_writable_priorities() {
        for irq in [26u8, 31] {
            let mut sys = hardfault_system(&[0xE7FE], &[0xE7FE]);
            sys.bus
                .sram_mut()
                .load(0x2000_0300, &0xE7FEu16.to_le_bytes());
            sys.bus.sram_mut().load(
                0x2000_0000 + 4 * (16 + irq as u32),
                &0x2000_0301u32.to_le_bytes(),
            );
            let ipr = 0xE000_E400 + (irq as u32 / 4) * 4;
            let shift = (irq as u32 % 4) * 8;
            sys.write_ppb(0, ipr, 0xC0 << shift);
            assert_eq!((sys.core0.scs.read(ipr, 0).unwrap() >> shift) & 0xff, 0xC0);
            sys.write_ppb(0, 0xE000_E100, 1 << irq);
            sys.write_ppb(0, 0xE000_E200, 1 << irq);
            sys.step_one();
            assert_eq!(sys.core0.cpu.ipsr, 16 + irq);
            assert_eq!(sys.core0.cpu.pc, 0x2000_0300);
        }
    }

    #[test]
    fn systick_countflag_clears_on_first_bus_read() {
        let mut sys = hardfault_system(&[0x6808, 0x680a, 0xe7fe], &[0xe7fe]);
        sys.core0.cpu.r[1] = 0xE000_E010;
        sys.write_ppb(0, 0xE000_E014, 1);
        sys.write_ppb(0, 0xE000_E010, 5);
        sys.core0.cpu.primask = true;
        sys.core0.cpu.pc = 0x2000_0200;
        for _ in 0..3 {
            sys.step_one();
        }
        assert_ne!(sys.core0.scs.systick.peek(0x10) & (1 << 16), 0);
        sys.core0.cpu.pc = 0x2000_0100;
        sys.step_one();
        sys.step_one();
        assert_ne!(sys.core0.cpu.r[0] & (1 << 16), 0);
        assert_eq!(sys.core0.cpu.r[2] & (1 << 16), 0);
    }

    #[test]
    fn non_return_branches_into_system_region_fault_on_fetch() {
        for (opcode, handler) in [(0x4780, true), (0x4687, true), (0x4700, false)] {
            let mut sys = hardfault_system(&[opcode], &[opcode]);
            if handler {
                sys.core0.cpu.pc = 0x2000_0200;
                sys.core0.cpu.mode = crate::cpu::state::ExecMode::Handler;
                sys.core0.cpu.ipsr = 15;
                sys.core0
                    .scs
                    .scb
                    .set_active(mimop_cortex_m::v6m::scs::Exception::SysTick);
            }
            sys.core0.cpu.r[0] = 0xffff_fff9;
            sys.step_one();
            assert_eq!(sys.core0.cpu.pc, 0xffff_fff8);
            if opcode == 0x4780 {
                assert_eq!(sys.core0.cpu.lr, 0x2000_0203);
            }
            sys.step_one();
            assert_eq!(sys.core0.cpu.ipsr, 3);
            assert_eq!(
                sys.bus.sram().read32(sys.core0.cpu.sp_main + 24),
                Some(0xffff_fff8)
            );
        }
    }

    #[test]
    fn core1_systick_uses_its_own_deadline() {
        let mut sys = hardfault_system(&[0xE7FE], &[0xE7FE]);
        sys.core1.set_running(true);
        sys.core1.cpu.pc = 0x2000_0100;
        sys.core1.cpu.sp_main = 0x2003_0000;
        sys.core1.cpu.primask = true;
        sys.write_ppb(1, 0xE000_E014, 2);
        sys.write_ppb(1, 0xE000_E010, 7);
        assert_eq!(sys.next_system_deadline, 3);
        for _ in 0..4 {
            sys.step_one();
        }
        assert!(
            sys.core1
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
    }

    #[test]
    fn debug_halt_pauses_systick() {
        let mut sys = systick_sleep_system(true);
        mimop::debug::DebugTarget::halt(&mut sys, 0);
        assert_eq!(sys.next_system_deadline, u64::MAX);
        for _ in 0..10 {
            sys.step_one();
        }
        assert!(
            !sys.core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
        mimop::debug::DebugTarget::resume(&mut sys, 0);
        assert_eq!(sys.next_system_deadline, 13);
    }

    #[test]
    fn debug_halt_on_due_tick_cancels_systick_edge() {
        let mut sys = systick_sleep_system(true);
        for _ in 0..3 {
            sys.step_one();
        }
        assert_eq!(sys.current_tick.0, 3);
        mimop::debug::DebugTarget::halt(&mut sys, 0);
        sys.step_one();
        assert!(
            !sys.core0
                .scs
                .scb
                .is_pending(mimop_cortex_m::v6m::scs::Exception::SysTick)
        );
        mimop::debug::DebugTarget::resume(&mut sys, 0);
        assert_eq!(sys.next_system_deadline, 5);
    }

    #[test]
    fn watchdog_and_systick_share_deadline() {
        let mut sys = hardfault_system(&[0xE7FE], &[0xE7FE]);
        sys.core0.cpu.primask = true;
        sys.write_ppb(0, 0xE000_E014, 124);
        sys.write_ppb(0, 0xE000_E010, 7);
        sys.periph.watchdog.write(4, 1, WriteKind::Normal, 0);
        sys.periph.watchdog.write(0, 1 << 30, WriteKind::Normal, 0);
        sys.refresh_system_deadline();
        assert_eq!(sys.next_system_deadline, 125);
        for _ in 0..125 {
            sys.step_one();
        }
        assert_eq!(sys.periph.watchdog.read(8, 125), 0);
        sys.step_one();
        assert_eq!(sys.periph.watchdog.read(8, 125), 1);
    }

    // RP2040 §2.1.1, SRAM arbitration.
    #[test]
    fn sram_windows_across_sleep_and_restore() {
        let make = || {
            // Store and reload between wakeups. Keep each stretch long enough for a block.
            let mut code = [0x3001, 0x6008, 0x680a].repeat(32);
            code.extend([0xbf20, 0xe79d]);
            let mut sys = hardfault_system(&code, &[0xe7fe]);
            sys.core0.cpu.r[1] = 0x2000_0400;
            sys
        };
        let mut a = make();
        let mut b = make();
        let mut seed = 37u32;
        let mut wakes = 0;
        for _ in 0..64 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end = Tick(a.current_tick.0 + 1 + u64::from(seed % 93));
            while a.current_tick < end {
                assert!(a.step_one().is_some());
            }
            b.run_until(end);
            assert_eq!(b.current_tick, end);
            assert_eq!(a.bus.sram().as_slice(), b.bus.sram().as_slice());
            assert_eq!(a.core0.cpu.r, b.core0.cpu.r);
            assert_eq!(a.core0.cpu.pc, b.core0.cpu.pc);
            if a.core0.is_wfe_sleeping() {
                wakes += 1;
                for sys in [&mut a, &mut b] {
                    sys.handle_fifo_event(0);
                }
                if wakes == 1 {
                    b = b.fork().unwrap();
                }
            }
        }
        assert!(wakes > 4);
    }

    // RP2040 §2.1.1.2, PERFSEL0. Stores change counting for the following transfers.
    #[test]
    fn busctrl_switches_inside_windows_across_restore() {
        use mimop::state::SaveState;
        let make = || {
            // Enable, read SRAM, disable, read SRAM, repeat.
            let code = [0x3401, 0x6008, 0x681d, 0x3401, 0x600a, 0x681e, 0xe7f8];
            let mut sys = hardfault_system(&code, &[0xe7fe]);
            let r = &mut sys.core0.cpu.r;
            r[0] = 15;
            r[1] = 0x4003_000c;
            r[2] = 31;
            r[3] = 0x2000_0000;
            sys
        };
        let mut reference = make();
        let mut batch = make();
        let mut seed = 91u32;
        for i in 0..32 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end =
                Tick(reference.current_tick.0 + if i == 0 { 3 } else { 1 + u64::from(seed % 41) });
            while reference.current_tick < end {
                assert!(reference.step_one().is_some());
            }
            batch.run_until(end);
            assert_eq!(batch.current_tick, end);
            assert_eq!(batch.periph.busctrl, reference.periph.busctrl);
            assert_eq!(batch.periph.busctrl.active(), (2..5).contains(&(end.0 % 7)));
            assert_eq!(batch.core0.cpu.r, reference.core0.cpu.r);
            if i == 0 || i == 16 {
                let saved = batch.save_state().unwrap();
                batch = make();
                batch.restore_state(&saved).unwrap();
            }
        }
    }

    // RP2040 §2.1.1.2. A decoded loop still accesses its SRAM port.
    #[test]
    fn busctrl_counts_repeated_fetches_across_restore() {
        let mut sys = hardfault_system(&[0xe7fe], &[0xe7fe]);
        sys.step_one();
        sys.periph
            .busctrl
            .write(12, 15, crate::bus::WriteKind::Normal);
        sys.periph.refresh_bus();
        sys.step_one();
        let mut batch = sys.fork().unwrap();
        let mut seed = 42u32;
        for _ in 0..12 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..=seed % 17 {
                sys.step_one();
            }
            batch.run_until(sys.current_tick);
            assert_eq!(sys.periph.busctrl.read(8) as u64, sys.current_tick.0 - 1);
            assert_eq!(batch.periph.busctrl, sys.periph.busctrl);
        }
    }

    // RP2040 §2.3.2. The mask selects a live peripheral line independently of ISER.
    #[test]
    fn nmi_source_is_not_nvic_pending() {
        let mut sys = hardfault_system(&[0xe7fe], &[0xe7fe]);
        sys.bus
            .sram_mut()
            .load(0x20000008, &0x20000201u32.to_le_bytes());
        sys.core0.cpu.primask = true;
        sys.periph.syscfg.write(0, 1, crate::bus::WriteKind::Normal);
        sys.core0.scs.nvic.set_pending(0);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 0);
        sys.periph.timer.write(sys.current_tick, 0x38, 1);
        sys.periph.timer.write(sys.current_tick, 0x3c, 1);
        sys.run_until(Tick(5));
        assert_eq!(sys.core0.cpu.ipsr, 2);
    }

    // RP2040 §§2.4.2.8.2, 2.4.4 (SCR). Disabled IRQs send one event per transition.
    #[test]
    fn scr_contract_disabled_pending() {
        let mut sys = hardfault_system(&[0xbf20, 0x3401, 0xe7fc], &[0xe7fe]);
        sys.settle_sio_fifo_irqs();
        sys.write_ppb(0, 0xe000_ed10, 16);
        sys.core0.clear_event();
        sys.step_one();
        assert!(sys.core0.is_sleeping());
        let mut batch = sys.fork().unwrap();
        let mut seed = 73u32;
        for i in 1..40 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for m in [&mut sys, &mut batch] {
                m.write_ppb(0, 0xe000_e280, 1 << 30);
                m.write_ppb(0, 0xe000_e200, 1 << 30);
            }
            let end = Tick(sys.current_tick.0 + 7 + u64::from(seed % 31));
            while sys.current_tick < end && !sys.is_halted() {
                sys.step_one();
            }
            batch.run_until(end);
            assert_eq!(sys.core0.cpu.r[4], i);
            assert_eq!(batch.core0.cpu.r[4], i);
            assert!(batch.core0.is_sleeping() && sys.core0.is_sleeping());
            batch = batch.fork().unwrap();
        }
    }

    // RP2040 §§2.4.2.6, 2.4.4. Sleep on exception return preserves the stacked PC.
    #[test]
    fn scr_contract_bus_fault_return() {
        let mut sys = hardfault_system(&[0x6808, 0x3401, 0xe7fe], &[0x4770]);
        sys.core0.cpu.r[1] = 0x6000_0000;
        sys.write_ppb(0, 0xe000_ed10, 2);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 3);
        sys.bus
            .sram_mut()
            .load(sys.core0.cpu.sp_main + 24, &0x2000_0102u32.to_le_bytes());
        sys.step_one();
        assert!(sys.core0.is_sleeping());
        sys.core0.cpu.primask = true;
        sys.write_ppb(0, 0xe000_e100, 1 << 30);
        sys.write_ppb(0, 0xe000_e200, 1 << 30);
        sys.step_one();
        assert_eq!(sys.core0.cpu.pc, 0x2000_0102);
        sys.step_one();
        assert_eq!(sys.core0.cpu.r[4], 1);
    }

    // RP2040 §2.4.2.9
    #[test]
    fn sysresetreq_restarts_only_requesting_processor() {
        let mut sys = hardfault_system(&[0x6008], &[0xe7fe]);
        sys.set_boot_params(0x2000_0800, 0x2004_0000, 0x2000_0400);
        sys.core0.cpu.pc = 0x2000_0800;
        sys.bus
            .sram_mut()
            .load(0x2000_0800, &0x6008u16.to_le_bytes());
        sys.core0.cpu.r[0] = 0x05fa_0004;
        sys.core0.cpu.r[1] = 0xe000_ed0c;
        sys.core1.cpu.r[2] = 42;
        sys.periph.sio.gpio.set_out(9);
        sys.step_one();
        assert!(!sys.is_halted());
        assert_eq!(sys.core0.cpu.pc, 0x2000_0800);
        assert_eq!(sys.core0.cpu.r[1], 0);
        assert_eq!(sys.core1.cpu.r[2], 42);
        assert_eq!(sys.periph.sio.gpio.out(), 9);
    }
    #[test]
    fn stream_dma_resumes_across_tick_splits() {
        use mimop::state::SaveState;
        let mut sys = Rp2040System::new();
        sys.bus.sram_mut().load(0x2000_0000, &[0xfe, 0xe7]);
        sys.core0.cpu.pc = 0x2000_0000;
        let bytes: Vec<u8> = (0..64).collect();
        sys.bus.flash_mut().load(0x1000_0000, &bytes);
        let mut dma = sys.make_dma_bus();
        assert!(dma.write32(0x1400_0014, 0x1000_0000));
        assert!(dma.write32(0x1400_0018, 16));
        for (off, value) in [
            (0, 0x5040_0000),
            (4, 0x2000_0080),
            (8, 16),
            (12, 1 | 8 | 32 | (37 << 15)),
        ] {
            sys.dma.write_reg(off, value, crate::bus::WriteKind::Normal);
        }
        let mut batched = sys.fork().unwrap();
        for tick in [1, 5, 8, 20] {
            while sys.current_tick.0 < tick {
                sys.step_one();
            }
            batched.run_until(Tick(tick));
            assert_eq!(sys.save_state().unwrap(), batched.save_state().unwrap());
            batched = batched.fork().unwrap();
        }
        assert_eq!(&sys.bus.sram().as_slice()[128..192], bytes.as_slice());
    }
    #[test]
    fn stream_fifo_uses_both_ports_and_preserves_buffer_on_abort() {
        let mut sys = Rp2040System::new();
        sys.bus
            .flash_mut()
            .load(0x1000_0000, &[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
        let mut dma = sys.make_dma_bus();
        assert!(dma.write32(0x1400_0014, 0x1000_0003));
        assert!(dma.write32(0x1400_0018, 4));
        assert_eq!(dma.read32(0x1400_0008), Some(5));
        assert_eq!(dma.read32(0x1400_0018), Some(2));
        assert_eq!(dma.read32(0x5040_0000), Some(1));
        assert_eq!(dma.read32(0x1400_0014), Some(0x1000_000c));
        assert!(dma.write32(0x1400_0018, 0));
        assert!(super::dreq_asserted(&sys.periph, 37));
        let mut dma = sys.make_dma_bus();
        assert_eq!(dma.read32(0x1400_001c), Some(2));
        assert_eq!(dma.read32(0x5040_0000), Some(3));
        assert_eq!(dma.read32(0x1400_0008), Some(3));
        assert!(!super::dreq_asserted(&sys.periph, 37));
    }
    #[test]
    fn wfi_ignores_event_register_and_sev() {
        let mut sys = systick_sleep_system(true);
        sys.core0.set_event();
        sys.step_one();
        assert!(sys.core0.is_sleeping());
        assert!(sys.core0.event_register());
        sys.core0.signal_event();
        sys.step_one();
        assert!(sys.core0.is_sleeping());
        assert!(sys.core0.event_register());
    }

    #[test]
    fn pendsv_from_systick_runs_without_thread_instruction() {
        let mut sys = hardfault_system(&[0x3501, 0xE7FD], &[0x4802, 0x4903, 0x6001, 0x4770]);
        sys.bus
            .sram_mut()
            .load(0x2000_003c, &0x2000_0201u32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0038, &0x2000_0301u32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0300, &0x4770u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_020c, &0xE000_ED04u32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0210, &0x1000_0000u32.to_le_bytes());
        sys.write_ppb(0, 0xE000_ED20, 0x00C0_0000);
        sys.write_ppb(0, 0xE000_E014, 5);
        sys.write_ppb(0, 0xE000_E010, 7);
        for _ in 0..6 {
            sys.step_one();
        }
        assert_eq!(sys.core0.cpu.ipsr, 0);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 15);
        let thread_count = sys.core0.cpu.r[5];
        for _ in 0..4 {
            sys.step_one();
        }
        assert_eq!(sys.core0.cpu.ipsr, 14);
        assert_eq!(sys.core0.cpu.r[5], thread_count);
    }

    #[test]
    fn invalid_t_restored_to_thread_from_hardfault_pends_hardfault() {
        let mut sys = hardfault_system(&[0xE7FE], &[0x4770]);
        let sp = 0x2003_ffe0;
        sys.core0.cpu.pc = 0x2000_0200;
        sys.core0.cpu.sp_main = sp;
        sys.core0.cpu.lr = 0xffff_fff9;
        sys.core0.cpu.mode = crate::cpu::state::ExecMode::Handler;
        sys.core0.cpu.ipsr = 3;
        sys.core0
            .scs
            .scb
            .set_active(mimop_cortex_m::v6m::scs::Exception::HardFault);
        sys.bus
            .sram_mut()
            .load(sp + 24, &0x2000_0100u32.to_le_bytes());
        sys.step_one();
        assert!(!sys.is_halted());
        assert_eq!(sys.core0.cpu.ipsr, 3);
    }

    #[test]
    fn invalid_t_restored_to_nmi_from_hardfault_locks_up() {
        let mut sys = hardfault_system(&[0xE7FE], &[0x4770]);
        let sp = 0x2003_ffe0;
        sys.core0.cpu.pc = 0x2000_0200;
        sys.core0.cpu.sp_main = sp;
        sys.core0.cpu.lr = 0xffff_fff1;
        sys.core0.cpu.mode = crate::cpu::state::ExecMode::Handler;
        sys.core0.cpu.ipsr = 3;
        sys.core0
            .scs
            .scb
            .set_active(mimop_cortex_m::v6m::scs::Exception::Nmi);
        sys.core0
            .scs
            .scb
            .set_active(mimop_cortex_m::v6m::scs::Exception::HardFault);
        sys.bus
            .sram_mut()
            .load(sp + 24, &0x2000_0100u32.to_le_bytes());
        sys.bus.sram_mut().load(sp + 28, &2u32.to_le_bytes());
        sys.step_one();
        assert!(sys.is_halted());
        assert_eq!(sys.lockup_report().unwrap().active_exception, 2);
    }

    #[test]
    fn uart_irq_and_dreq_wiring() {
        let mut sys = Rp2040System::new();
        for (index, irq) in [(0, 20), (1, 21)] {
            let uart = if index == 0 {
                &mut sys.periph.uart0
            } else {
                &mut sys.periph.uart1
            };
            uart.write(0x038, 1 << 4);
            uart.inject_rx(0x55);
            assert!(!dreq_asserted(
                &sys.periph,
                if index == 0 { 21 } else { 23 }
            ));
            sys.step_one();
            assert_ne!(sys.core0.scs.nvic.pending() & (1 << irq), 0);
            let uart = if index == 0 {
                &mut sys.periph.uart0
            } else {
                &mut sys.periph.uart1
            };
            uart.write(0x048, 3);
            assert!(dreq_asserted(&sys.periph, if index == 0 { 21 } else { 23 }));
            assert!(dreq_asserted(&sys.periph, if index == 0 { 20 } else { 22 }));
        }
    }

    #[test]
    fn uart_tx_fifo_progresses_without_host_drain() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        let uart = &mut sys.periph.uart0;
        uart.write(0x024, 1);
        uart.write(0x02c, (3 << 5) | (1 << 4));
        uart.write(0x030, 0x101);
        let mut sent = 0u8;
        while sent < 40 {
            if sys.periph.uart0.read(0x018) & (1 << 5) == 0 {
                sys.periph.uart0.write(0, sent.into());
                sent += 1;
            }
            sys.step_one();
            assert!(sys.current_tick.0 < 100_000);
        }
        while sys.periph.uart0.read(0x018) & 8 != 0 {
            sys.step_one();
            assert!(sys.current_tick.0 < 100_000);
        }
        assert_eq!(sys.periph.uart0.drain_tx(), (0..40).collect::<Vec<_>>());
    }
    #[test]
    fn dma_classifier_matches_bus_escape() {
        for (read, write, size) in [
            (0x2001_0000, 0x2002_0000, 4),
            (0x5020_0020, 0x2002_0000, 1),
            (0x5020_0021, 0x2002_0000, 1),
            (0x2001_0000, 0x5020_0010, 1),
            (0x2001_0000, 0x5020_0011, 1),
            (0x2001_0000, 0x5020_0020, 4),
            (0x2001_0000, 0x5020_000c, 4),
            (0x2001_0000, 0x4003_4000, 1),
            (0x2001_0000, 0x4001_4004, 2),
        ] {
            let mut sys = Rp2040System::new();
            sys.dma.write_reg(0, read, WriteKind::Normal);
            sys.dma.write_reg(4, write, WriteKind::Normal);
            sys.dma.write_reg(8, 2, WriteKind::Normal);
            let size_bits = match size {
                1 => 0,
                2 => 1,
                _ => 2,
            };
            sys.dma
                .write_reg(12, 1 | (size_bits << 2) | (0x3f << 15), WriteKind::Normal);
            let (ch, transfer) = sys.dma.peek_transfer_with(|_| false).unwrap();
            let local = dma_transfer_stays_local(&sys.bus, &sys.periph, &sys.dma, ch, &transfer);
            let outcome = sys.step_dma();
            assert!(outcome.transferred, "{read:#x} -> {write:#x}");
            assert_eq!(
                local, !outcome.escape,
                "{read:#x} -> {write:#x}, size={size}"
            );
        }
    }

    #[test]
    fn selected_dreq_matches_reference_word() {
        let mut sys = Rp2040System::new();
        for variant in 0..8 {
            if variant & 1 != 0 {
                sys.periph.pio0.fifo[0].tx_push(variant);
            }
            if variant & 2 != 0 {
                sys.periph.pio1.fifo[1].rx_push(variant);
            }
            let word = assemble_dreq_from(&sys.periph);
            for treq in 0..64 {
                assert_eq!(
                    dreq_asserted(&sys.periph, treq),
                    word & (1u64 << treq) != 0,
                    "variant={variant}, treq={treq}"
                );
            }
        }
    }

    use super::*;

    #[test]
    fn direct_pio_writes_match_legacy_decode_for_every_alias_offset() {
        fn seeded() -> PioBlock {
            let mut pio = PioBlock::new();
            for (i, word) in pio.instr_mem.iter_mut().enumerate() {
                *word = (0xa55a_u16).rotate_left(i as u32);
            }
            pio.fdebug = 0x0102_0408;
            pio.irq_flags = 0x5a;
            pio.input_sync_bypass = 0x1357_9bdf;
            pio.irq_inte = [0x155, 0x2aa];
            pio.irq_intf = [0x366, 0x099];
            pio
        }
        fn state(pio: &PioBlock) -> String {
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {}",
                pio.instr_mem,
                pio.sm,
                pio.sm_config,
                pio.fifo,
                pio.clkdiv,
                pio.ctrl(),
                pio.fdebug,
                pio.irq_flags,
                pio.input_sync_bypass,
                pio.irq_inte,
                pio.irq_intf,
                pio.gpio_out(),
                pio.gpio_oe(),
                pio.last_gpio_in(),
                pio.sideset_count_hw,
                pio.side_en_hw,
                pio.next_due(),
                pio.has_irq_enabled()
            )
        }
        for (index, base) in [(0, 0x5020_0000u32), (1, 0x5030_0000)] {
            let mut sys = Rp2040System::new();
            *match index {
                0 => &mut sys.periph.pio0,
                1 => &mut sys.periph.pio1,
                _ => unreachable!(),
            } = seeded();
            let mut old = seeded();
            let (_cpu, nvic, _cache) = sys.core0.as_parts_mut();
            let mut bus = SystemBus {
                bus: &mut sys.bus,
                nvic,
                ipsr: [0; 2],
                core_id: 0,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                current_tick: sys.current_tick,
                profile: &mut sys.profile,
                effects: &mut sys.effects,
            };
            for alias in 0..4u32 {
                for offset in (0..0x1000u32).step_by(4) {
                    let address = base + alias * 0x1000 + offset;
                    let (offset, kind) = pio_decode_alias(address, base);
                    let value = 0x9248_3615u32.rotate_left((offset / 4) & 31);
                    assert!(bus.route_write32(address, value), "{address:#010x}");
                    old.write_reg(offset, value, kind, Tick(0));
                    let actual = if index == 0 {
                        &mut bus.periph.pio0
                    } else {
                        &mut bus.periph.pio1
                    };
                    assert_eq!(state(actual), state(&old), "{address:#010x}");
                }
            }
            // RP2040 §2.1.4. Replicate before applying the PIO alias.
            for alias in 0..4u32 {
                let address = base + alias * 0x1000 + 0x038;
                let (offset, kind) = pio_decode_alias(address, base);
                for lane in 0..4u32 {
                    let value = 0x5au8;
                    let next = 0x5a5a_5a5a;
                    bus.write8(&MasterId::Cpu0, address + lane, value).unwrap();
                    old.write_reg(offset, next, kind, Tick(0));
                    let actual = if index == 0 {
                        &mut bus.periph.pio0
                    } else {
                        &mut bus.periph.pio1
                    };
                    assert_eq!(state(actual), state(&old), "byte {:#010x}", address + lane);
                }
                for lane in [0u32, 2] {
                    let value = 0xa53cu16;
                    let next = 0xa53c_a53c;
                    bus.write16(&MasterId::Cpu0, address + lane, value).unwrap();
                    old.write_reg(offset, next, kind, Tick(0));
                    let actual = if index == 0 {
                        &mut bus.periph.pio0
                    } else {
                        &mut bus.periph.pio1
                    };
                    assert_eq!(
                        state(actual),
                        state(&old),
                        "halfword {:#010x}",
                        address + lane
                    );
                }
            }
        }
    }

    #[test]
    fn direct_pio_reads_match_legacy_decode_for_every_alias_offset() {
        let mut sys = Rp2040System::new();
        for pio in [&mut sys.periph.pio0, &mut sys.periph.pio1] {
            pio.fifo[0].tx_push(0x1234_5678);
            pio.fifo[1].rx_push(0x8765_4321);
            pio.fdebug = 0x0102_0408;
            pio.sm[0].delay_remaining = 3;
            pio.sm[0].stall = Some(mimop_rp_common::pio::execute::StallReason::PullEmpty);
        }
        let (_cpu, nvic, _cache) = sys.core0.as_parts_mut();
        let mut bus = SystemBus {
            bus: &mut sys.bus,
            nvic,
            ipsr: [0; 2],
            core_id: 0,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            current_tick: sys.current_tick,
            profile: &mut sys.profile,
            effects: &mut sys.effects,
        };
        for (index, base) in [(0, 0x5020_0000u32), (1, 0x5030_0000)] {
            let mut old = PioBlock::new();
            old.fifo[0].tx_push(0x1234_5678);
            old.fifo[1].rx_push(0x8765_4321);
            old.fdebug = 0x0102_0408;
            old.sm[0].delay_remaining = 3;
            old.sm[0].stall = Some(mimop_rp_common::pio::execute::StallReason::PullEmpty);
            for raw in (0..0x4000u32).step_by(4) {
                let address = base + raw;
                let MmioRegion::Pio {
                    index: decoded,
                    offset,
                    ..
                } = decode_mmio(address)
                else {
                    panic!("PIO decode");
                };
                assert_eq!(decoded, index);
                let expected = old.read_reg_mut(offset);
                assert_eq!(bus.route_read32(address), Some(expected), "{address:#010x}");
                for lane in 0..4u32 {
                    let address = address + lane;
                    let expected = (old.read_reg_mut(offset) >> (lane * 8)) as u8;
                    assert_eq!(
                        bus.read8(&MasterId::Cpu0, address),
                        Ok(expected),
                        "{address:#010x}"
                    );
                }
                for lane in [0, 2] {
                    let address = address + lane;
                    let expected = (old.read_reg_mut(offset) >> (lane * 8)) as u16;
                    assert_eq!(bus.read16(&MasterId::Cpu0, address), Ok(expected));
                }
            }
        }
    }

    #[test]
    fn poll_value_matches_cpu_reads_for_every_alias_offset() {
        let mut sys = Rp2040System::new();
        for pio in [&mut sys.periph.pio0, &mut sys.periph.pio1] {
            pio.fifo[0].tx_push(0x1234_5678);
            pio.fifo[1].rx_push(0x8765_4321);
            pio.fdebug = 0x0102_0408;
        }
        let (_cpu, nvic, _cache) = sys.core0.as_parts_mut();
        let mut bus = SystemBus {
            bus: &mut sys.bus,
            nvic,
            ipsr: [0; 2],
            core_id: 0,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            current_tick: sys.current_tick,
            profile: &mut sys.profile,
            effects: &mut sys.effects,
        };
        for base in [0x5020_0000u32, 0x5030_0000] {
            for raw in (0..0x4000u32).step_by(4) {
                for width in [1u32, 2, 4] {
                    let lanes: &[u32] = match width {
                        1 => &[0, 1, 2, 3],
                        2 => &[0, 2],
                        _ => &[0],
                    };
                    for &lane in lanes {
                        let address = base + raw + lane;
                        let offset = (address & !3) & 0xFFF;
                        let pollable = matches!(offset, 0x004 | 0x008 | 0x00C);
                        assert_eq!(
                            PioBlock::is_poll_register(offset),
                            pollable,
                            "{address:#010x}"
                        );
                        match poll_value(&*bus.periph, address, width) {
                            Some(value) => {
                                assert!(pollable, "{address:#010x} width={width}");
                                let real = match width {
                                    1 => bus.read8(&MasterId::Cpu0, address).unwrap() as u32,
                                    2 => bus.read16(&MasterId::Cpu0, address).unwrap() as u32,
                                    _ => bus.read32(&MasterId::Cpu0, address).unwrap(),
                                };
                                assert_eq!(real, value, "{address:#010x} width={width}");
                            }
                            None => assert!(!pollable, "{address:#010x} width={width}"),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn poll_value_matches_core0_fifo_st_reads() {
        let mut sys = Rp2040System::new();
        for (name, expected) in [
            ("rx empty, tx ready", 2),
            ("rx non-empty", 3),
            ("tx full", 0),
            ("wof and roe", 0xC),
            ("all flags", 0xF),
        ] {
            let (vld, rdy, wof, roe) = (
                expected & 1 != 0,
                expected & 2 != 0,
                expected & 4 != 0,
                expected & 8 != 0,
            );
            sys.periph.sio.fifo.drain_rx(0);
            sys.periph.sio.fifo.drain_rx(1);
            sys.periph.sio.write(0, 0x050, 0xC);
            if roe {
                let _ = sys.periph.sio.read(0, 0x058);
            }
            if wof || !rdy {
                for _ in 0..if wof { 9 } else { 8 } {
                    sys.periph.sio.write(0, 0x054, 0);
                }
                if rdy {
                    sys.periph.sio.fifo.drain_rx(1);
                }
            }
            if vld {
                sys.periph.sio.fifo.push_rx(0, 0xDEAD_BEEF);
            }
            assert_eq!(sys.periph.sio.debug_read(0, 0x050), expected, "{name}");

            let (_cpu, nvic, _cache) = sys.core0.as_parts_mut();
            let mut bus = SystemBus {
                bus: &mut sys.bus,
                nvic,
                ipsr: [0; 2],
                core_id: 0,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                current_tick: sys.current_tick,
                profile: &mut sys.profile,
                effects: &mut sys.effects,
            };
            for width in [1u32, 2, 4] {
                for lane in (0..4).step_by(width as usize) {
                    let address = 0xD000_0050 + lane;
                    let value = poll_value(&*bus.periph, address, width).unwrap();
                    let real = match width {
                        1 => bus.read8(&MasterId::Cpu0, address).unwrap() as u32,
                        2 => bus.read16(&MasterId::Cpu0, address).unwrap() as u32,
                        _ => bus.read32(&MasterId::Cpu0, address).unwrap(),
                    };
                    assert_eq!(value, real, "{name} {address:#010x} width={width}");
                }
            }
            for address in [0xD000_0000, 0xD000_0008, 0xD000_0054, 0xD000_0058] {
                assert_eq!(poll_value(&*bus.periph, address, 4), None, "{name}");
            }
            assert_eq!(poll_value(&*bus.periph, 0xD000_0051, 2), None, "{name}");
            assert_eq!(poll_value(&*bus.periph, 0xD000_0051, 4), None, "{name}");
        }
    }

    #[test]
    fn prove_poll_lap_accepts_fixed_point_and_rejects_counter() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0x680A, 0x4202, 0xD1FC]);
        sys.core0.cpu.r[0] = 1 << 16;
        sys.core0.cpu.r[1] = 0x5020_0004;
        for _ in 0..4 {
            sys.periph.pio0.fifo[0].tx_push(0xDEAD_BEEF);
        }
        for _ in 0..6 {
            sys.step_one();
        }
        let (cpu, _nvic, cache) = sys.core0.as_parts_mut();
        let lap = prove_poll_lap(cpu, cache, &sys.periph, &sys.bus).expect("fixed-point lap");
        assert_eq!(lap.period, 3);

        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0x680A, 0x3D01, 0x4202, 0xD1FB]);
        sys.core0.cpu.r[0] = 1 << 16;
        sys.core0.cpu.r[1] = 0x5020_0004;
        sys.core0.cpu.r[5] = 5;
        for _ in 0..4 {
            sys.periph.pio0.fifo[0].tx_push(0xDEAD_BEEF);
        }
        for _ in 0..8 {
            sys.step_one();
        }
        let (cpu, _nvic, cache) = sys.core0.as_parts_mut();
        assert!(prove_poll_lap(cpu, cache, &sys.periph, &sys.bus).is_none());
    }

    #[test]
    fn materialized_lap_state_matches_step_one() {
        let make = || {
            let mut sys = Rp2040System::new();
            load_instructions(&mut sys, 0x2000_0000, &[0x680A, 0x4202, 0xD1FC]);
            sys.core0.cpu.r[0] = 1 << 16;
            sys.core0.cpu.r[1] = 0x5020_0004;
            for _ in 0..4 {
                sys.periph.pio0.fifo[0].tx_push(0xDEAD_BEEF);
            }
            for _ in 0..6 {
                sys.step_one();
            }
            sys
        };
        let mut entry = make();
        let (cpu, _nvic, cache) = entry.core0.as_parts_mut();
        let lap = prove_poll_lap(cpu, cache, &entry.periph, &entry.bus).expect("fixed-point lap");
        assert_eq!(lap.period, 3);
        assert_eq!(lap.read_offset, 0);
        assert_eq!(lap.reads_per_lap(), 1);
        for k in 0..lap.period {
            let (cpu, _nvic, cache) = entry.core0.as_parts_mut();
            let state = materialize_lap_state(cpu, cache, &lap, k);
            let mut real = make();
            for _ in 0..k {
                real.step_one();
            }
            assert_eq!(state, real.core0.cpu, "k={k}");
            assert_eq!(lap.counted_reads(k), u64::from(k > 0), "k={k}");
        }
    }

    #[test]
    fn denied_mmio_fetch_ends_fused_batch() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0); // Consume the ROM's power-on ready zero.
        load_instructions(&mut sys, 0x2000_0000, &[0xE7FE]);
        sys.step_one(); // Settle the initial GPIO state before the batch.
        sys.periph.sio.write(1, 0x054, 0xBF00_BF00);
        sys.core0.cpu.pc = 0xD000_0058;

        let end = Tick(sys.current_tick.0 + 2);
        assert!(
            sys.run_single_quiet::<0, false, false, false, false>(end),
            "a denied fetch must take the full tick tail"
        );
        assert_eq!(sys.current_tick.0, end.0 - 1);
        assert_eq!(sys.core0.cpu.ipsr, 3);
        assert_eq!(sys.periph.sio.read(0, 0x050) & 1, 1); // The FIFO word is still there.
    }

    // RP2040 B.4.1. Only the B2 mask ROM clears IE before handoff.
    #[test]
    fn e6_adc_pad_handoff() {
        use crate::errata::{Override, REGISTRY};
        for (rev, action, enabled) in [
            ("B0", None, true),
            ("B1", Some(Override::ForceOff), false),
            ("B2", None, false),
            ("B2", Some(Override::ForceOn), true),
        ] {
            let mut c = ErrataConfig::new(REGISTRY.variant(rev, "QFN56").unwrap());
            if let Some(a) = action {
                c = c.with_override("RP2040-E6", a);
            }
            let mut sys = Rp2040System::with_errata(c).unwrap();
            sys.set_boot_params(0x20000000, 0x20004000, 0);
            for pin in 25..30 {
                assert_eq!(
                    sys.debug_read_peripheral(0x4001c004 + pin * 4).unwrap() & 64 != 0,
                    pin == 25 || enabled
                );
            }
        }
    }

    fn load_instructions(sys: &mut Rp2040System, pc: u32, instructions: &[u16]) {
        for (i, &hw) in instructions.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(pc + (i as u32) * 2, &hw.to_le_bytes());
        }
        sys.core0.cpu.pc = pc;
        sys.core0.cpu.sp_main = 0x20042000;
    }

    #[test]
    fn simple_program() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #42
        // infinite loop: B -2 (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0x202A, 0xE7FE]);

        // Step once
        sys.step_one();
        assert_eq!(sys.core0.cpu.r[0], 42);
        assert_eq!(sys.core0.cpu.pc, 0x20000002);
    }

    #[test]
    fn store_to_sram() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #42     (0x202A)
        // MOVS R1, #0      (0x2100) -- we'll pre-set R1
        // STR R0, [R1, #0] (0x6008)
        // B . (infinite loop) (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0x202A, 0x6008, 0xE7FE]);
        sys.core0.cpu.r[1] = 0x20000100;

        // Execute MOVS + STR
        sys.step_one();
        sys.step_one();

        // Verify SRAM
        assert_eq!(sys.bus.sram().read32(0x20000100), Some(42));
    }

    #[test]
    fn sio_cpuid_via_system() {
        let mut sys = Rp2040System::new();
        // We need instructions that read SIO CPUID and store the result
        // LDR R0, [R1, #0] (0x6808) -- R1 points to SIO CPUID
        // STR R0, [R2, #0] (0x6010) -- store to SRAM
        load_instructions(&mut sys, 0x20000000, &[0x6808, 0x6010, 0xE7FE]);
        sys.core0.cpu.r[1] = 0xD0000000; // SIO base (CPUID)
        sys.core0.cpu.r[2] = 0x20000100; // SRAM target

        // Execute LDR + STR
        sys.step_one();
        assert_eq!(sys.core0.cpu.r[0], 0); // CPUID for core 0
        sys.step_one();
        assert_eq!(sys.bus.sram().read32(0x20000100), Some(0));
    }

    #[test]
    fn run_until_limit() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #1   (0x2001)
        // ADDS R0, #1   (0x3001)
        // B -2          (0xE7FD) -- loop back to ADDS
        load_instructions(&mut sys, 0x20000000, &[0x2001, 0x3001, 0xE7FD]);

        // Run for 10 ticks (will execute several iterations)
        sys.run_until(Tick(10));
        assert!(sys.core0.cpu.r[0] > 1); // R0 incremented multiple times
    }

    #[test]
    fn halts_on_undefined() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0xDEAD]); // undefined instruction
        sys.step_one();
        assert!(sys.is_halted());
    }

    #[test]
    fn resets_register_accessible() {
        let mut sys = Rp2040System::new();
        // LDR R0, [R1, #0] -- read RESETS RESET_DONE
        load_instructions(&mut sys, 0x20000000, &[0x6808, 0xE7FE]);
        sys.core0.cpu.r[1] = 0x4000C008; // RESET_DONE register

        sys.step_one();
        assert_eq!(sys.core0.cpu.r[0], (1 << 6) | (1 << 9));
    }

    #[test]
    fn rom_wait_sends_zero_at_power_on() {
        let mut sys = Rp2040System::new();
        assert_eq!(sys.periph.sio.read(0, 0x050) & 1, 1);
        assert_eq!(sys.periph.sio.read(0, 0x058), 0);
        assert_eq!(sys.periph.sio.read(0, 0x050) & 1, 0);
    }

    #[test]
    fn rom_wait_sends_one_zero_on_proc1_release_and_wakes_core0() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0);
        sys.core0.set_wfe_sleeping(true);
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 16));
        sys.consume_step_effects();
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), None);
        assert!(sys.core0.is_wfe_sleeping());
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.consume_step_effects();
        assert_eq!(sys.periph.sio.read(0, 0x058), 0);
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), None);
        assert!(!sys.core0.is_sleeping());
    }

    #[test]
    fn rom_wait_retries_zero_when_core0_fifo_was_full() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0);
        for i in 0..8 {
            sys.periph.sio.fifo.push_rx(0, i);
        }
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 16));
        sys.consume_step_effects();
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.consume_step_effects();
        // Core 0 frees one slot; the blocked ROM write lands in that tick.
        assert_eq!(sys.periph.sio.read(0, 0x058), 0);
        sys.step_one();
        for i in 1..8 {
            assert_eq!(sys.periph.sio.read(0, 0x058), i);
        }
        assert_eq!(sys.periph.sio.read(0, 0x058), 0);
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), None);
    }

    #[test]
    fn words_queued_behind_blocked_rom_zero_run_in_order() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0);
        for i in 0..8 {
            sys.periph.sio.fifo.push_rx(0, i + 1);
        }
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 16));
        sys.consume_step_effects();
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.consume_step_effects();
        for word in [0, 0, 1] {
            sys.write_sio_core(0, 0x054, word);
        }
        for i in 0..4 {
            assert_eq!(sys.periph.sio.read(0, 0x058), i + 1);
        }
        sys.step_one();
        for i in 4..8 {
            assert_eq!(sys.periph.sio.read(0, 0x058), i + 1);
        }
        // Ready zero, then the replies to 0, 0, 1 in arrival order.
        for word in [0, 0, 0, 1] {
            assert_eq!(sys.periph.sio.read(0, 0x058), word);
        }
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), None);
        assert_eq!(sys.periph.sio.fifo.peek_rd(1), None);
    }

    #[test]
    fn rom_handshake_replies_wait_for_space_in_full_core0_fifo() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        sys.periph.sio.fifo.drain_rx(0);
        for i in 0..8 {
            sys.periph.sio.fifo.push_rx(0, i + 1);
        }
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 16));
        sys.consume_step_effects();
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.consume_step_effects();
        let handshake = [0, 0, 1, 0x2000_0000, 0x2004_0000, 0x2000_0101];
        for word in handshake {
            sys.write_sio_core(0, 0x054, word);
        }
        let mut received = Vec::new();
        while received.len() < 8 + 7 {
            if sys.periph.sio.fifo.peek_rd(0).is_some() {
                received.push(sys.periph.sio.read(0, 0x058));
            }
            sys.step_one();
        }
        assert_eq!(&received[..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        // The ready zero, then one echo per handshake word, none dropped.
        assert_eq!(
            &received[8..],
            &[0, 0, 0, 1, 0x2000_0000, 0x2004_0000, 0x2000_0101]
        );
        assert!(sys.core1.is_running());
        assert_eq!(sys.core1.cpu.pc & !1, 0x2000_0100);
    }

    #[test]
    fn sio_reset_unblocks_pending_rom_zero() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0);
        for i in 0..8 {
            sys.periph.sio.fifo.push_rx(0, i + 1);
        }
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 16));
        sys.consume_step_effects();
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.consume_step_effects();
        assert!(sys.rom_send.is_some());
        // FRCE_OFF.SIO empties both FIFOs, so the ROM's blocked write completes.
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 14));
        sys.consume_step_effects();
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.consume_step_effects();
        assert!(sys.rom_send.is_none());
        assert_eq!(sys.periph.sio.read(0, 0x058), 0);
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), None);
        sys.step_one();
    }

    #[test]
    fn sdk_reset_pop_zero_then_launch_raw_sequence() {
        let mut sys = Rp2040System::new();
        // SDK reset reads FRCE_OFF back, releases PROC1, then blocks for 0.
        assert!(sys.make_dma_bus().write32(0x4001_2004, 1 << 16));
        sys.consume_step_effects();
        assert_eq!(sys.periph.psm.read(4) & (1 << 16), 1 << 16);
        assert!(sys.make_dma_bus().write32(0x4001_3004, 1 << 16));
        sys.consume_step_effects();
        assert_eq!(sys.periph.sio.read(0, 0x058), 0);

        let words = [0, 0, 1, 0x2000_0000, 0x2004_0000, 0x2000_0101];
        for word in words {
            if word == 0 {
                sys.periph.sio.fifo.drain_rx(0);
            }
            sys.write_sio_core(0, 0x054, word);
            assert_eq!(sys.periph.sio.read(0, 0x058), word);
        }
        assert!(sys.core1.is_running());
        assert_eq!(sys.core1.cpu.pc, 0x2000_0100);
    }

    #[test]
    fn psm_force_off_resets_sio_and_returns_core1_to_rom_wait() {
        let mut sys = Rp2040System::new();
        assert_eq!(sys.periph.sio.read(0, 0x17c), 1 << 31);
        sys.periph.sio.fifo.push_rx(0, 0x1234);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        assert!(sys.core1.is_running());
        load_instructions(&mut sys, 0x2000_0000, &[0x6008]); // STR r0, [r1]
        sys.core0.cpu.r[0] = (1 << 14) | (1 << 16);
        sys.core0.cpu.r[1] = 0x4001_0004;
        sys.step_one();
        assert_eq!(sys.periph.sio.debug_read(0, 0x05c), 0);
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), None);
        assert!(!sys.core1.is_running());
        assert_eq!(sys.periph.psm.read(4), (1 << 14) | (1 << 16));
    }

    #[test]
    fn psm_sio_reset_clears_held_spinlock() {
        let mut sys = Rp2040System::new();
        assert_eq!(sys.periph.sio.read(0, 0x100 + 4 * 7), 1 << 7);
        assert_eq!(sys.periph.sio.read(0, 0x05c), 1 << 7);
        load_instructions(&mut sys, 0x2000_0000, &[0x6008, 0x6008]);
        sys.core0.cpu.r[1] = 0x4001_0004;
        sys.core0.cpu.r[0] = 1 << 14;
        sys.step_one();
        assert_eq!(sys.periph.psm.read(0x0c) & (1 << 14), 0);
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.step_one();
        assert_ne!(sys.periph.psm.read(0x0c) & (1 << 14), 0);
        // RP2040 SIO reset clears all hardware spinlocks.
        assert_eq!(sys.periph.sio.read(0, 0x05c), 0);
    }

    #[test]
    fn psm_proc1_reset_preserves_held_spinlock() {
        let mut sys = Rp2040System::new();
        assert_eq!(sys.periph.sio.read(1, 0x100 + 4 * 7), 1 << 7);
        load_instructions(&mut sys, 0x2000_0000, &[0x6008, 0x6008]);
        sys.core0.cpu.r[1] = 0x4001_0004;
        sys.core0.cpu.r[0] = 1 << 16;
        sys.step_one();
        assert_eq!(sys.periph.psm.read(0x0c) & (1 << 16), 0);
        sys.core0.cpu.r[0] = 0;
        sys.step_one();
        assert_ne!(sys.periph.psm.read(0x0c) & (1 << 16), 0);
        // RP2040 spinlocks belong to SIO, outside the PROC1 reset domain.
        assert_eq!(sys.periph.sio.read(0, 0x05c), 1 << 7);
    }

    #[test]
    fn sio_fifo_vld_latches_irq16_on_both_nvics() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0); // Consume the ROM's power-on ready zero.
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.write_sio_core(0, 0x054, 42);
        sys.step_one();
        for core in [&sys.core0, &sys.core1] {
            assert!(core.scs.nvic.pending() & (1 << 16) != 0);
            assert!(core.scs.nvic.pending() & (1 << 15) == 0);
        }
        sys.write_ppb(0, 0xe000_e280, 1 << 16);
        sys.write_ppb(1, 0xe000_e280, 1 << 16);
        sys.step_one();
        assert!(sys.core0.scs.nvic.pending() & (1 << 16) != 0);
        assert!(sys.core1.scs.nvic.pending() & (1 << 16) != 0);
        assert_eq!(sys.periph.sio.read(1, 0x058), 42);
        sys.step_one();
        for core in [&sys.core0, &sys.core1] {
            assert!(core.scs.nvic.pending() & (1 << 16) != 0);
        }
        sys.write_ppb(0, 0xe000_e280, 1 << 16);
        sys.write_ppb(1, 0xe000_e280, 1 << 16);
        sys.step_one();
        assert!(sys.core0.scs.nvic.pending() & (1 << 16) == 0);
        assert!(sys.core1.scs.nvic.pending() & (1 << 16) == 0);
    }

    #[test]
    fn sio_fifo_roe_and_wof_assert_own_irq_line() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0); // The first read below must underflow.
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.periph.sio.read(0, 0x058);
        sys.step_one();
        assert!(sys.core0.scs.nvic.pending() & (1 << 15) != 0);
        sys.write_ppb(0, 0xe000_e280, 1 << 15);
        sys.write_sio_core(0, 0x050, 0);
        sys.step_one();
        assert!(sys.core0.scs.nvic.pending() & (1 << 15) == 0);
        for value in 0..=8 {
            sys.write_sio_core(0, 0x054, value);
        }
        sys.step_one();
        assert!(sys.core0.scs.nvic.pending() & (1 << 15) != 0);
        assert_eq!(sys.periph.sio.fifo.irq_lines() & 1, 1);
        sys.write_sio_core(0, 0x050, 0);
        assert_eq!(sys.periph.sio.fifo.irq_lines() & 1, 0);
    }

    #[test]
    fn sio_fifo_irq16_wakes_core1_and_drained_handler_does_not_reenter() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xbf30, 0xe7fd]);
        load_instructions(&mut sys, 0x2000_0300, &[0x6808, 0x4770]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.bus
            .sram_mut()
            .load(0x2000_0080, &0x2000_0301u32.to_le_bytes());
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.core1.cpu.r[1] = 0xd000_0058;
        sys.write_ppb(1, 0xe000_e100, 1 << 16);
        sys.step_one();
        assert!(sys.core1.is_sleeping());
        sys.write_sio_core(0, 0x054, 0x55);
        sys.step_one();
        assert_eq!(sys.core1.cpu.ipsr, 32);
        assert!(!sys.core1.is_sleeping());
        sys.step_one();
        assert_eq!(sys.core1.cpu.r[0], 0x55);
        assert_eq!(sys.periph.sio.fifo.irq_lines() & 2, 0);
        sys.step_one();
        assert_eq!(sys.core1.cpu.ipsr, 0);
        assert_eq!(sys.core1.scs.nvic.pending() & (1 << 16), 0);
    }

    #[test]
    fn sio_fifo_pending_while_disabled_enters_after_enable() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0300, &[0x4770]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.bus
            .sram_mut()
            .load(0x2000_0080, &0x2000_0301u32.to_le_bytes());
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.write_sio_core(0, 0x054, 1);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 0);
        assert_eq!(sys.core1.cpu.ipsr, 0);
        assert!(sys.core0.scs.nvic.pending() & (1 << 16) != 0);
        sys.write_ppb(0, 0xe000_ed08, 0x2000_0000);
        sys.write_ppb(0, 0xe000_e100, 1 << 16);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 32);
        assert_eq!(sys.core0.cpu.pc, 0x2000_0300);
    }

    #[test]
    fn sio_fifo_irq15_uses_vector31() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0); // The read below must underflow.
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0300, &[0x4770]);
        sys.core0.cpu.pc = 0x2000_0100;
        sys.bus
            .sram_mut()
            .load(0x2000_007c, &0x2000_0301u32.to_le_bytes());
        sys.write_ppb(0, 0xe000_ed08, 0x2000_0000);
        sys.write_ppb(0, 0xe000_e100, 1 << 15);
        sys.periph.sio.read(0, 0x058);
        sys.step_one();
        assert_eq!(sys.core0.cpu.ipsr, 31);
        assert_eq!(sys.core0.cpu.pc, 0x2000_0300);
    }

    #[test]
    fn sio_fifo_irq16_reenters_when_handler_leaves_line_high() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0300, &[0x4770]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.bus
            .sram_mut()
            .load(0x2000_0080, &0x2000_0301u32.to_le_bytes());
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.write_ppb(1, 0xe000_e100, 1 << 16);
        sys.write_sio_core(0, 0x054, 0x55);
        sys.step_one();
        assert_eq!(sys.core1.cpu.ipsr, 32);
        assert!(sys.periph.sio.fifo.settle_needed());
        sys.step_one();
        assert_eq!(sys.core1.cpu.ipsr, 32);
        assert_eq!(sys.core1.cpu.pc, 0x2000_0300);
    }

    #[test]
    fn sio_fifo_pending_line_allows_batch_only_after_both_nvics_latch() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.write_sio_core(0, 0x054, 7);
        assert!(sys.sio_fifo_needs_settle());
        sys.step_one();
        assert!(!sys.sio_fifo_needs_settle());
        sys.write_ppb(1, 0xe000_e280, 1 << 16);
        assert!(sys.periph.sio.fifo.settle_needed());
        assert!(sys.sio_fifo_needs_settle());
        sys.step_one();
        assert!(!sys.sio_fifo_needs_settle());
    }

    fn settled_fifo_irq15() -> Rp2040System {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.periph.sio.fifo.push_rx(0, 7);
        sys.step_one();
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 15), 0);
        assert!(!sys.periph.sio.fifo.settle_needed());
        sys
    }

    #[test]
    fn direct_nvic_clear_pending_relatched_from_high_fifo_line() {
        let mut sys = settled_fifo_irq15();
        sys.core0.scs.nvic.clear_pending(15);
        sys.step_one();
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 15), 0);
    }

    #[test]
    fn direct_nvic_icpr_relatched_from_high_fifo_line() {
        let mut sys = settled_fifo_irq15();
        sys.core0.scs.nvic.write_reg(0xE000_E280, 1 << 15);
        sys.step_one();
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 15), 0);
    }

    #[test]
    fn direct_nvic_clear_pending_blocks_cpu_only_batch_until_relatched() {
        let mut sys = settled_fifo_irq15();
        sys.core0.scs.nvic.clear_pending(15);
        assert!(sys.any_irq_line_asserted());
        assert!(
            sys.window_with::<false>(Tick(sys.current_tick.0 + 8))
                .is_none()
        );
        sys.run_until(Tick(sys.current_tick.0 + 1));
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 15), 0);
    }

    #[test]
    fn sio_fifo_high_line_pends_on_newly_launched_core1() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.periph.sio.fifo.push_rx(1, 7);
        sys.step_one();
        assert!(sys.core0.scs.nvic.pending() & (1 << 16) != 0);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        assert!(sys.periph.sio.fifo.settle_needed());
        sys.step_one();
        assert!(sys.core1.scs.nvic.pending() & (1 << 16) != 0);
    }

    #[test]
    fn sio_fifo_psm_reset_and_release_recheck_high_lines() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        load_instructions(&mut sys, 0x2000_0100, &[0xe7fe]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.write_sio_core(0, 0x054, 7);
        sys.step_one();
        assert!(sys.core1.scs.nvic.pending() & (1 << 16) != 0);
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 16));
        sys.consume_step_effects();
        assert!(!sys.core1.is_running());
        assert!(sys.periph.sio.fifo.settle_needed());
        sys.step_one();
        assert!(!sys.periph.sio.fifo.settle_needed());
        assert!(sys.make_dma_bus().write32(0x4001_0004, 0));
        sys.consume_step_effects();
        assert!(sys.periph.sio.fifo.settle_needed());
        assert!(sys.periph.sio.fifo.irq_lines() & 1 != 0);
        sys.step_one();
        assert!(sys.core0.scs.nvic.pending() & (1 << 15) != 0);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.step_one();
        assert!(sys.core1.scs.nvic.pending() & (1 << 15) != 0);
    }

    #[test]
    fn sio_fifo_irq_dual_core_run_until_matches_step_one() {
        fn make() -> Rp2040System {
            let mut sys = Rp2040System::new();
            load_instructions(
                &mut sys,
                0x2000_0000,
                &[0x6008, 0x3001, 0xbf00, 0xbf00, 0xe7fa],
            );
            load_instructions(&mut sys, 0x2000_0100, &[0xbf30, 0xe7fd]);
            load_instructions(&mut sys, 0x2000_0300, &[0x6808, 0x3401, 0x4770]);
            sys.core0.cpu.pc = 0x2000_0000;
            sys.core0.cpu.r[0] = 1;
            sys.core0.cpu.r[1] = 0xd000_0054;
            sys.bus
                .sram_mut()
                .load(0x2000_0080, &0x2000_0301u32.to_le_bytes());
            sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
            sys.core1.cpu.r[1] = 0xd000_0058;
            sys.write_ppb(1, 0xe000_e100, 1 << 16);
            sys
        }
        let mut stepped = make();
        let mut batched = make();
        for tick in [5, 15, 30, 60, 90] {
            while stepped.current_tick.0 < tick {
                stepped.step_one();
            }
            batched.run_until(Tick(tick));
            assert_eq!(stepped.core0.cpu, batched.core0.cpu, "core 0 at {tick}");
            assert_eq!(stepped.core1.cpu, batched.core1.cpu, "core 1 at {tick}");
            assert_eq!(stepped.core1.cpu.r[4], batched.core1.cpu.r[4]);
            for (a, b) in [
                (&stepped.core0, &batched.core0),
                (&stepped.core1, &batched.core1),
            ] {
                assert_eq!(
                    a.scs.nvic.pending(),
                    b.scs.nvic.pending(),
                    "pending at {tick}"
                );
                assert_eq!(a.scs.nvic.active(), b.scs.nvic.active(), "active at {tick}");
            }
        }
        assert!(stepped.core1.cpu.r[4] > 0);
    }

    #[test]
    fn psm_core1_reset_drops_a_deferred_exception_entry() {
        let mut sys = Rp2040System::new();
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.pending_exception_entry[1] = true;
        load_instructions(&mut sys, 0x2000_0000, &[0x6008]); // STR r0, [r1]
        sys.core0.cpu.r[0] = 1 << 16;
        sys.core0.cpu.r[1] = 0x4001_0004; // PSM FRCE_OFF
        sys.step_one();
        assert!(!sys.core1.is_running());
        assert!(!sys.pending_exception_entry[1]);
    }

    #[test]
    fn psm_sio_reset_blocks_core1_launch_and_fifo_handshake_until_chain_recovers() {
        let mut sys = Rp2040System::new();
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 14));
        assert_eq!(sys.periph.psm.read(12) & (0b111 << 14), 0);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        assert!(!sys.core1.is_running());
        sys.write_sio_core(0, 0x054, 0);
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), None);
        assert_eq!(sys.periph.sio.fifo.peek_rd(1), Some(0));

        assert!(sys.make_dma_bus().write32(0x4001_0000, 1 << 16));
        assert_eq!(sys.periph.psm.read(12) & (1 << 16), 1 << 16);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        assert!(sys.core1.is_running());
    }

    #[test]
    fn psm_proc0_hold_follows_done_chain() {
        // RP2040 §2.13, PSM FRCE_OFF and DONE.
        let mut sys = Rp2040System::new();
        assert!(sys.make_dma_bus().write32(0x4001_0004, 1 << 14));
        sys.consume_step_effects();
        assert!(!sys.core0.is_running());
        assert!(sys.make_dma_bus().write32(0x4001_3004, 1 << 14));
        sys.consume_step_effects();
        assert!(sys.core0.is_running());
    }

    #[test]
    fn dma_psm_force_off_returns_core1_to_rom_wait() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        sys.periph.psm.write(0, 1 << 15, WriteKind::Normal);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        assert!(sys.core1.is_running());
        sys.bus
            .sram_mut()
            .load(0x2001_0000, &(1u32 << 16).to_le_bytes());
        sys.dma.write_reg(0, 0x2001_0000, WriteKind::Normal);
        sys.dma.write_reg(4, 0x4001_0004, WriteKind::Normal);
        sys.dma.write_reg(8, 1, WriteKind::Normal);
        sys.dma.write_reg(12, 1 | (2 << 2), WriteKind::Normal);
        sys.step_one();
        assert_eq!(sys.periph.psm.read(4), 1 << 16);
        assert!(!sys.core1.is_running());
    }

    #[test]
    fn resets_clr_alias_releases_domain_through_cpu_bus() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0x6008]); // STR r0, [r1]
        sys.core0.cpu.r[0] = 1 << 5;
        sys.core0.cpu.r[1] = 0x4000_f000; // RESETS RESET CLR alias
        sys.step_one();
        assert_eq!(sys.periph.resets.read(0) & (1 << 5), 0);
        assert_eq!(sys.periph.resets.read(8) & (1 << 5), 1 << 5);
    }

    #[test]
    fn adc_result_via_bus() {
        // Inject a half-Vref voltage, start a conversion via the ADC MMIO
        // (CS) directly, run the system until the conversion completes, then
        // read RESULT back through the CPU bus.
        let mut sys = Rp2040System::new();
        sys.periph.adc.set_channel_mv(0, 1650); // ~0x7FF at 12-bit/3.3V

        // CPU: LDR R0,[R1] reads ADC RESULT into R0, then loops back to the
        // LDR (B -4) so RESULT is re-read after the conversion completes.
        load_instructions(&mut sys, 0x20000000, &[0x6808, 0xE7FD]);
        sys.core0.cpu.r[1] = 0x4004c004; // ADC RESULT

        // Start a single conversion via the CS register.
        sys.periph.adc.write(sys.current_tick, 0x00, 0x1 | 0x4); // EN | START_ONCE

        // Run long enough for the 2us conversion (250 ticks).
        sys.run_until(Tick(400));
        let expected = (1650u64 * 0xFFF / 3300) as u32;
        assert_eq!(sys.core0.cpu.r[0], expected, "ADC RESULT read via bus");
    }

    #[test]
    fn adc_fifo_irq_reaches_nvic() {
        // With INTE+THRESH set, a free-running ADC must set NVIC IRQ 22 pending
        // once the FIFO crosses the threshold.
        let mut sys = Rp2040System::new();
        sys.periph.adc.set_channel_mv(0, 3300);
        // FCS: EN | THRESH=1
        sys.periph
            .adc
            .write(sys.current_tick, 0x08, 0x1 | (1 << 24));
        // INTE: FIFO interrupt
        sys.periph.adc.write(sys.current_tick, 0x18, 0x1);
        // CS: EN | START_MANY
        sys.periph.adc.write(sys.current_tick, 0x00, 0x1 | 0x8);

        // CPU just loops; don't enable IRQ in NVIC so it stays pending.
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);
        sys.run_until(Tick(400));

        assert!(
            sys.core0.scs.nvic.pending() & (1 << 22) != 0,
            "ADC_IRQ_FIFO (22) should be pending after FIFO threshold reached"
        );
    }

    #[test]
    fn adc_config_via_str_reaches_nvic() {
        // Same scenario as `adc_fifo_irq_reaches_nvic`, but every ADC register
        // (FCS, INTE, CS) is configured by a real STR instruction executed on
        // the CPU. This exercises the CPU store -> MmioRegion::Adc decode ->
        // WriteKind::apply -> Adc::write path, which the direct-injection tests
        // never touch.
        let mut sys = Rp2040System::new();
        sys.periph.adc.set_channel_mv(0, 3300);

        // R1 = ADC base, source values in R2/R3/R0.
        //   STR R2, [R1, #0x08]  -> FCS  = EN | THRESH(1)   (0x608A)
        //   STR R3, [R1, #0x18]  -> INTE = FIFO             (0x618B)
        //   STR R0, [R1, #0x00]  -> CS   = EN | START_MANY  (0x6008)
        //   B .                  -> spin                    (0xE7FE)
        #[rustfmt::skip]
        let code: &[u16] = &[
            0x608A, // STR R2, [R1, #0x08]  ; FCS = EN | THRESH=1
            0x618B, // STR R3, [R1, #0x18]  ; INTE = FIFO
            0x6008, // STR R0, [R1, #0x00]  ; CS = EN | START_MANY
            0xE7FE, // B .
        ];
        load_instructions(&mut sys, 0x20000000, code);
        sys.core0.cpu.r[0] = 0x1 | 0x8; // CS: EN | START_MANY
        sys.core0.cpu.r[1] = ADC_BASE; // ADC base = 0x4004c000
        sys.core0.cpu.r[2] = 0x1 | (1 << 24); // FCS: EN | THRESH=1
        sys.core0.cpu.r[3] = 0x1; // INTE: FIFO

        // Don't enable IRQ 22 in NVIC so the pending bit stays observable.
        sys.run_until(Tick(600));

        // The STR-driven config must have landed: read CS/FCS/INTE back through
        // the bus decode path and confirm the bits the CPU wrote are present.
        assert_eq!(
            sys.periph.adc.debug_read(0x18) & 0x1,
            0x1,
            "INTE.FIFO written via STR should be set"
        );
        assert_ne!(
            sys.periph.adc.debug_read(0x08) & 0x1,
            0,
            "FCS.EN written via STR should be set"
        );

        assert!(
            sys.core0.scs.nvic.pending() & (1 << 22) != 0,
            "ADC_IRQ_FIFO (22) should be pending after STR-configured free-run \
             crosses the FIFO threshold"
        );
    }

    #[test]
    fn dma_paced_by_adc_dreq_drains_fifo() {
        // Regression: a DMA channel with TREQ_SEL = DREQ_ADC (36) must be paced
        // by the ADC FIFO DREQ. With FCS.DREQ_EN set and samples in the FIFO,
        // `assemble_dreq` has to assert bit 36 so the channel transfers ADC
        // results out of the FIFO read port. Before ADC was wired into
        // `assemble_dreq`, this channel stalled forever and the FIFO never
        // drained.
        use crate::dma::DREQ_ADC;

        let mut sys = Rp2040System::new();
        sys.periph.adc.set_channel_mv(0, 3300); // full-scale -> 0xFFF

        // FCS: EN | DREQ_EN | THRESH=1 so DREQ asserts once a sample lands.
        sys.periph
            .adc
            .write(sys.current_tick, 0x08, 0x1 | (1 << 3) | (1 << 24));
        // CS: EN | START_MANY -> free-running conversions fill the FIFO.
        sys.periph.adc.write(sys.current_tick, 0x00, 0x1 | 0x8);

        // DMA ch0: read the ADC FIFO read port (no incr), write to SRAM (incr),
        // word transfers, TREQ_SEL = DREQ_ADC.
        let adc_fifo = ADC_BASE + 0x0C;
        let dst = 0x20001000u32;
        sys.dma.write_reg(0x00, adc_fifo, WriteKind::Normal); // READ_ADDR
        sys.dma.write_reg(0x04, dst, WriteKind::Normal); // WRITE_ADDR
        sys.dma.write_reg(0x08, 1, WriteKind::Normal); // TRANS_COUNT
        // CTRL: EN | DATA_SIZE=word | INCR_WRITE | TREQ_SEL=DREQ_ADC
        let ctrl = 0x01 | (2 << 2) | (1 << 5) | ((DREQ_ADC as u32) << 15);
        sys.dma.write_reg(0x0C, ctrl, WriteKind::Normal); // CTRL_TRIG

        assert!(sys.dma.has_active_channels());

        // CPU spins elsewhere; ADC fills the FIFO and DMA drains it in parallel.
        load_instructions(&mut sys, 0x20010000, &[0xE7FE]);
        sys.run_until(Tick(2000));

        // The channel must have completed (FIFO DREQ paced the transfer).
        assert!(
            !sys.dma.has_active_channels(),
            "DMA paced by DREQ_ADC should complete once the ADC FIFO has data"
        );

        // The transferred word is the 12-bit conversion result from the FIFO.
        let got = {
            let mut bus = sys.make_dma_bus();
            bus.read32(dst).unwrap()
        };
        assert_eq!(
            got & 0xFFF,
            0xFFF,
            "DMA should have copied the full-scale ADC sample out of the FIFO"
        );
    }

    #[test]
    fn adc_atomic_set_alias_via_str() {
        // Write the ADC INTE register through its atomic SET alias
        // (base + 0x2000) using a real STR. This exercises the
        // WriteKind::from_apb_address strip + WriteKind::Set::apply RMW path
        // for the ADC region, which the Normal-write tests don't cover.
        let mut sys = Rp2040System::new();

        // Pre-seed INTE via a normal bus store so the SET alias has a base to
        // RMW against; we leave it clear and let the SET alias raise bit 0.
        // R1 = INTE SET alias = ADC_BASE + 0x2000 + 0x18.
        //   STR R0, [R1, #0]  -> SET INTE.FIFO   (0x6008)
        //   B .                                  (0xE7FE)
        #[rustfmt::skip]
        let code: &[u16] = &[
            0x6008, // STR R0, [R1, #0]  ; atomic-SET INTE bit 0
            0xE7FE, // B .
        ];
        load_instructions(&mut sys, 0x20000000, code);
        sys.core0.cpu.r[0] = 0x1; // bits to set: INTE.FIFO
        sys.core0.cpu.r[1] = ADC_BASE + 0x2000 + 0x18; // INTE SET alias

        sys.step_one(); // execute the STR

        assert_eq!(
            sys.periph.adc.debug_read(0x18) & 0x1,
            0x1,
            "atomic SET alias STR should set INTE.FIFO via WriteKind::Set"
        );
    }

    #[test]
    fn same_tick_drain_cpu_and_timer() {
        // When timer alarm is already due at current_tick, both CPU and Timer
        // should be stepped in the same step_one() call. CPU first (lower SubsystemId).
        let mut sys = Rp2040System::new();
        // NOP (0xBF00), infinite loop (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);

        // Set alarm0 to fire at 0us (already due at tick 0)
        sys.periph.timer.write(Tick::ZERO, 0x10, 0); // alarm0 = 0us
        sys.periph.timer.write(Tick::ZERO, 0x38, 1); // INTE = alarm0 enabled

        // Timer should be due at current_tick (alarm already past)
        assert_eq!(
            sys.periph.timer.next_due(sys.current_tick),
            Some(Tick::ZERO)
        );

        // step_one() should drain both CPU and Timer at tick 0
        sys.step_one();

        // CPU executed NOP: PC advanced
        assert_eq!(sys.core0.cpu.pc, 0x20000002);
        // Timer alarm fired: raw_ints set, NVIC should have pending IRQ
        // (but IRQ entry may have already happened in check_pending_irqs)
        // Verify alarm was processed (disarmed)
        assert_eq!(
            sys.periph.timer.read(sys.current_tick, 0x20),
            0,
            "alarm should be disarmed"
        );
    }

    // --- PWM integration tests ---

    #[test]
    fn pwm_batch_anchor_is_flushed_on_return() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x2000_0000, &[0xe7fe]);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.periph.pwm.write(0, 1);
        sys.run_until(Tick(1000));
        assert!(!sys.periph.pwm.is_lazy());
        assert!(sys.batched_ticks() > 900);
    }

    /// PWM base 0x40050000 decodes to the PWM region (not unmapped / stub).
    #[test]
    fn pwm_mmio_decode() {
        match decode_mmio(0x40050000) {
            MmioRegion::Pwm { offset: 0, .. } => {}
            other => panic!("0x40050000 should decode to PWM, got {:?}", other),
        }
        // Slice 3 CSR = base + 0x14*3.
        match decode_mmio(0x40050000 + 0x14 * 3) {
            MmioRegion::Pwm { offset, .. } => assert_eq!(offset, 0x3C),
            other => panic!("expected PWM, got {:?}", other),
        }
    }

    /// A free-running PWM slice wraps and raises PWM_IRQ_WRAP (NVIC IRQ 4)
    /// after exactly TOP+1 ticks, settled through `step_one()`.
    #[test]
    fn pwm_wrap_irq_reaches_nvic() {
        let mut sys = Rp2040System::new();
        // CPU spins in an infinite loop while the PWM runs.
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);

        // Configure PWM slice 0 (offsets relative to PWM base 0x40050000).
        sys.periph.pwm.write(0x10, 3); // CH0_TOP = 3 (period 4)
        sys.periph.pwm.write(0xA8, 1); // INTE: slice 0
        sys.periph.pwm.write(0x00, 0x1); // CH0_CSR: EN
        // Enable NVIC IRQ 4 (ISER bit 4) but mask exception entry so the
        // pending bit is observable rather than immediately taken.
        sys.core0.scs.nvic.write_reg(0xE000E100, 1 << 4);
        sys.core0.cpu.primask = true;

        // 3 ticks: counter 1,2,3, no wrap yet.
        for _ in 0..3 {
            sys.step_one();
        }
        assert_eq!(sys.periph.pwm.counter(0), 3, "counter at TOP before wrap");
        assert_eq!(
            sys.core0.scs.nvic.pending() & (1 << 4),
            0,
            "no PWM IRQ before wrap"
        );

        // 4th tick: wraps to 0 and raises PWM_IRQ_WRAP.
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 0, "wrapped to 0");
        assert_eq!(
            sys.periph.pwm.read(0xA4) & 1,
            1,
            "raw wrap interrupt latched"
        );
        assert_ne!(
            sys.core0.scs.nvic.pending() & (1 << 4),
            0,
            "PWM_IRQ_WRAP (IRQ 4) pending in NVIC"
        );
    }

    /// PWM output drives a GPIO pin when IO_BANK0 FUNCSEL selects PWM (func 4).
    #[test]
    fn pwm_drives_gpio_via_funcsel() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);

        // Slice 0 channel A drives GPIO0. TOP=9 (period 10), CC.A=5 => 50% duty.
        sys.periph.pwm.write(0x10, 9); // CH0_TOP
        sys.periph.pwm.write(0x0C, 5); // CH0_CC: A=5
        sys.periph.pwm.write(0x00, 0x1); // CH0_CSR: EN
        // GPIO0_CTRL (IO_BANK0 0x40014004) FUNCSEL = 4 (PWM_A[0]).
        sys.write_io_bank0(0x40014004, 4);

        // At ctr=0, A is high (0 < 5). Settle GPIO and observe pin 0.
        sys.step_one();
        assert!(
            sys.resolved_gpio.is_output_high(0),
            "PWM should drive GPIO0 high at ctr<CC.A"
        );

        // Advance until ctr reaches 5; A goes low.
        sys.run_until(Tick(6));
        assert!(
            !sys.resolved_gpio.is_output_high(0),
            "PWM drives GPIO0 low once ctr>=CC.A"
        );
    }

    /// PWM B-pin DIVMODE wiring (rising-edge mode) advances the counter from
    /// an external GPIO input transition driven through `set_circuit_gpio_input`.
    /// Slice 0 channel B corresponds to GPIO1.
    #[test]
    fn pwm_b_pin_rising_edge_advances_counter() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);

        // CH0: TOP=0xFFFF, DIVMODE=10 (BRising), EN.
        sys.periph.pwm.write(0x10, 0xFFFF);
        sys.periph.pwm.write(0x00, 0x1 | (2 << 4));
        // GPIO1 is an input pin (no FUNCSEL change needed: PWM samples the
        // pad regardless of which peripheral drives it; here nothing drives
        // it from the SoC side, so host drive controls the level).
        // Establish baseline LOW.
        sys.set_gpio_input(0);
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 0, "no edges yet");

        // Drive GPIO1 high: rising edge -> counter advances.
        sys.set_gpio_input(1 << 1);
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 1, "0->1 edge counted once");

        // Holding high does not keep counting.
        sys.step_one();
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 1, "same level => no edge");

        // Drop GPIO1 (falling edge ignored in BRising), then rise again.
        sys.set_gpio_input(0);
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 1, "1->0 ignored in BRising");
        sys.set_gpio_input(1 << 1);
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 2, "next 0->1 edge counted");
    }

    #[test]
    fn pwm_selected_b_pin_counts_external_edges() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);
        sys.periph.io_bank0.write(0x4001_400c, 4);
        sys.periph.pwm.write(0x10, 0xffff);
        sys.periph.pwm.write(0x00, 1 | (2 << 4));
        sys.set_gpio_input(0);
        sys.step_one();
        for expected in 1..=2 {
            sys.set_gpio_input(1 << 1);
            sys.step_one();
            assert_eq!(sys.periph.pwm.counter(0), expected);
            assert!(!sys.resolved_gpio.pin_oe(1));
            sys.set_gpio_input(0);
            sys.step_one();
        }
    }

    /// BHigh mode: counter only advances on the divided clock while the B-pin
    /// is high. Verifies the SoC wiring forwards the live GPIO level.
    #[test]
    fn pwm_b_pin_high_gates_counter() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);

        // CH0: TOP=0xFFFF, DIVMODE=01 (BHigh), EN.
        sys.periph.pwm.write(0x10, 0xFFFF);
        sys.periph.pwm.write(0x00, 0x1 | (1 << 4));

        // B pin (GPIO1) low: stepping must not advance the counter.
        sys.set_gpio_input(0);
        for _ in 0..5 {
            sys.step_one();
        }
        assert_eq!(sys.periph.pwm.counter(0), 0, "BHigh + low gates off");

        // Drive B pin high: each tick advances once (DIV=1.0).
        sys.set_gpio_input(1 << 1);
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 1, "BHigh + high advances");
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 2);

        // Drop B pin: counter freezes.
        sys.set_gpio_input(0);
        sys.step_one();
        assert_eq!(pwm_counter_unchanged(&sys, 2), 2, "gates off again");
    }

    fn pwm_counter_unchanged(sys: &Rp2040System, expected: u16) -> u16 {
        let c = sys.periph.pwm.counter(0);
        assert_eq!(c, expected);
        c
    }

    /// PWM stepping is scheduled only while a free-running slice is enabled.
    #[test]
    fn pwm_next_due_gates_stepping() {
        let mut sys = Rp2040System::new();
        assert_eq!(
            sys.periph.pwm.next_due(sys.current_tick),
            None,
            "idle PWM should not be scheduled"
        );
        sys.periph.pwm.write(0x10, 9); // CH0_TOP
        sys.periph.pwm.write(0x00, 0x1); // CH0_CSR: EN
        assert_eq!(
            sys.periph.pwm.next_due(sys.current_tick),
            Some(Tick(sys.current_tick.0 + 1)),
            "enabled slice schedules a counter edge next tick"
        );
    }

    /// Regression: in BRising (and BFalling) DIVMODE the counter advances
    /// inside `observe_b_pin` rather than `step`. The SoC must still mark
    /// GPIO dirty so that PWM-driven A-channel outputs are re-resolved when
    /// the counter changes; otherwise the resolved GPIO level is stale.
    #[test]
    fn pwm_b_pin_edge_marks_gpio_dirty() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);

        // Slice 0: TOP large, CC.A = 1, DIVMODE=BRising (2), EN.
        // - ctr=0 -> output A high (0 < 1).
        // - ctr>=1 -> output A low.
        sys.periph.pwm.write(0x10, 0xFFFF); // CH0_TOP
        sys.periph.pwm.write(0x0C, 1); // CH0_CC: A=1
        sys.periph.pwm.write(0x00, 0x1 | (2 << 4)); // CH0_CSR: EN | DIVMODE=BRising
        // GPIO0 (channel A output) driven by PWM (func 4).
        sys.write_io_bank0(0x40014004, 4);

        // Baseline: GPIO1 (B-pin) low; ctr=0 -> A high.
        sys.set_gpio_input(0);
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 0, "no edges yet");
        assert!(
            sys.resolved_gpio.is_output_high(0),
            "ctr=0 < CC.A=1 -> A high"
        );

        // Rising edge on GPIO1 -> counter advances to 1 inside observe_b_pin.
        // The PWM-driven A output must follow: 1 < 1 is false, so A goes low.
        sys.set_gpio_input(1 << 1);
        sys.step_one();
        assert_eq!(sys.periph.pwm.counter(0), 1, "0->1 edge counted");
        assert!(
            !sys.resolved_gpio.is_output_high(0),
            "PWM output must re-resolve after BRising counter advance"
        );
    }

    // --- RTC integration tests ---

    /// RTC base 0x4005_c000 decodes to the RTC region (not unmapped / stub).
    #[test]
    fn rtc_mmio_decode() {
        match decode_mmio(0x4005_c000) {
            MmioRegion::Rtc { offset: 0, .. } => {}
            other => panic!("0x4005_c000 should decode to RTC, got {:?}", other),
        }
        // INTS register sits at +0x2C.
        match decode_mmio(0x4005_c000 + 0x2C) {
            MmioRegion::Rtc { offset, .. } => assert_eq!(offset, 0x2C),
            other => panic!("expected RTC, got {:?}", other),
        }
    }

    /// CPU writes through the bus reach the RTC: configure the calendar via
    /// MMIO, run step_one() long enough to roll over one second, and observe
    /// RTC_0 reflect the advance.
    #[test]
    fn rtc_waits_for_xosc_startup() {
        let mut sys = Rp2040System::new();
        let p = &mut sys.periph;
        p.xosc.write(12, 1, WriteKind::Normal, 0);
        p.xosc.write(0, 0xfab_aa0, WriteKind::Normal, 0);
        p.clocks.write(0x6c, 0x860, WriteKind::Normal);
        p.refresh_rtc(1);
        p.rtc.write(Tick(1), 12, 1);
        let ready = p.xosc.stable_at().unwrap();
        assert_eq!(p.rtc.next_due(), Some(Tick(ready + 11)));
        p.rtc.advance_to(Tick(ready + 11));
        assert_eq!(p.rtc.debug_read(0x1c) & 63, 1);
    }

    #[test]
    fn rtc_advances_through_step_one() {
        let mut sys = Rp2040System::new();
        // CPU just spins so step_one() ticks the clock.
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);

        // CLKDIV_M1 = 9 → period = 10 ticks per RTC second.
        sys.periph.rtc.write(sys.current_tick, 0x00, 9);
        // SETUP: 2024-01-01 23:59:58 (Monday, DOTW=1).
        // SETUP_0 layout: year[23:12] | month[11:8] | day[4:0].
        sys.periph
            .rtc
            .write(sys.current_tick, 0x04, (2024u32 << 12) | (1 << 8) | 1);
        sys.periph.rtc.write(
            sys.current_tick,
            0x08,
            (1u32 << 24) | 23 << 16 | 59 << 8 | 58,
        );
        // LOAD then enable.
        sys.periph.rtc.write(sys.current_tick, 0x0C, 1 << 4);
        sys.periph.rtc.write(sys.current_tick, 0x0C, 1);

        // Run 25 ticks: 2 seconds + a bit. Should roll past midnight.
        for _ in 0..25 {
            sys.step_one();
        }
        let r1 = sys.periph.rtc.read(0x18);
        // Day should now be 2.
        assert_eq!(r1 & 0x1F, 2, "RTC rolled over midnight via step_one()");
    }

    /// An RTC alarm match latches INT.RTC and the IRQ settle path pumps it
    /// into NVIC IRQ 25 (RTC_IRQ).
    #[test]
    fn rtc_alarm_irq_reaches_nvic() {
        let mut sys = Rp2040System::new();
        // CPU spins in an infinite branch loop; mask exceptions so the
        // pending bit is observable.
        load_instructions(&mut sys, 0x20000000, &[0xE7FE]);
        sys.core0.cpu.primask = true;

        // CLKDIV_M1 = 0 → period = 1 tick. Alarm at sec=2.
        sys.periph.rtc.write(sys.current_tick, 0x00, 0);
        // SETUP_0 layout: year[23:12] | month[11:8] | day[4:0].
        sys.periph
            .rtc
            .write(sys.current_tick, 0x04, (2024u32 << 12) | (1 << 8) | 1);
        sys.periph.rtc.write(sys.current_tick, 0x08, 0);
        sys.periph.rtc.write(sys.current_tick, 0x0C, 1 << 4);
        sys.periph.rtc.write(sys.current_tick, 0x0C, 1);
        // Arm IRQ on SEC=2 (only SEC enabled). Clear any spurious latch from
        // the partial-config window, then enable INT.RTC and the NVIC line.
        sys.periph
            .rtc
            .write(sys.current_tick, 0x14, (1u32 << 28) | 2);
        sys.periph.rtc.write(sys.current_tick, 0x10, 1 << 28);
        sys.periph.rtc.write(sys.current_tick, 0x20, 1);
        sys.periph.rtc.write(sys.current_tick, 0x24, 1);
        // Enable NVIC IRQ 25 (ISER bit 25).
        sys.core0.scs.nvic.write_reg(0xE000E100, 1 << 25);

        // Step enough ticks to reach sec=2; settle should mark IRQ 25 pending.
        for _ in 0..3 {
            sys.step_one();
        }
        assert_eq!(
            sys.periph.rtc.read(0x2C) & 1,
            1,
            "RTC INTS asserted after alarm match"
        );
        assert_ne!(
            sys.core0.scs.nvic.pending() & (1 << 25),
            0,
            "RTC_IRQ (NVIC IRQ 25) pending"
        );
    }

    // --- C6 integration tests ---

    #[test]
    fn dma_memory_to_memory_unpaced() {
        let mut sys = Rp2040System::new();
        // Write source data to SRAM
        let src = 0x20000000u32;
        let dst = 0x20001000u32;
        for i in 0..4u32 {
            sys.bus
                .sram_mut()
                .load(src + i * 4, &(0xDEAD0000 + i).to_le_bytes());
        }
        // Configure DMA ch0: word transfers, unpaced, incr read+write
        use crate::dma::TREQ_UNPACED;
        sys.dma.write_reg(0x00, src, WriteKind::Normal); // READ_ADDR
        sys.dma.write_reg(0x04, dst, WriteKind::Normal); // WRITE_ADDR
        sys.dma.write_reg(0x08, 4, WriteKind::Normal); // TRANS_COUNT
        let ctrl = 0x01 | (2 << 2) | (1 << 4) | (1 << 5) | ((TREQ_UNPACED as u32) << 15);
        sys.dma.write_reg(0x0C, ctrl, WriteKind::Normal); // CTRL_TRIG

        // DMA should be active
        assert!(sys.dma.has_active_channels());

        // Run: CPU loops, DMA transfers in parallel
        load_instructions(&mut sys, 0x20010000, &[0xE7FE]); // infinite loop at separate addr
        sys.run_until(Tick(20));

        // Verify copied data
        for i in 0..4u32 {
            assert_eq!(
                sys.bus.sram().read32(dst + i * 4),
                Some(0xDEAD0000 + i),
                "word {} not copied",
                i
            );
        }
        assert!(!sys.dma.has_active_channels());
    }

    #[test]
    fn null_function_overrides_separate_pad_and_input() {
        let mut sys = Rp2040System::new();
        sys.write_io_bank0(0x4001_4004, 31 | 3 << 8 | 3 << 12 | 1 << 16 | 1 << 28);
        sys.settle_gpio();
        assert_eq!(sys.pin_levels() & 1, 1);
        assert_eq!(sys.periph.peripheral_input(sys.pin_levels()) & 1, 0);
        assert_eq!(sys.debug_read_peripheral(0xD000_0004).unwrap() & 1, 0);
        assert_eq!(
            sys.periph.read_io(0x4001_4000),
            1 << 9 | 1 << 13 | 1 << 17 | 1 << 24
        );
    }
    #[test]
    fn gpio_resolve_funcsel_pio0() {
        let mut sys = Rp2040System::new();
        // Set GPIO0 FUNCSEL to PIO0 (func 6)
        sys.write_io_bank0(0x40014004, 6);
        sys.write_sio(0x010, 0b01); // SIO drives pin 0 high
        sys.resolve_gpio();
        // Pin 0 FUNCSEL = PIO0, PIO0 output is 0 → resolved should be 0 for pin 0
        assert_eq!(
            sys.resolved_gpio.out() & 1,
            0,
            "pin 0 should follow PIO0 (0)"
        );

        sys.write_io_bank0(0x4001_400c, 5);
        sys.write_sio(0x010, 0b10);
        sys.resolve_gpio();
        assert_eq!(
            sys.resolved_gpio.out() & 0b10,
            0b10,
            "pin 1 should follow SIO"
        );
    }

    #[test]
    fn pio_decode_alias_test() {
        // Normal
        let (off, wk) = pio_decode_alias(0x50200010, 0x50200000);
        assert_eq!(off, 0x010);
        assert_eq!(wk, WriteKind::Normal);
        // XOR (+0x1000) — datasheet §2.1.2 / pico-sdk REG_ALIAS_XOR_BITS
        let (off, wk) = pio_decode_alias(0x50201010, 0x50200000);
        assert_eq!(off, 0x010);
        assert_eq!(wk, WriteKind::Xor);
        // SET (+0x2000)
        let (off, wk) = pio_decode_alias(0x50202010, 0x50200000);
        assert_eq!(off, 0x010);
        assert_eq!(wk, WriteKind::Set);
        // CLR (+0x3000)
        let (off, wk) = pio_decode_alias(0x50203010, 0x50200000);
        assert_eq!(off, 0x010);
        assert_eq!(wk, WriteKind::Clr);
    }

    #[test]
    fn pin_levels_output_enabled_returns_driven_value() {
        let mut sys = Rp2040System::new();
        // GPIO0: SIO output, driven high → pin level = 1
        sys.write_io_bank0(0x40014004, 5); // FUNCSEL = SIO
        sys.write_sio(0x020, 1);
        sys.write_sio(0x010, 1);
        sys.resolve_gpio();
        assert_eq!(sys.pin_levels() & 1, 1, "OE=1, OUT=1 → level high");

        // GPIO0: SIO output, driven low → pin level = 0
        sys.write_sio(0x010, 0);
        sys.resolve_gpio();
        assert_eq!(sys.pin_levels() & 1, 0, "OE=1, OUT=0 → level low");
    }

    #[test]
    fn pin_levels_input_only_returns_external_value() {
        let mut sys = Rp2040System::new();
        // GPIO3: OE=0, external input drives high
        sys.set_gpio_input(1 << 3);
        assert_eq!(
            sys.pin_levels() & (1 << 3),
            1 << 3,
            "OE=0, input=1 → level high"
        );
    }

    #[test]
    fn three_layer_gpio_input_or_merge() {
        let mut sys = Rp2040System::new();
        // Board drives GPIO24 (VBUS sense)
        sys.update_board_gpio_input(1 << 24, 1 << 24);
        // Circuit drives GPIO15 (external button)
        sys.set_circuit_gpio_input(1 << 15);
        // Test/CLI drives GPIO0
        sys.set_gpio_input(1 << 0);

        // All three should be visible in resolved input
        let input = sys.resolved_gpio.input();
        assert!(input & (1 << 24) != 0, "board layer: GPIO24");
        assert!(input & (1 << 15) != 0, "circuit layer: GPIO15");
        assert!(input & (1 << 0) != 0, "external layer: GPIO0");

        // Undriven pin should be low
        assert!(input & (1 << 10) == 0, "undriven GPIO10");
    }

    #[test]
    fn three_layer_merge_via_resolve_gpio() {
        let mut sys = Rp2040System::new();
        // Set up layers before resolve_gpio()
        sys.update_board_gpio_input(1 << 20, 1 << 20);
        sys.set_circuit_gpio_input(1 << 10);
        sys.set_gpio_input(1 << 5);

        // resolve_gpio() is called inside step_one(); simulate it directly
        sys.resolve_gpio();

        let input = sys.resolved_gpio.input();
        assert!(input & (1 << 20) != 0, "board via resolve_gpio");
        assert!(input & (1 << 10) != 0, "circuit via resolve_gpio");
        assert!(input & (1 << 5) != 0, "external via resolve_gpio");
    }

    #[test]
    fn overlapping_layers_or_merge_and_partial_clear() {
        let mut sys = Rp2040System::new();
        // Both circuit and external drive GPIO5
        sys.set_circuit_gpio_input(1 << 5);
        sys.set_gpio_input(1 << 5);

        let input = sys.resolved_gpio.input();
        assert!(input & (1 << 5) != 0, "both layers high");

        // Clear circuit only — external still holds GPIO5 high
        sys.set_circuit_gpio_input(0);
        let input = sys.resolved_gpio.input();
        assert!(
            input & (1 << 5) != 0,
            "external still holds GPIO5 high after circuit clear"
        );

        // Clear external too — now GPIO5 is low
        sys.set_gpio_input(0);
        let input = sys.resolved_gpio.input();
        assert!(input & (1 << 5) == 0, "GPIO5 low after both layers cleared");
    }

    #[test]
    fn circuit_gpio_input_independent_of_external() {
        let mut sys = Rp2040System::new();
        sys.set_circuit_gpio_input(1 << 5);
        sys.set_gpio_input(1 << 6);

        // Both visible
        let input = sys.resolved_gpio.input();
        assert!(input & (1 << 5) != 0);
        assert!(input & (1 << 6) != 0);

        // Clearing circuit layer doesn't affect external
        sys.set_circuit_gpio_input(0);
        let input = sys.resolved_gpio.input();
        assert!(input & (1 << 5) == 0, "circuit cleared");
        assert!(input & (1 << 6) != 0, "external preserved");
    }

    // -----------------------------------------------------------------------
    // Optimization invariant: gpio_dirty cleared after resolve_gpio
    // -----------------------------------------------------------------------

    #[test]
    fn gpio_dirty_cleared_after_step_without_gpio_write() {
        let mut sys = Rp2040System::new();
        // NOP loop — no GPIO writes
        load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);
        assert!(sys.effects.gpio_dirty, "initially dirty");

        sys.step_one();
        assert!(
            !sys.effects.gpio_dirty,
            "gpio_dirty must be cleared after step with no GPIO write"
        );

        // Second step: still no GPIO write → should stay clean
        sys.step_one();
        assert!(
            !sys.effects.gpio_dirty,
            "gpio_dirty should remain false when no GPIO output changes"
        );
    }

    // -----------------------------------------------------------------------
    // Optimization invariant: cpu_flags consumed-and-cleared each step
    // -----------------------------------------------------------------------

    #[test]
    fn cpu_flags_stay_clear_across_idle_steps() {
        let mut sys = Rp2040System::new();
        // NOP loop — no SRAM code writes, no SIO FIFO writes
        load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);
        for _ in 0..5 {
            sys.step_one();
            assert_eq!(
                sys.effects.cpu_flags, 0,
                "cpu_flags must be consumed/clear after every idle step"
            );
        }
    }

    #[test]
    fn cpu_flags_stay_clear_after_sram_write_step() {
        let mut sys = Rp2040System::new();
        // STR R1, [R0] writing into SRAM code region, then loop.
        // R0 = 0x20000100 (code region), R1 = arbitrary value.
        load_instructions(&mut sys, 0x20000000, &[0x6001, 0xE7FE]); // STR r1,[r0]; B .
        sys.core0.cpu.reg.r[0] = 0x20000100;
        sys.core0.cpu.reg.r[1] = 0xBF00;

        sys.step_one(); // executes the STR; SRAM writes do not set CPU effect bits
        assert_eq!(
            sys.effects.cpu_flags, 0,
            "SRAM writes must not set CPU effect bits"
        );

        sys.step_one();
        assert_eq!(sys.effects.cpu_flags, 0, "no leak into subsequent steps");
    }

    // -----------------------------------------------------------------------
    // Optimization invariant: idle peripherals report no work needed
    // -----------------------------------------------------------------------

    #[test]
    fn idle_peripherals_fast_paths() {
        let mut sys = Rp2040System::new();
        // NOP loop — exercises the common "idle peripherals" hot path
        load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);

        // Run a few steps to reach steady state
        for _ in 0..10 {
            sys.step_one();
        }

        let tick = sys.current_tick;

        // All peripheral fast-path guards should indicate idle
        assert_eq!(
            sys.periph.timer.next_due(tick),
            None,
            "Timer next_due must be None when no alarms armed"
        );
        assert!(
            !sys.periph.timer.has_irq_enabled(),
            "Timer IRQ settle must skip when inte/intf are 0"
        );
        assert_eq!(
            sys.dma.next_due(tick),
            None,
            "DMA next_due must be None when no channels active"
        );
        assert!(
            !sys.dma.has_irq_enabled(),
            "DMA IRQ settle must skip when inte/intf are 0"
        );
        assert_eq!(
            sys.periph.pio0.next_due(),
            None,
            "PIO0 next_due must be None when no SMs enabled"
        );
        assert!(
            !sys.periph.pio0.has_irq_enabled(),
            "PIO0 IRQ settle must skip when inte/intf are 0"
        );
        assert_eq!(
            sys.periph.pio1.next_due(),
            None,
            "PIO1 next_due must be None when no SMs enabled"
        );
        assert!(
            !sys.periph.pio1.has_irq_enabled(),
            "PIO1 IRQ settle must skip when inte/intf are 0"
        );
        assert!(
            !sys.effects.gpio_dirty,
            "gpio_dirty must be false in steady-state NOP loop"
        );
    }

    #[test]
    fn sev_sets_event_registers() {
        let mut sys = Rp2040System::new();
        // SEV instruction: 0xBF40
        load_instructions(&mut sys, 0x20000000, &[0xBF40, 0xE7FE]);
        sys.step_one();
        assert!(sys.event_register(0), "core 0 event should be set");
        assert!(sys.event_register(1), "core 1 event should be set");
    }

    #[test]
    fn wfe_with_event_clears_and_continues() {
        let mut sys = Rp2040System::new();
        // SEV then WFE: event is consumed, execution continues
        // SEV (0xBF40), WFE (0xBF20), NOP (0xBF00), infinite loop (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0xBF40, 0xBF20, 0xBF00, 0xE7FE]);
        sys.step_one(); // SEV
        assert!(sys.event_register(0));
        sys.step_one(); // WFE (consumes event, continues)
        assert!(!sys.event_register(0), "event should be consumed");
        assert!(!sys.is_wfe_sleeping(0), "should not be sleeping");
        assert_eq!(sys.core0.cpu.pc, 0x20000004, "should advance past WFE");
    }

    #[test]
    fn wfe_without_event_sleeps() {
        let mut sys = Rp2040System::new();
        sys.core0.clear_event(); // ROM's power-on SEV would satisfy the first WFE.
        // WFE (0xBF20), NOP (0xBF00), infinite loop (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0xBF20, 0xBF00, 0xE7FE]);
        sys.step_one(); // WFE — no event, should sleep
        assert!(sys.is_wfe_sleeping(0), "should be sleeping");
        assert_eq!(
            sys.core0.cpu.pc, 0x20000000,
            "PC rewound to WFE instruction"
        );
    }

    #[test]
    fn dual_core_state_initialized() {
        let sys = Rp2040System::new();
        // Core 1 starts not running
        assert!(!sys.core1.is_running());
        // Core 1 CPU is at default state
        assert_eq!(sys.core1.cpu.pc, 0);
        assert_eq!(sys.core1.cpu.sp_main, 0);
        assert_eq!(sys.core1.cpu.mode, crate::cpu::ExecMode::Thread);
    }

    // -----------------------------------------------------------------------
    // DebugTarget tests
    // -----------------------------------------------------------------------

    #[test]
    fn debug_halt_prevents_execution() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #42; B .-2
        load_instructions(&mut sys, 0x20000000, &[0x202A, 0xE7FE]);

        // Halt core 0 before stepping
        sys.halt(0);
        assert!(DebugTarget::is_halted(&sys, 0));

        let pc_before = sys.core0.cpu.pc;
        sys.step_one();
        // PC should NOT have advanced (instruction was not executed)
        assert_eq!(sys.core0.cpu.pc, pc_before);
        assert_eq!(sys.core0.cpu.r[0], 0, "R0 unchanged when halted");
    }

    #[test]
    fn debug_resume_allows_execution() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #42; B .-2
        load_instructions(&mut sys, 0x20000000, &[0x202A, 0xE7FE]);

        sys.halt(0);
        sys.step_one(); // halted, no progress
        assert_eq!(sys.core0.cpu.r[0], 0);

        sys.resume(0);
        assert!(!DebugTarget::is_halted(&sys, 0));
        sys.step_one(); // should execute MOVS R0, #42
        assert_eq!(sys.core0.cpu.r[0], 42);
    }

    #[test]
    fn debug_single_step_executes_one_instruction() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #1; MOVS R1, #2; B .-2
        load_instructions(&mut sys, 0x20000000, &[0x2001, 0x2102, 0xE7FE]);

        sys.halt(0);
        let reason = sys.single_step(0);
        assert_eq!(reason, StopReason::SingleStep);
        assert_eq!(sys.core0.cpu.r[0], 1, "first instruction executed");
        assert_eq!(sys.core0.cpu.r[1], 0, "second instruction NOT executed");
        assert!(
            DebugTarget::is_halted(&sys, 0),
            "core re-halted after single step"
        );
    }

    #[test]
    fn debug_single_step_over_breakpoint() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #1; MOVS R1, #2; B .-2
        load_instructions(&mut sys, 0x20000000, &[0x2001, 0x2102, 0xE7FE]);

        // Set breakpoint at the first instruction and run to hit it
        sys.set_breakpoint(0x20000000);
        let reason = sys.run_until_stop(Tick(100));
        assert_eq!(reason, StopReason::Breakpoint(0x20000000));
        assert_eq!(sys.core0.cpu.pc, 0x20000000, "stopped at breakpoint");

        // Single step should execute past the breakpoint
        let reason = sys.single_step(0);
        assert_eq!(reason, StopReason::SingleStep);
        assert_eq!(sys.core0.cpu.r[0], 1, "instruction at breakpoint executed");
        assert_eq!(sys.core0.cpu.pc, 0x20000002, "PC advanced past breakpoint");
    }

    #[test]
    fn debug_read_write_registers() {
        let mut sys = Rp2040System::new();

        // Write and read back r0-r12
        for reg in 0..=12u16 {
            assert!(sys.write_register(0, reg, 100 + reg as u32));
            assert_eq!(sys.read_register(0, reg), Some(100 + reg as u32));
        }

        // SP (r13)
        assert!(sys.write_register(0, 13, 0x20041000));
        assert_eq!(sys.read_register(0, 13), Some(0x20041000));

        // LR (r14)
        assert!(sys.write_register(0, 14, 0xDEADBEEF));
        assert_eq!(sys.read_register(0, 14), Some(0xDEADBEEF));

        // PC (r15)
        assert!(sys.write_register(0, 15, 0x20000100));
        assert_eq!(sys.read_register(0, 15), Some(0x20000100));

        // xPSR (r16) — write with N flag set
        assert!(sys.write_register(0, 16, 0x8000_0000));
        let xpsr = sys.read_register(0, 16).unwrap();
        assert!(xpsr & 0x8000_0000 != 0, "N flag should be set");

        // MSP (r17)
        assert!(sys.write_register(0, 17, 0x20042000));
        assert_eq!(sys.read_register(0, 17), Some(0x20042000));

        // PRIMASK (r19)
        assert!(sys.write_register(0, 19, 1));
        assert_eq!(sys.read_register(0, 19), Some(1));

        // CONTROL (r22)
        assert!(sys.write_register(0, 22, 0x02));
        assert_eq!(sys.read_register(0, 22), Some(0x02));

        // Invalid register
        assert_eq!(sys.read_register(0, 99), None);
        assert!(!sys.write_register(0, 99, 0));

        // Invalid core
        assert_eq!(sys.read_register(5, 0), None);

        // Register count
        assert_eq!(sys.register_count(), 23);
    }

    #[test]
    fn debug_read_write_memory() {
        let mut sys = Rp2040System::new();

        // Write to SRAM and read back
        let data = [0xDE, 0xAD, 0xBE, 0xEF];
        let written = sys.write_memory(0x20000000, &data);
        assert_eq!(written, 4);

        let mut buf = [0u8; 4];
        let read = sys.read_memory(0x20000000, &mut buf);
        assert_eq!(read, 4);
        assert_eq!(buf, data);

        // Read ROM (should work)
        let mut rom_buf = [0u8; 4];
        let read = sys.read_memory(0x00000000, &mut rom_buf);
        assert_eq!(read, 4);

        // Read unmapped address → 0 bytes read
        let mut bad_buf = [0u8; 4];
        let read = sys.read_memory(0xF0000000, &mut bad_buf);
        assert_eq!(read, 0);
    }

    #[test]
    fn debug_breakpoint_set_and_clear() {
        let mut sys = Rp2040System::new();

        let bp = sys.set_breakpoint(0x20000004);
        assert!(bp.is_some());
        let bp_id = bp.unwrap();

        // Duplicate breakpoint at same address fails
        assert!(sys.set_breakpoint(0x20000004).is_none());

        // Clear
        assert!(sys.clear_breakpoint(bp_id));
        // Double clear fails
        assert!(!sys.clear_breakpoint(bp_id));

        // Can set again after clear
        assert!(sys.set_breakpoint(0x20000004).is_some());

        // Unmapped address is rejected
        assert!(
            sys.set_breakpoint(0xF0000000).is_none(),
            "unmapped address should be rejected"
        );
    }

    #[test]
    fn debug_breakpoint_stops_execution() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #1; MOVS R1, #2; MOVS R2, #3; B .-2
        load_instructions(&mut sys, 0x20000000, &[0x2001, 0x2102, 0x2203, 0xE7FE]);

        // Set breakpoint at second instruction
        sys.set_breakpoint(0x20000002);

        // run_until_stop should stop at breakpoint
        let reason = sys.run_until_stop(Tick(1000));
        assert_eq!(reason, StopReason::Breakpoint(0x20000002));
        assert_eq!(sys.core0.cpu.r[0], 1, "first instruction executed");
        assert_eq!(sys.core0.cpu.r[1], 0, "second instruction NOT executed");
        assert!(sys.debug_halted[0], "core halted at breakpoint");
    }

    #[test]
    fn debug_continue_from_breakpoint() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #1; MOVS R1, #2; MOVS R2, #3; B .-2
        load_instructions(&mut sys, 0x20000000, &[0x2001, 0x2102, 0x2203, 0xE7FE]);

        // Set breakpoint at second instruction and run to hit it
        sys.set_breakpoint(0x20000002);
        let reason = sys.run_until_stop(Tick(1000));
        assert_eq!(reason, StopReason::Breakpoint(0x20000002));
        assert_eq!(sys.core0.cpu.r[1], 0, "second instr NOT executed yet");

        // Resume and continue — should NOT immediately re-trigger the same breakpoint
        sys.resume(0);
        let reason = sys.run_until_stop(Tick(1000));
        // Should reach tick limit (enters infinite B loop at 0x20000006)
        assert_eq!(reason, StopReason::HaltRequest);
        assert_eq!(
            sys.core0.cpu.r[1], 2,
            "second instruction executed after resume"
        );
        assert_eq!(sys.core0.cpu.r[2], 3, "third instruction also executed");
    }

    #[test]
    fn debug_run_until_stop_respects_tick_limit() {
        let mut sys = Rp2040System::new();
        // NOP; B .-2 (infinite NOP loop)
        load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);

        let reason = sys.run_until_stop(Tick(10));
        // run_until_stop returns HaltRequest when tick_limit reached
        assert_eq!(reason, StopReason::HaltRequest);
        assert!(sys.current_tick >= Tick(10));
    }

    #[test]
    fn debug_reset_clears_state_preserves_memory() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0x202A, 0xE7FE]);

        sys.step_one(); // execute MOVS R0, #42
        assert_eq!(sys.core0.cpu.r[0], 42);

        sys.halt(0);
        sys.set_breakpoint(0x20000000);

        sys.reset();
        assert_eq!(sys.core0.cpu.r[0], 0, "registers reset");
        assert!(!sys.debug_halted[0], "debug halt cleared");
        assert!(sys.breakpoints.is_empty(), "breakpoints cleared");
        assert_eq!(sys.current_tick, Tick::ZERO, "tick reset");

        // Memory should be preserved — firmware still in SRAM
        let mut buf = [0u8; 4];
        sys.read_memory(0x20000000, &mut buf);
        assert_eq!(
            u16::from_le_bytes([buf[0], buf[1]]),
            0x202A,
            "firmware preserved after reset"
        );
    }

    #[test]
    fn debug_core_count_and_current_tick() {
        let sys = Rp2040System::new();
        assert_eq!(sys.core_count(), 2);
        assert_eq!(DebugTarget::current_tick(&sys), Tick::ZERO);
    }

    // --- X-B0 MMIO dispatch regression tests (added before the decode
    // --- unification; these pin the per-master access policies) ---

    #[test]
    fn dma_bus_isolated_from_core_local_registers() {
        let mut sys = Rp2040System::new();
        let mut dma_bus = sys.make_dma_bus();
        // SIO CPUID (CPU-only)
        assert_eq!(dma_bus.read32(0xD000_0000), None);
        assert!(!dma_bus.write32(0xD000_0000 + 0x100, 1)); // spinlock region
        // PPB: NVIC ISER (CPU-only)
        assert_eq!(dma_bus.read32(0xE000_E100), None);
        assert!(!dma_bus.write32(0xE000_E100, 1));
        // DMA's own register block
        assert_eq!(dma_bus.read32(0x5000_0000), Some(0));
        assert!(dma_bus.write32(0x5000_0000, 0xDEAD_BEEF));
    }

    #[test]
    fn clk_peri_sys_sets_uart_frame_time() {
        let mut sys = Rp2040System::new();
        assert!(sys.make_dma_bus().write32(0x4000_8048, 1 << 11));
        sys.periph.uart0.write(0x024, 67);
        sys.periph.uart0.write(0x028, 52);
        sys.periph.uart0.write(0x02c, 3 << 5);
        let actual = sys.periph.uart0.rx_frame_ticks().unwrap();
        let expected = 10 * crate::timer::SYS_CLK_HZ / 115_200;
        assert!(actual.abs_diff(expected) <= 1, "{actual} vs {expected}");
        assert_eq!(sys.periph.uart1.sys_clk_hz(), crate::timer::SYS_CLK_HZ);
    }

    #[test]
    fn uart_clock_refreshes_on_access_after_xosc_startup() {
        for (auxsrc, expected_hz) in [(4, 12_000_000), (1, 125_000_000)] {
            let mut sys = Rp2040System::new();
            let mut bus = sys.make_dma_bus();
            assert!(bus.write32(0x4002_400c, 1));
            assert!(bus.write32(0x4002_4000, 0xfab_aa0));
            if auxsrc == 1 {
                assert!(bus.write32(0x4002_8008, 125));
                assert!(bus.write32(0x4002_800c, (6 << 16) | (2 << 12)));
                assert!(bus.write32(0x4002_8004, 0));
            }
            assert!(bus.write32(0x4000_8048, (1 << 11) | (auxsrc << 5)));
            assert!(bus.write32(0x4003_4024, 1));
            assert!(bus.write32(0x4003_402c, 3 << 5));
            assert_eq!(sys.periph.uart0.rx_frame_ticks(), Some(416));

            sys.current_tick = Tick(3_000);
            assert!(sys.make_dma_bus().read32(0x4003_4018).is_some());
            assert_eq!(
                sys.periph.uart0.rx_frame_ticks(),
                Some(10 * 16 * crate::timer::SYS_CLK_HZ / expected_hz),
                "AUXSRC={auxsrc}"
            );
        }
    }

    #[test]
    fn oscillator_pll_and_watchdog_aliases_reach_models() {
        let mut sys = Rp2040System::new();
        {
            let mut bus = sys.make_dma_bus();
            assert!(bus.write32(0x4002_400c, 1));
            assert!(bus.write32(0x4002_6000, 0xfab_aa0));
            assert!(bus.write32(0x4002_8008, 125));
            assert!(bus.write32(0x4002_800c, (3 << 16) | (4 << 12)));
            assert!(bus.write32(0x4002_b004, 0x2d));
            assert!(bus.write32(0x4005_a02c, 1));
        }
        assert_eq!(sys.periph.xosc.read(4, 0) & (1 << 31), 0);
        sys.current_tick = Tick(3_000);
        assert_ne!(sys.periph.xosc.read(4, sys.current_tick.0) & (1 << 31), 0);
        assert_eq!(sys.periph.pll_sys.output_hz(true), Some(125_000_000));
        // Running, and one cycle of clk_ref before the next tick.
        assert_eq!(sys.periph.watchdog.read(0x2c, sys.current_tick.0), 0xe01);
    }

    #[test]
    fn leniencies_reflect_used_fallbacks_and_reset_writes() {
        let mut sys = Rp2040System::new();
        assert!(sys.leniencies().is_empty());
        sys.dma.write_reg(0, 0x2000_0000, WriteKind::Normal);
        sys.dma.write_reg(4, 0x2000_0100, WriteKind::Normal);
        sys.dma.write_reg(8, 1, WriteKind::Normal);
        sys.dma.write_reg(12, 1 | (24 << 15), WriteKind::Normal);
        assert!(sys.leniencies().is_empty());
        sys.periph.uart0.write(0x030, 1);
        assert!(sys.leniencies().contains(&Leniency::UartFallbackClock));
        assert!(sys.make_dma_bus().write32(0x4000_c000, 0));
        assert!(sys.leniencies().contains(&Leniency::ResetsAccessUngated));
        assert!(sys.make_dma_bus().write32(0x4000_8048, 1 << 11));
        assert!(!sys.leniencies().contains(&Leniency::UartFallbackClock));
        sys.write_ppb(0, 0xE000_E010, 1);
        assert!(
            sys.leniencies()
                .contains(&Leniency::SysTickWithoutWatchdogTick)
        );
        sys.write_ppb(0, 0xE000_E010, 0);
        sys.write_ppb(1, 0xE000_E010, 1);
        assert!(
            sys.leniencies()
                .contains(&Leniency::SysTickWithoutWatchdogTick)
        );
        sys.periph
            .watchdog
            .write(0x2c, 0x201, WriteKind::Normal, sys.current_tick.0);
        assert!(
            !sys.leniencies()
                .contains(&Leniency::SysTickWithoutWatchdogTick)
        );
    }

    #[test]
    fn adc_set_alias_preserves_fifo_sticky_status() {
        let mut sys = Rp2040System::new();
        sys.periph.adc.write(Tick(0), 8, 1);
        sys.periph.adc.read(0xc);
        assert_ne!(sys.periph.adc.debug_read(8) & (1 << 10), 0);
        assert!(sys.make_dma_bus().write32(0x4004_e008, 1 << 3));
        assert_ne!(sys.periph.adc.debug_read(8) & (1 << 10), 0);
        assert!(sys.make_dma_bus().write32(0x4004_e008, 1 << 10));
        assert_eq!(sys.periph.adc.debug_read(8) & (1 << 10), 0);
    }

    #[test]
    fn psm_force_off_holds_core1_boot_handshake() {
        let mut sys = Rp2040System::new();
        sys.periph.psm.write(4, 1 << 16, WriteKind::Set);
        sys.periph.sio.fifo.push_rx(1, 0);
        sys.handle_fifo_event(1);
        assert!(!sys.core1.is_running());
        assert_eq!(sys.periph.sio.fifo.pop_back_rx(1), Some(0));
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        assert!(!sys.core1.is_running());
    }

    /// Debugger reads must be side-effect-free: UART DR peek must not pop
    /// the RX FIFO.
    #[test]
    fn debug_read_does_not_pop_uart_rx_fifo() {
        let mut sys = Rp2040System::new();
        sys.periph.uart0.inject_rx(0xAB);
        let _ = sys
            .debug_read_peripheral(0x4003_4000)
            .expect("UART0 DR mapped");
        // The destructive read still sees the byte — debug did not pop it.
        assert_eq!(sys.periph.uart0.read_dr() & 0xFF, 0xAB);
    }

    #[test]
    fn rom_flash_debug_read_peeks_ssi_registers_and_dr() {
        use mimop::debug::DebugTarget;

        let mut sys = Rp2040System::new();
        let mut rom = vec![0; crate::bootrom::ROM_SIZE];
        rom[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        rom[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        rom[16..20].copy_from_slice(b"Mu\x01\x03");
        sys.set_boot_mode(crate::bootrom::BootMode::RomFlash(
            crate::bootrom::BootRom::new(rom).unwrap(),
        ))
        .unwrap();
        for (offset, value) in [(0x00, 7 << 16), (0x14, 6), (0x10, 1), (0x08, 1)] {
            assert!(sysctrl::write(
                &mut sys.periph,
                &mut sys.bus,
                &mut sys.effects,
                0x1800_0000 + offset,
                value,
                WriteKind::Normal,
                0,
            ));
        }
        let debug_word = |sys: &Rp2040System, addr| {
            let mut bytes = [0; 4];
            assert_eq!(DebugTarget::read_memory(sys, addr, &mut bytes), 4);
            u32::from_le_bytes(bytes)
        };
        assert_eq!(debug_word(&sys, 0x1800_0000), 7 << 16);
        assert_eq!(debug_word(&sys, 0x1800_0008), 1);

        assert!(sysctrl::write(
            &mut sys.periph,
            &mut sys.bus,
            &mut sys.effects,
            0x1800_0060,
            0x9f,
            WriteKind::Normal,
            0,
        ));
        assert_eq!(
            sysctrl::read_timed(&mut sys.periph, &mut sys.bus, 0x1800_0024, 48),
            Some(1)
        );
        let front = debug_word(&sys, 0x1800_0060);
        assert_eq!(debug_word(&sys, 0x1800_0060), front);
        assert_eq!(debug_word(&sys, 0x1800_0024), 1);
    }

    /// Debugger reads must not pop the inter-core SIO FIFO.
    #[test]
    fn debug_read_does_not_pop_sio_fifo() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0); // Isolate the injected word from ROM's zero.
        // core1 FIFO_WR (0x054) pushes into core0's RX FIFO.
        let _ = sys.periph.sio.write(1, 0x054, 0x1234_5678);
        // Debug peek at core0 FIFO_RD (0x058) must not pop.
        let peek = sys
            .debug_read_peripheral(0xD000_0058)
            .expect("SIO FIFO_RD mapped");
        assert_eq!(peek, 0x1234_5678);
        // The real CPU read still pops the value.
        assert_eq!(sys.periph.sio.read(0, 0x058), 0x1234_5678);
    }

    // RP2040 §2.1.4. APB scratch, compare, alarm, DMA and SIO interpolator accumulator.
    #[test]
    fn narrow_bus_words() {
        let mut sys = Rp2040System::new();
        let (_cpu, nvic, _cache) = sys.core0.as_parts_mut();
        let mut bus = SystemBus {
            bus: &mut sys.bus,
            nvic,
            ipsr: [0; 2],
            core_id: 0,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            current_tick: sys.current_tick,
            profile: &mut sys.profile,
            effects: &mut sys.effects,
        };

        for base in [
            0x4005_800c,
            0x4005_000c,
            0x4005_4010,
            0x5000_0040,
            0xd000_0080,
        ] {
            bus.write8(&MasterId::Cpu0, base + 3, 0xa5).unwrap();
            assert_eq!(
                bus.read32(&MasterId::Cpu0, base).unwrap(),
                0xa5a5_a5a5,
                "{base:#x}"
            );
            bus.write16(&MasterId::Cpu0, base + 2, 0xf00d).unwrap();
            assert_eq!(
                bus.read32(&MasterId::Cpu0, base).unwrap(),
                0xf00d_f00d,
                "{base:#x}"
            );
        }
        // An implicit POP read would replace the accumulator with lane feedback.
        bus.write8(&MasterId::Cpu0, 0xd000_0095, 0).unwrap();
        assert_eq!(
            bus.read32(&MasterId::Cpu0, 0xd000_0080).unwrap(),
            0xf00d_f00d
        );
        bus.write32(&MasterId::Cpu0, 0x1800_0018, 0).unwrap();
        bus.write8(&MasterId::Cpu0, 0x1800_201b, 0xa5).unwrap();
        assert_eq!(bus.read32(&MasterId::Cpu0, 0x1800_0018).unwrap(), 0xa5);
        bus.write8(&MasterId::Cpu0, 0x1400_3001, 1).unwrap();
        assert_eq!(bus.read32(&MasterId::Cpu0, 0x1400_0000).unwrap() & 1, 0);

        assert!(bus.write8(&MasterId::Cpu0, 0xe000_e400, 1).is_err());
    }

    /// RP2040 §2.1.4. A store must leave RX untouched.
    #[test]
    fn cpu_byte_write_to_uart_dr_does_not_rmw_pop_rx() {
        let mut sys = Rp2040System::new();
        sys.periph.uart0.inject_rx(0xCD);

        // Build the CPU's SystemBus exactly like step_cpu does.
        let (_cpu, nvic, _cache) = sys.core0.as_parts_mut();
        let mut sys_bus = SystemBus {
            bus: &mut sys.bus,
            nvic,
            ipsr: [0; 2],
            core_id: 0,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            current_tick: sys.current_tick,
            profile: &mut sys.profile,
            effects: &mut sys.effects,
        };
        sys_bus
            .write8(&MasterId::Cpu0, 0x4003_4000, 0x41)
            .expect("UART0 DR byte write");
        let _ = sys_bus;

        // TX got the byte; RX was not popped by an RMW read.
        assert_eq!(sys.periph.uart0.drain_tx(), vec![0x41]);
        assert_eq!(sys.periph.uart0.read_dr() & 0xFF, 0xCD);
    }

    #[test]
    fn unmapped_peripheral_space_keeps_system_bus_errors() {
        let mut sys = Rp2040System::new();
        let (_cpu, nvic, _cache) = sys.core0.as_parts_mut();
        let mut bus = SystemBus {
            bus: &mut sys.bus,
            nvic,
            ipsr: [0; 2],
            core_id: 0,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            current_tick: sys.current_tick,
            profile: &mut sys.profile,
            effects: &mut sys.effects,
        };
        for address in [0x6000_0000, 0x6000_0001] {
            let expected = mimop::bus::BusError::Unmapped { address };
            assert_eq!(bus.read8(&MasterId::Cpu0, address), Err(expected.clone()));
            assert_eq!(bus.read16(&MasterId::Cpu0, address), Err(expected.clone()));
            assert_eq!(bus.read32(&MasterId::Cpu0, address), Err(expected.clone()));
            assert_eq!(
                bus.write8(&MasterId::Cpu0, address, 1),
                Err(expected.clone())
            );
            assert_eq!(
                bus.write16(&MasterId::Cpu0, address, 1),
                Err(expected.clone())
            );
            assert_eq!(bus.write32(&MasterId::Cpu0, address, 1), Err(expected));
        }
    }

    /// APB SET alias (offset +0x2000) must still apply atomic set semantics
    /// on peripheral registers (pinning WriteKind::from_apb_address routing).
    #[test]
    fn apb_set_alias_applies_to_uart_register() {
        let mut sys = Rp2040System::new();
        let mut dma_bus = sys.make_dma_bus();
        // UARTCR (offset 0x030): write 0 then set bit0 (UARTEN) via +0x2000.
        assert!(dma_bus.write32(0x4003_4030, 0));
        assert!(dma_bus.write32(0x4003_4030 + 0x2000, 1));
        assert_eq!(dma_bus.read32(0x4003_4030), Some(1));
    }

    /// PL022 SPI DREQ lines must be gated by SSPDMACR (TXDMAE/RXDMAE).
    /// At reset SSPDMACR=0, so even though the TX FIFO has space and (after
    /// injecting) the RX FIFO has data, neither SPI0/SPI1 TX/RX DREQ (bits
    /// 16-19) must be asserted. Setting the corresponding DMAE bit enables it.
    #[test]
    fn spi_dreq_gated_by_sspdmacr() {
        const SPI0_TX: u64 = 1 << 16;
        const SPI0_RX: u64 = 1 << 17;
        const SPI1_TX: u64 = 1 << 18;
        const SPI1_RX: u64 = 1 << 19;
        const SPI_DREQ_MASK: u64 = SPI0_TX | SPI0_RX | SPI1_TX | SPI1_RX;
        // SSPDMACR (0x24) bits: RXDMAE=bit0, TXDMAE=bit1.
        const SSPDMACR: u32 = 0x24;
        const RXDMAE: u32 = 1 << 0;
        const TXDMAE: u32 = 1 << 1;

        let mut sys = Rp2040System::new();
        // FIFO conditions are satisfied: TX FIFO empty (space available) by
        // reset; inject RX data so rx_available() is true for both SPIs.
        sys.periph.spi0.inject_rx(0xAB);
        sys.periph.spi1.inject_rx(0xCD);
        assert!(sys.periph.spi0.tx_space_available());
        assert!(sys.periph.spi0.rx_available());
        assert!(sys.periph.spi1.tx_space_available());
        assert!(sys.periph.spi1.rx_available());

        // SSPDMACR=0 (reset): no SPI DREQ may be asserted despite FIFO state.
        assert_eq!(
            sys.assemble_dreq() & SPI_DREQ_MASK,
            0,
            "SPI DREQ must be gated off when SSPDMACR=0"
        );

        // Enable only SPI0 TXDMAE + RXDMAE: SPI0 TX/RX assert, SPI1 stays off.
        sys.periph.spi0.write(SSPDMACR, TXDMAE | RXDMAE);
        assert_eq!(sys.assemble_dreq() & SPI_DREQ_MASK, 0);
        sys.periph.spi0.write(4, 2);
        sys.periph.spi1.write(4, 2);
        let dreq = sys.assemble_dreq();
        assert_eq!(dreq & SPI0_TX, SPI0_TX, "SPI0 TX DREQ should assert");
        assert_eq!(dreq & SPI0_RX, SPI0_RX, "SPI0 RX DREQ should assert");
        assert_eq!(dreq & SPI1_TX, 0, "SPI1 TX DREQ must stay gated");
        assert_eq!(dreq & SPI1_RX, 0, "SPI1 RX DREQ must stay gated");

        // Enable only SPI1 RXDMAE: SPI1 RX asserts, SPI1 TX stays off.
        sys.periph.spi1.write(SSPDMACR, RXDMAE);
        let dreq = sys.assemble_dreq();
        assert_eq!(dreq & SPI1_RX, SPI1_RX, "SPI1 RX DREQ should assert");
        assert_eq!(
            dreq & SPI1_TX,
            0,
            "SPI1 TX DREQ must stay gated without TXDMAE"
        );
    }

    // RP2040 §§2.5.3, 2.11 and 2.15. DMA sees only the clocked controller's request.
    #[test]
    fn stopped_serial_dreq() {
        let mut sys = Rp2040System::new();
        let p = &mut sys.periph;
        p.spi0.write(0x24, 2);
        p.spi0.write(4, 2);
        p.i2c1.write(0x88, 2);
        p.i2c1.write(0x6c, 1);
        for off in [0, gate::SPI0, gate::I2C1, 0] {
            p.clocks.off = off;
            assert_eq!(dreq_asserted(p, 16), off != gate::SPI0);
            assert_eq!(dreq_asserted(p, 34), off != gate::I2C1);
        }
    }

    /// I2C TX DREQ must additionally be gated by IC_ENABLE: setting TDMAE while
    /// the block is disabled must not assert TX DREQ (otherwise DMA would push
    /// IC_DATA_CMD writes that write_data_cmd() drops). Enabling the block lets
    /// the FIFO condition drive the DREQ.
    #[test]
    fn i2c_tx_dreq_gated_by_ic_enable() {
        const I2C0_TX: u64 = 1 << 32;
        const I2C0_RX: u64 = 1 << 33;
        // IC_DMA_CR (0x88) bits: RDMAE=bit0, TDMAE=bit1. IC_ENABLE (0x6c).
        const IC_DMA_CR: u32 = 0x88;
        const IC_ENABLE: u32 = 0x6c;
        const RDMAE: u32 = 1 << 0;
        const TDMAE: u32 = 1 << 1;

        let mut sys = Rp2040System::new();
        // Disabled block, but enable TX/RX DMA: empty TX FIFO has space, so
        // without the enable gate TX DREQ would assert. Inject RX too.
        sys.periph.i2c0.write(IC_DMA_CR, TDMAE | RDMAE);
        sys.periph.i2c0.inject_rx(0xAB);
        assert!(!sys.periph.i2c0.is_enabled());
        assert!(sys.periph.i2c0.tx_space_available());
        assert!(sys.periph.i2c0.rx_available());
        let dreq = sys.assemble_dreq();
        assert_eq!(
            dreq & I2C0_TX,
            0,
            "I2C0 TX DREQ must stay gated while IC_ENABLE=0"
        );
        assert_eq!(
            dreq & I2C0_RX,
            0,
            "I2C0 RX DREQ must stay gated while IC_ENABLE=0"
        );

        // Enable the block: FIFO conditions now drive both DREQ lines. (Enable
        // flushes the FIFOs, so re-inject RX after enabling.)
        sys.periph.i2c0.write(IC_ENABLE, 1);
        sys.periph.i2c0.inject_rx(0xCD);
        let dreq = sys.assemble_dreq();
        assert_eq!(
            dreq & I2C0_TX,
            I2C0_TX,
            "enabled + TDMAE + TX space -> TX DREQ"
        );
        assert_eq!(
            dreq & I2C0_RX,
            I2C0_RX,
            "enabled + RDMAE + RX data -> RX DREQ"
        );
    }

    /// settle_i2c_irqs must not pend an I2C IRQ for a disabled block: the
    /// dynamic TX_EMPTY is suppressed while IC_ENABLE=0, so a reset (disabled)
    /// I2C block produces no spurious NVIC IRQ 23/24 on the first system step.
    #[test]
    fn i2c_disabled_does_not_pend_spurious_irq() {
        let mut sys = Rp2040System::new();
        // Both blocks come up disabled at reset with INTR_MASK=0x8FF (TX_EMPTY
        // enabled) and empty FIFOs.
        assert!(!sys.periph.i2c0.is_enabled());
        assert!(!sys.periph.i2c1.is_enabled());
        sys.settle_i2c_irqs();
        assert_eq!(
            sys.core0.scs.nvic.pending() & (1 << 23),
            0,
            "disabled I2C0 must not pend NVIC IRQ 23"
        );
        assert_eq!(
            sys.core0.scs.nvic.pending() & (1 << 24),
            0,
            "disabled I2C1 must not pend NVIC IRQ 24"
        );

        // Enabling I2C0 makes TX_EMPTY visible (empty FIFO <= TX_TL) and the
        // settle propagates IRQ 23.
        sys.periph.i2c0.write(0x6c, 1); // IC_ENABLE
        assert!(sys.periph.i2c0.has_pending_interrupt());
        sys.settle_i2c_irqs();
        assert_ne!(
            sys.core0.scs.nvic.pending() & (1 << 23),
            0,
            "enabled I2C0 with TX_EMPTY must pend NVIC IRQ 23"
        );
    }
    #[test]
    fn sysinfo_tracks_selected_stepping() {
        for (step, revision, rom_byte) in [("B0", 1, 1), ("B1", 1, 2), ("B2", 2, 3)] {
            let variant = crate::errata::REGISTRY.variant(step, "QFN56").unwrap();
            let sys = Rp2040System::with_errata(ErrataConfig::new(variant)).unwrap();
            assert_eq!(
                sys.debug_read_peripheral(0x4000_0000),
                Some((revision << 28) | 0x2927)
            );
            assert_eq!(sys.debug_read_peripheral(0x4000_0004), Some(2));
            assert_eq!(sys.bus.rom().read8(0x13), Some(rom_byte));
        }
    }
}

#[cfg(test)]
mod reg_xor_exception_boundary_tests {
    use super::Rp2040System;
    use mimop::board_io::InputError;

    #[test]
    fn rejects_during_deferred_exception_entry() {
        let mut sys = Rp2040System::new();
        sys.core0.cpu.r[0] = 7;
        sys.pending_exception_entry[0] = true;
        assert!(matches!(
            sys.inject_reg_xor(0, "r0", 1),
            Err(InputError::Unsupported(_))
        ));
        assert_eq!(sys.core0.cpu.r[0], 7);
        sys.pending_exception_entry[0] = false;
        sys.inject_reg_xor(0, "r0", 1).unwrap();
        assert_eq!(sys.core0.cpu.r[0], 6);
    }
}
