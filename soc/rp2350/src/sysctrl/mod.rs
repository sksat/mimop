//! APB system-control dispatcher for the RP2350 register blocks.
mod accessctrl;
mod bootram;
mod clocks;
mod glitch;
mod io_qspi;
mod otp;
mod pads;
mod pll;
mod powman;
mod psm;
mod resets;
mod rom;
mod sha256;
mod syscfg;
mod sysinfo;
mod ticks;
mod trng;

mod watchdog;
mod xosc;

use crate::leniency::{Leniency, LeniencyBits};
use crate::system::Peripherals;
use crate::timer::SYS_CLK_HZ;
use mimop::time::Tick;
use mimop_rp_common::pl011::UART_REF_CLK_HZ;
use mimop_rp_common::write_kind::WriteKind;

pub use self::{
    bootram::Bootram,
    clocks::{Clock, Clocks, FC0_DONE, FC0_FAIL, FC0_FAST, FC0_PASS, FC0_RUNNING, FC0_SLOW},
    io_qspi::IoQspi,
    pads::Pads,
    pll::Pll,
    psm::Psm,
    resets::{MASK as RESETS_MASK, Resets},
    syscfg::Syscfg,
    sysinfo::Sysinfo,
    ticks::Ticks,
    watchdog::{Watchdog, WatchdogCause},
    xosc::Xosc,
};
pub(crate) use accessctrl::Writer;
pub use bootram::BASE as BOOTRAM;
#[cfg(test)]
pub(crate) use otp::encode as otp_encode;
pub(crate) use otp::{
    Access as OtpAccess, DebugAccess, ROWS as OTP_ROWS, RomAccess as RomOtpAccess,
};
pub use rom::{PendingRomAction, RomMmio};
pub type Rosc = mimop_rp_common::rosc::Rosc<{ SYS_CLK_HZ }, true>;
/// Converts between clk_sys cycles and time.
pub(crate) type SysClock =
    mimop_rp_common::sys_clock::SysClock<{ SYS_CLK_HZ }, { clocks::ROSC_HZ }>;
pub type Usb = mimop_rp_common::usb::Link<{ SYS_CLK_HZ / 1_000_000 }>;
pub const USB_DPRAM: u32 = mimop_rp_common::usb::DPRAM.start;
pub const USB_REGS: u32 = mimop_rp_common::usb::REGS.start;
pub(crate) const RESET_USBCTRL: u32 = 1 << 28;

pub(crate) fn usb_address(addr: u32) -> bool {
    addr & !0x3fff == USB_REGS || addr & !0xfff == USB_DPRAM
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SysCtrl {
    pub rom: RomMmio,
    pub clocks: Clocks,
    pub resets: Resets,
    pub xosc: Xosc,
    pub pll_sys: Pll,
    pub pll_usb: Pll,
    pub ticks: Ticks,
    pub pads: Pads,
    pub io_qspi: IoQspi,
    pub bootram: Bootram,
    pub sysinfo: Sysinfo,
    pub busctrl: mimop_rp_common::busctrl::BusCtrl<true>,
    pub syscfg: Syscfg,
    pub watchdog: Watchdog,
    pub psm: Psm,
    pub usb: Usb,
    pub leniency: LeniencyBits,
    pub(crate) sys_clock: SysClock,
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
    Clocks,
    Resets,
    Xosc,
    Pll,
    Ticks,
    Pads,
    Bootram,
    Sysinfo,
    Syscfg,
    Psm,
    LeniencyBits
);

impl mimop::state::RestoreState for SysCtrl {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        let Self {
            rom,
            clocks,
            resets,
            xosc,
            pll_sys,
            pll_usb,
            ticks,
            pads,
            io_qspi,
            bootram,
            sysinfo,
            busctrl: _,
            syscfg,
            watchdog,
            psm,
            usb,
            leniency,
            sys_clock: _,
            uart_clock_refresh_at: _,
        } = self;
        macro_rules! check { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::validate_restored($item)?;)+ }; }
        if rom.powman.powered_down() != (xosc.power == mimop_rp_common::Dormant::PowerDown) {
            return Err(mimop::state::StateError::InvalidState(
                "POWMAN power domain".into(),
            ));
        }
        if !self.sys_clock.valid() || !ticks.valid() || !rom.rosc.valid() {
            return Err(mimop::state::StateError::InvalidState("clocks".into()));
        }
        check!(
            rom, clocks, resets, xosc, pll_sys, pll_usb, ticks, pads, io_qspi, bootram, sysinfo,
            syscfg, watchdog, psm, usb, leniency
        );
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        self.refresh_bus();
        self.clocks.rosc = self.rom.rosc.output_hz();
        let Self {
            rom,
            clocks,
            resets,
            xosc,
            pll_sys,
            pll_usb,
            ticks,
            pads,
            io_qspi,
            bootram,
            sysinfo,
            busctrl: _,
            syscfg,
            watchdog,
            psm,
            usb,
            leniency,
            sys_clock: _,
            uart_clock_refresh_at: _,
        } = self;
        macro_rules! rebuild { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::rebuild_caches($item);)+ }; }
        rebuild!(
            rom, clocks, resets, xosc, pll_sys, pll_usb, ticks, pads, io_qspi, bootram, sysinfo,
            syscfg, watchdog, psm, usb, leniency
        );
    }
}
impl SysCtrl {
    // Keep ordinary transfers independent of dormant bus monitors and power controls.
    pub(crate) fn refresh_bus(&mut self) {
        self.clocks.infra_off =
            crate::system::gate::INFRA & (self.clocks.off | self.psm.held_gates());
        self.clocks.bus_until = if self.busctrl.active() || self.clocks.infra_off != 0 {
            u64::MAX
        } else {
            self.syscfg.memory.until.max(self.clocks.apb_until())
        };
        self.clocks.refresh_cpu();
    }

    pub(crate) fn restore_apb(&mut self, apb: clocks::Apb) {
        self.clocks.apb = apb;
        self.refresh_bus();
    }

    /// An access reaches an APB slave whose own clock is stopped.
    pub(crate) fn crossing_stopped(&self, address: u32, now: u64) -> bool {
        let time = self.sys_clock.time(now);
        self.clocks
            .crossing_stopped(address, &self.pll_sys, &self.pll_usb, &self.xosc, time)
    }

    pub fn clk_peri_hz(&self, now: u64) -> Option<u64> {
        self.clocks.clk_peri_hz(
            self.sys_clock.hz(),
            &self.pll_sys,
            &self.pll_usb,
            &self.xosc,
            self.sys_clock.time(now),
        )
    }

    pub(crate) fn clk_ref_hz(&self, now: u64) -> u64 {
        self.clocks
            .frequency_hz(
                clocks::Clock::Ref,
                &self.pll_sys,
                &self.pll_usb,
                &self.xosc,
                self.sys_clock.time(now),
            )
            .unwrap_or(xosc::XOSC_HZ)
    }

    pub fn clk_adc_hz(&self, now: u64) -> Option<u64> {
        self.clocks.frequency_hz(
            clocks::Clock::Adc,
            &self.pll_sys,
            &self.pll_usb,
            &self.xosc,
            self.sys_clock.time(now),
        )
    }

    pub fn update_uart_clock(
        &mut self,
        uart0: &mut crate::uart::Uart,
        uart1: &mut crate::uart::Uart,
        now: u64,
    ) {
        let time = self.sys_clock.time(now);
        self.uart_clock_refresh_at = self.xosc.stable_at().filter(|&at| at > time);
        let hz = self.clk_peri_hz(now).unwrap_or(UART_REF_CLK_HZ);
        uart0.set_ref_clk_hz(hz);
        uart1.set_ref_clk_hz(hz);
        self.clocks.refresh_hstx(
            self.sys_clock.hz(),
            &self.pll_sys,
            &self.pll_usb,
            &self.xosc,
            time,
        );
    }
    pub(crate) fn uart_clock_refresh_due(&self, now: u64) -> bool {
        self.uart_clock_refresh_at
            .is_some_and(|at| self.sys_clock.time(now) >= at)
    }

    pub fn refresh_uart_clock_if_due(
        &mut self,
        uart0: &mut crate::uart::Uart,
        uart1: &mut crate::uart::Uart,
        now: u64,
    ) {
        if self.uart_clock_refresh_due(now) {
            self.update_uart_clock(uart0, uart1, now);
        }
    }
}

pub fn contains(addr: u32) -> bool {
    if addr == 0x4016_0000 {
        return true;
    }
    matches!(
        addr & !0xfff,
        pads::BANK0_BASE
            | pads::QSPI_BASE
            | io_qspi::BASE
            | bootram::BASE
            | sysinfo::BASE
            | 0x4006_8000
            | syscfg::BASE
            | watchdog::BASE
            | psm::BASE
            | USB_REGS
            | USB_DPRAM
            | clocks::BASE
            | resets::BASE
            | xosc::BASE
            | pll::SYS_BASE
            | pll::USB_BASE
            | ticks::BASE
    )
}
pub fn read(periph: &Peripherals, addr: u32, now: u64) -> Option<u32> {
    let s = &periph.sysctrl;
    if !contains(addr) {
        return None;
    }
    let base = addr & !0xfff;
    let off = addr & 0xfff;
    let time = s.sys_clock.time(now);
    Some(match base {
        pads::BANK0_BASE => s.pads.read_bank0(off),
        pads::QSPI_BASE => s.pads.read_qspi(off),
        io_qspi::BASE => {
            s.io_qspi
                .pins
                .read(off, periph.qspi_source(), s.rom.accessctrl.read(0x10) >> 24)
        }
        bootram::BASE => s.bootram.read(off),
        sysinfo::BASE => s.sysinfo.read(off),
        0x4016_0000 => 1,
        0x4006_8000 => s.busctrl.read(off),
        syscfg::BASE => s.syscfg.read(off),
        watchdog::BASE => s.watchdog.read(off, now),
        psm::BASE => s.psm.read(off),
        USB_REGS => s.usb.clone().read(addr, time),
        USB_DPRAM => s.usb.word(addr)?,
        clocks::BASE => s.clocks.read(off, time),
        resets::BASE => s.resets.read(off),
        xosc::BASE => s.xosc.read(off, time),
        pll::SYS_BASE => {
            if s.resets.reset & (1 << 14) != 0 {
                Pll::default().read(off, false)
            } else {
                s.pll_sys.read(off, s.xosc.stable(time))
            }
        }
        pll::USB_BASE => {
            if s.resets.reset & (1 << 15) != 0 {
                Pll::default().read(off, false)
            } else {
                s.pll_usb.read(off, s.xosc.stable(time))
            }
        }
        ticks::BASE => s.ticks.read(off, now),
        _ => unreachable!(),
    })
}
pub fn read_mut(periph: &mut Peripherals, addr: u32, now: u64) -> Option<u32> {
    if RomMmio::contains(addr) {
        if addr & !0xfff == 0x40100000 {
            let time = periph.sysctrl.sys_clock.time(now);
            periph.sysctrl.rom.powman.advance(time);
        }
        if addr & !0xfff == 0x400f_0000 {
            if (0x400f_0114..=0x400f_0128).contains(&addr) {
                periph.sysctrl.leniency.record(Leniency::DeterministicTrng);
            }
            let value = periph.sysctrl.rom.trng.read(addr & 0xfff, now);
            periph.refresh_irq_poll();
            return Some(value);
        }
        if addr & !0xfff == 0x400f8000 {
            periph.sysctrl.rom.sha.sync(now);
        }
        if addr & !0xfff == ROSC_BASE {
            let s = &mut periph.sysctrl;
            return Some(s.rom.rosc.read(addr & 0xfff, s.sys_clock.time(now)));
        }
        return Some(periph.sysctrl.rom.read(addr));
    }
    if addr & !0xfff == USB_REGS {
        periph.sample_usb_power();
        let time = periph.sysctrl.sys_clock.time(now);
        let value = periph.sysctrl.usb.read(addr, time);
        periph.schedule_usb(now);
        return Some(value);
    }
    if addr & !0xfff == bootram::BASE {
        return Some(periph.sysctrl.bootram.read_mut(addr & 0xfff));
    }
    read(periph, addr, now)
}
impl Peripherals {
    /// A source of `clk_sys` or `clk_ref` changed. Without a source the chip stops
    /// until RESUS, the source or a reset brings the clock back (§8.1.5).
    #[cold]
    pub(crate) fn refresh_sys_clock(&mut self, now: u64) {
        use mimop_rp_common::Dormant;
        let s = &mut self.sysctrl;
        let time = s.sys_clock.time(now);
        s.clocks.rosc = s.rom.rosc.output_hz();
        let (sys, reference) = s.clocks.running(&s.pll_sys, &s.pll_usb, &s.xosc, time);
        let ctrl = s.clocks.read(0x84, time);
        s.clocks
            .resus
            .watch(ctrl, time, crate::timer::SYS_CLK_HZ, sys, reference);
        // A clock that will trip RESUS has no further edge until then.
        let sys = sys.filter(|_| s.clocks.resus.due.is_none());
        if s.sys_clock.select(now, sys) {
            self.sys_clock_changed(now);
        }
        let s = &mut self.sysctrl;
        s.ticks
            .set_rates(now, s.sys_clock.hz(), reference.unwrap_or(0));
        self.sync_generators(now);
        let s = &mut self.sysctrl;
        if matches!(s.xosc.power, Dormant::Running | Dormant::ClockLost(_)) {
            s.xosc.power = if sys.is_some() {
                Dormant::Running
            } else {
                let resus = s.clocks.resus.due.unwrap_or(u64::MAX);
                let crystal = s.xosc.stable_at().filter(|&t| t > time);
                let next = resus.min(crystal.unwrap_or(u64::MAX));
                Dormant::ClockLost(s.sys_clock.tick(next))
            };
        }
        self.refresh_irq_poll();
    }

    /// The boot ROM runs, so every clock starts in its reset state.
    pub(crate) fn start_clocks_from_reset(&mut self, now: u64) {
        self.sysctrl.sys_clock.start_from_reset();
        self.sysctrl.ticks.start_from_reset(now);
        self.refresh_sys_clock(now);
    }

    pub(crate) fn fix_sys_clock(&mut self, now: u64, fixed: bool) {
        self.sysctrl.sys_clock.set_fixed(now, fixed);
        self.sys_clock_changed(now);
        self.refresh_sys_clock(now);
    }

    fn sys_clock_changed(&mut self, now: u64) {
        let s = &mut self.sysctrl;
        s.update_uart_clock(&mut self.uart0, &mut self.uart1, now);
        if let Some(qmi) = &mut self.qmi {
            qmi.set_timebase(s.sys_clock.timebase());
        }
        self.sync_spi(now);
    }

    /// Hands the tick generators to the blocks that count them (§8.5). The system passes
    /// them on to the SysTick of each core.
    pub(crate) fn sync_generators(&mut self, now: u64) {
        let s = &mut self.sysctrl;
        self.timer0
            .set_reference(Tick(now), s.ticks.generator(ticks::TIMER0));
        self.timer1
            .set_reference(Tick(now), s.ticks.generator(ticks::TIMER1));
        s.watchdog
            .set_reference(now, s.ticks.generator(ticks::WATCHDOG));
        self.sio
            .interrupts
            .set_reference(now, s.ticks.generator(ticks::RISCV));
        s.rom.schedule_systick_sync();
        self.refresh_irq_poll();
    }

    pub(crate) fn qspi_source(&self) -> mimop_rp_common::io_bank::QspiSource {
        mimop_rp_common::io_bank::QspiSource {
            out: self.sio.gpio_hi.out() >> 24,
            oe: (self.sio.gpio_hi.oe() >> 24) & if self.sysctrl.usb.as_gpio() { 255 } else { 252 },
            bootsel: self.sysctrl.rom.bootsel,
            cs_low: self.qmi.as_ref().is_some_and(|q| q.cs0_asserted()),
        }
    }
    pub(crate) fn settle_qspi(&mut self) {
        let source = self.qspi_source();
        self.sysctrl.io_qspi.pins.settle(source);
    }
    pub(crate) fn reset_qspi(&mut self, mask: u32) {
        if mask & (1 << 7) != 0 {
            self.sysctrl.io_qspi.pins.reset_io();
        }
        if mask & (1 << 10) != 0 {
            self.sysctrl.pads.reset_selected(false, true);
            let source = self.qspi_source();
            for i in 1..7 {
                self.sysctrl.io_qspi.pins.configure(
                    i * 4,
                    self.sysctrl.pads.read_qspi(i * 4),
                    source,
                );
            }
        }
    }
}
const ROSC_BASE: u32 = 0x400e_8000;

pub fn write(periph: &mut Peripherals, addr: u32, value: u32, kind: WriteKind, now: u64) -> bool {
    let accepted = write_register(periph, addr, value, kind, now);
    if matches!(
        addr & !0xfff,
        clocks::BASE
            | resets::BASE
            | psm::BASE
            | xosc::BASE
            | pll::SYS_BASE
            | pll::USB_BASE
            | ROSC_BASE
    ) {
        periph.refresh_sys_clock(now);
    }
    accepted
}

pub(crate) const ACCESSCTRL: u32 = 0x4006_0000;

pub(crate) fn write_accessctrl(
    periph: &mut Peripherals,
    by: Writer,
    addr: u32,
    value: u32,
    kind: WriteKind,
    now: u64,
) -> bool {
    if !RomMmio::contains(addr) {
        return false;
    }
    let access = &mut periph.sysctrl.rom.accessctrl;
    access.write_from(by, addr & 0xfff, value, kind);
    periph.refresh_isolation();
    periph.revoke_secure_functions(now);
    true
}

fn write_register(
    periph: &mut Peripherals,
    addr: u32,
    value: u32,
    kind: WriteKind,
    now: u64,
) -> bool {
    if addr == 0x4016_0000 {
        return true;
    }
    if addr & !0xfff == ACCESSCTRL {
        return write_accessctrl(periph, Writer::CORE0, addr, value, kind, now);
    }
    if RomMmio::contains(addr) {
        if addr & !0xfff == 0x40100000 {
            let time = periph.sysctrl.sys_clock.time(now);
            periph.sysctrl.rom.powman.advance(time);
        }
        if addr & !0xfff == 0x400f_0000 {
            let trng = &mut periph.sysctrl.rom.trng;
            trng.write(addr & 0xfff, value, kind, now);
            periph.refresh_irq_poll();
        } else if addr & !0xfff == 0x400f8000 {
            let sha = &mut periph.sysctrl.rom.sha;
            sha.sync(now);
            let off = addr & 0xfff;
            sha.write_at(now, off, kind.apply(sha.read(off), value));
        } else if addr & !0xfff == ROSC_BASE {
            let s = &mut periph.sysctrl;
            let time = s.sys_clock.time(now);
            s.rom.rosc.write(addr & 0xfff, value, kind, time);
            if s.rom.rosc.dormant() {
                s.xosc.power = mimop_rp_common::Dormant::Rosc;
            }
        } else {
            periph.sysctrl.rom.write(addr, value, kind);
            if addr & !0xfff == 0x40100000 {
                let s = &mut periph.sysctrl;
                let pulse = kind.apply(0, value);
                if value >> 16 == 0x5afe && matches!(addr & 0xfff, 4..=0x28 | 0x34..=0x40) {
                    s.leniency.record(Leniency::PowmanTiming);
                }
                if value >> 16 == 0x5afe && addr == 0x40100088 && (pulse & 0x700).count_ones() > 1 {
                    s.rom
                        .schedule_halt("POWMAN TIMER multiple tick sources requested");
                } else if value >> 16 == 0x5afe
                    && matches!(addr, 0x40100044 | 0x40100048)
                    && pulse & 256 != 0
                {
                    s.rom
                        .schedule_halt("POWMAN EXT_CTRL GPIO sequencer unsupported");
                } else if let Some(reason) = s
                    .rom
                    .powman
                    .check_sources(s.xosc.stable(s.sys_clock.time(now)), false)
                {
                    s.rom.schedule_halt(reason);
                }
                periph.refresh_irq_poll();
            }
        }
        return true;
    }
    if !contains(addr) {
        return false;
    }
    let base = addr & !0xfff;
    let off = addr & 0xfff;
    if matches!(
        base,
        pads::BANK0_BASE
            | pads::QSPI_BASE
            | io_qspi::BASE
            | bootram::BASE
            | sysinfo::BASE
            | 0x4006_8000
            | syscfg::BASE
            | watchdog::BASE
            | psm::BASE
            | USB_REGS
            | USB_DPRAM
    ) {
        let s = &mut periph.sysctrl;
        match base {
            pads::BANK0_BASE => {
                s.pads.write_bank0(off, value, kind);
                let cfg = s.pads.read_bank0(off);
                periph.configure_pad(off, cfg, now);
                return true;
            }
            pads::QSPI_BASE => {
                s.pads.write_qspi(off, value, kind);
                let cfg = s.pads.read_qspi(off);
                let source = periph.qspi_source();
                periph.sysctrl.io_qspi.pins.configure(off, cfg, source);
                return true;
            }
            io_qspi::BASE => {
                let source = periph.qspi_source();
                let (value, kind) = if off < 64 && off & 7 == 4 {
                    let word = kind.apply(periph.sysctrl.io_qspi.pins.bank.read(off), value);
                    (
                        periph.filter_function(56 + off / 8, word),
                        WriteKind::Normal,
                    )
                } else {
                    (value, kind)
                };
                periph.sysctrl.io_qspi.pins.write(off, value, kind, source);
                periph.refresh_irq_poll();
                return true;
            }
            bootram::BASE => s.bootram.write(off, value, kind),
            sysinfo::BASE => {}
            0x4006_8000 => {
                s.busctrl.write(off, value, kind);
                s.refresh_bus();
                if s.busctrl.active() || s.busctrl.read(0) != 0 {
                    s.leniency.record(crate::leniency::Leniency::BusTiming);
                }
            }
            syscfg::BASE => {
                let cfg = &mut s.syscfg;
                let old = cfg.read(16);
                cfg.write(off, value, kind);
                cfg.memory.write(old, cfg.read(16), now);
                if off == 0x14 && cfg.read(0x14) != 0 {
                    s.leniency.record(Leniency::AuxCtrl);
                }
                if cfg.read(12) & 8 != 0 {
                    s.leniency.record(Leniency::DebugPins);
                }
                s.refresh_bus();
            }
            watchdog::BASE => s.watchdog.write(off, value, kind, now),
            psm::BASE => {
                let before = s.psm.held();
                s.psm.write(off, value, kind);
                let held = s.psm.held();
                // A stage loses its state on entry. A processor boots when it leaves reset.
                let entered = held & !before & !psm::PSM_PROCESSORS;
                let released = before & !held & psm::PSM_PROCESSORS & !(1 << 24);
                if entered | released != 0 {
                    s.rom.schedule_psm_reset(entered | released);
                }
                s.refresh_bus();
            }
            USB_REGS => {
                if s.resets.reset & RESET_USBCTRL == 0 && s.usb.write(addr, value, kind).is_err() {
                    s.rom
                        .schedule_halt("unsupported: USBCTRL host transfer direction");
                }
                if s.usb.needs_warning() {
                    s.leniency.record(Leniency::UsbPhy)
                }
                if off == 0x74 {
                    if !s.usb.as_gpio() {
                        s.io_qspi.pins.bank.pads.external(0, 0)
                    }
                    periph.settle_qspi();
                }
                periph.schedule_usb(now);
                return true;
            }
            USB_DPRAM => {
                let written = s.usb.write_word(addr, value);
                periph.schedule_usb(now);
                return written;
            }
            _ => unreachable!(),
        }
        return true;
    }
    let s = &mut periph.sysctrl;
    let time = s.sys_clock.time(now);
    let mut reset_mask = 0;
    let mut start_pio = false;
    let refresh = match base {
        clocks::BASE => {
            let fc0_src = (off == 0xa0).then(|| s.clocks.fc0_source_after(value, kind));
            let fc0_hz = fc0_src.and_then(|src| {
                s.clocks
                    .fc0_source_hz(src, &s.pll_sys, &s.pll_usb, &s.xosc, time)
            });
            if fc0_src.is_some_and(|src| src != 0) && fc0_hz.is_none() {
                return false;
            }
            s.clocks.write(off, value, kind, time);
            s.refresh_bus();
            if let Some(hz) = fc0_hz {
                s.clocks.start_fc0(hz, time);
            }
            true
        }
        resets::BASE => {
            let old = s.resets.reset;
            s.resets.write(off, value, kind);
            if off == 0 {
                s.leniency.record(Leniency::ResetsAccessUngated);
            }
            s.rom.reset_peripherals(s.resets.reset & !old);
            let asserted = s.resets.reset & !old;
            reset_mask = asserted;
            if asserted & (1 << 18) != 0 {
                periph.spi0 = Default::default();
            }
            if asserted & (1 << 19) != 0 {
                periph.spi1 = Default::default();
            }
            if asserted & (3 << 18) != 0 {
                periph.apb_pads_dirty = true;
            }
            if old & !s.resets.reset & (7 << 11) != 0 {
                start_pio = true;
            }
            if s.resets.reset & !old & RESET_USBCTRL != 0 {
                s.usb.reset();
            }
            // RESETS clears every PLL register, LOCK_N included (reset value 0).
            if (old ^ s.resets.reset) & s.resets.reset & (1 << 14) != 0 {
                s.pll_sys = Pll::default();
            }
            if (old ^ s.resets.reset) & s.resets.reset & (1 << 15) != 0 {
                s.pll_usb = Pll::default();
            }
            (old ^ s.resets.reset) & ((1 << 14) | (1 << 15)) != 0
        }
        xosc::BASE => {
            s.xosc.write(off, value, kind, time);
            if let Some(reason) = s.rom.powman.check_sources(s.xosc.stable(time), false) {
                s.rom.schedule_halt(reason);
            }
            true
        }
        pll::SYS_BASE | pll::USB_BASE => {
            let reset_bit = if base == pll::SYS_BASE { 14 } else { 15 };
            if s.resets.reset & (1 << reset_bit) != 0 {
                return true;
            }
            let pll = if base == pll::SYS_BASE {
                &mut s.pll_sys
            } else {
                &mut s.pll_usb
            };
            pll.write(off, value, kind, s.xosc.stable(time));
            if pll.locked(s.xosc.stable(time)) {
                s.leniency.record(Leniency::PllInstantLock);
            }
            true
        }
        ticks::BASE => {
            s.ticks.write(off, value, kind, now);
            periph.sync_generators(now);
            return true;
        }
        _ => unreachable!(),
    };
    if refresh {
        s.update_uart_clock(&mut periph.uart0, &mut periph.uart1, now);
        periph.sync_spi(now);
    }
    if base == resets::BASE {
        periph.reset_qspi(reset_mask);
        if start_pio {
            periph.start_pio_inputs(now);
        }
        periph.refresh_spi_due();
    }
    periph.schedule_usb(now);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::Rp2350System;
    #[test]
    fn dispatch_aliases_and_pll_reset() {
        let mut sys = Rp2350System::new();
        assert!(write(
            &mut sys.periph,
            pll::SYS_BASE + 8,
            125,
            WriteKind::Normal,
            0
        ));
        assert_eq!(read(&sys.periph, pll::SYS_BASE + 8, 0), Some(0));
        assert!(write(
            &mut sys.periph,
            resets::BASE,
            1 << 14,
            WriteKind::Clr,
            0
        ));
        assert_eq!(
            read(&sys.periph, resets::BASE + 8, 0).unwrap() & (1 << 14),
            1 << 14
        );
        assert!(write(
            &mut sys.periph,
            pll::SYS_BASE + 8,
            125,
            WriteKind::Normal,
            0
        ));
        assert_eq!(read(&sys.periph, pll::SYS_BASE + 8, 0), Some(125));
        assert!(write(
            &mut sys.periph,
            resets::BASE,
            1 << 14,
            WriteKind::Set,
            0
        ));
        assert_eq!(read(&sys.periph, pll::SYS_BASE + 8, 0), Some(0));
        assert!(write(
            &mut sys.periph,
            clocks::BASE + 0x3c,
            1,
            WriteKind::Clr,
            0
        ));
        assert_eq!(read(&sys.periph, clocks::BASE + 0x44, 0), Some(1));
        assert!(!contains(0x400a_0000));
    }
    #[test]
    fn contains_matches_all_control_pages() {
        for base in [
            pads::BANK0_BASE,
            pads::QSPI_BASE,
            io_qspi::BASE,
            bootram::BASE,
            sysinfo::BASE,
            syscfg::BASE,
            watchdog::BASE,
            psm::BASE,
            USB_REGS,
            USB_DPRAM,
            clocks::BASE,
            resets::BASE,
            xosc::BASE,
            pll::SYS_BASE,
            pll::USB_BASE,
            ticks::BASE,
        ] {
            assert!(contains(base));
            assert!(contains(base + 0xfff));
        }
        assert!(!contains(0x400a_0000));
    }

    #[test]
    fn aliases_respect_ro_and_xosc_startup() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        write(p, clocks::BASE + 0x30, 2, WriteKind::Set, 0);
        assert_eq!(read(p, clocks::BASE + 0x38, 0), Some(4));
        write(p, clocks::BASE + 0x38, u32::MAX, WriteKind::Xor, 0);
        assert_eq!(read(p, clocks::BASE + 0x38, 0), Some(4));
        write(p, xosc::BASE, 0xaa0, WriteKind::Normal, 0);
        write(p, xosc::BASE + 12, 1, WriteKind::Normal, 0);
        write(p, xosc::BASE, 0x00fa_b000, WriteKind::Set, 10);
        assert_eq!(read(p, xosc::BASE + 4, 3209).unwrap() >> 31, 0);
        assert_eq!(read(p, xosc::BASE + 4, 3210).unwrap() >> 31, 1);
        write(p, ticks::BASE + 4, 12, WriteKind::Set, 0);
        write(p, ticks::BASE, 1, WriteKind::Set, 0);
        assert_eq!(read(p, ticks::BASE, 0), Some(3));
        write(p, ticks::BASE, 2, WriteKind::Clr, 0);
        assert_eq!(read(p, ticks::BASE, 0), Some(3));
    }

    #[test]
    fn bringup_register_contracts_through_dispatcher() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        let cases = [
            (0x4003_8004, 0x116, 0x1ff),
            (0x4003_80c4, 0x5a, 0x1ff),
            (0x4004_0004, 0x56, 0x1ff),
            (0x4003_0014, 0, 0x3003_f01f),
            (0x4000_0000, 0x3000_4927, 0),
            (0x4000_0004, 1, 0),
            (0x4000_0008, 2, 0),
            (0x4000_800c, 6, 0xe),
            (0x4001_800c, 0x01ff_ffff, 0),
            (0x5011_004c, 0x8000, 0xff0f_8f4e),
        ];
        for (addr, reset, mask) in cases {
            assert_eq!(read(p, addr, 0), Some(reset), "reset {addr:#x}");
            write(p, addr, u32::MAX, WriteKind::Set, 0);
            assert_eq!(read(p, addr, 0), Some(reset | mask), "set {addr:#x}");
            write(p, addr, mask, WriteKind::Xor, 0);
            assert_eq!(read(p, addr, 0), Some(reset & !mask), "xor {addr:#x}");
            write(p, addr, mask, WriteKind::Set, 0);
            write(p, addr, mask, WriteKind::Clr, 0);
            assert_eq!(read(p, addr, 0), Some(reset & !mask), "clear {addr:#x}");
        }
    }

    #[test]
    fn bootram_contract_through_dispatcher() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        let base = 0x400e_0000;
        write(p, base + 0x20, 0x1234_5678, WriteKind::Normal, 0);
        assert_eq!(read(p, base + 0x20, 0), Some(0x1234_5678));
        write(p, base + 0x800, 0x11, WriteKind::Set, 0);
        write(p, base + 0x800, 0x10, WriteKind::Clr, 0);
        write(p, base + 0x800, 0x20, WriteKind::Clr, 0);
        write(p, base + 0x800, 0x30, WriteKind::Xor, 0);
        assert_eq!(read(p, base + 0x800, 0), Some(0x31));
        write(p, base + 0x800, 0x30, WriteKind::Xor, 0);
        assert_eq!(read(p, base + 0x800, 0), Some(0x31));
        assert_eq!(read(p, base + 0x808, 0), Some(0xff));
        // BOOTLOCK_STAT is RW (Table 447, 1 = unclaimed): writes set lock
        // state directly, through the APB aliases like any RW field.
        write(p, base + 0x808, 0x0f, WriteKind::Normal, 0);
        assert_eq!(read(p, base + 0x808, 0), Some(0x0f));
        assert_eq!(read_mut(p, base + 0x828, 0), Some(0));
        write(p, base + 0x808, 0x80, WriteKind::Set, 0);
        write(p, base + 0x808, 0x01, WriteKind::Clr, 0);
        assert_eq!(read(p, base + 0x808, 0), Some(0x8e));
        write(p, base + 0x808, 0x81, WriteKind::Xor, 0);
        assert_eq!(read(p, base + 0x808, 0), Some(0x0f));
        write(p, base + 0x808, u32::MAX, WriteKind::Normal, 0);
        assert_eq!(read(p, base + 0x808, 0), Some(0xff));
        assert_eq!(read_mut(p, base + 0x80c, 0), Some(1));
        assert_eq!(read(p, base + 0x808, 0), Some(0xfe));
        assert_eq!(read(p, base + 0x80c, 0), Some(0));
        assert_eq!(read_mut(p, base + 0x80c, 0), Some(0));
        write(p, base + 0x80c, 0, WriteKind::Normal, 0);
        assert_eq!(read(p, base + 0x808, 0), Some(0xff));
    }

    #[test]
    fn watchdog_contract_through_dispatcher() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        let base = 0x400d_8000;
        assert_eq!(read(p, base, 0), Some(0x0700_0000));
        assert_eq!(p.sysctrl.watchdog.watchdog_deadline(), u64::MAX);
        // clk_ref is the ring oscillator with 11 MHz.
        write(p, ticks::BASE + 0x34, 11, WriteKind::Normal, 0);
        write(p, ticks::BASE + 0x30, 1, WriteKind::Set, 0);
        write(p, base + 4, 10, WriteKind::Normal, 0);
        assert_eq!(p.sysctrl.watchdog.watchdog_deadline(), u64::MAX);
        write(p, base, 1 << 30, WriteKind::Set, 0);
        assert_eq!(p.sysctrl.watchdog.watchdog_deadline(), 1500);
        assert_eq!(read(p, base, 750).unwrap() & 0x00ff_ffff, 5);
        write(p, base + 0xc, 0x55, WriteKind::Normal, 0);
        write(p, base + 0xc, 0xf0, WriteKind::Xor, 0);
        assert_eq!(read(p, base + 0xc, 0), Some(0xa5));
        write(p, base + 0xc, 0x10, WriteKind::Clr, 0);
        write(p, base + 0xc, 0x10, WriteKind::Set, 0);
        assert_eq!(read(p, base + 0xc, 0), Some(0xb5));
        assert_eq!(read(p, base + 8, 0), Some(0));
        write(p, ticks::BASE + 0x30, 1, WriteKind::Clr, 750);
        assert_eq!(read(p, base, 1500).unwrap() & 0x00ff_ffff, 5);
        assert_eq!(p.sysctrl.watchdog.watchdog_deadline(), u64::MAX);
        write(p, ticks::BASE + 0x30, 1, WriteKind::Set, 1500);
        assert_eq!(p.sysctrl.watchdog.watchdog_deadline(), 2250);
        write(p, base + 4, 2, WriteKind::Normal, 1500);
        assert_eq!(p.sysctrl.watchdog.watchdog_deadline(), 1800);
        write(p, base, 1 << 31, WriteKind::Set, 1500);
        assert_eq!(p.sysctrl.watchdog.watchdog_deadline(), 1500);
    }

    #[test]
    fn all_pad_resets_and_alias_masks() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        for pin in 0..48 {
            let addr = 0x4003_8004 + pin * 4;
            assert_eq!(read(p, addr, 0), Some(0x116));
            write(p, addr, 0x100, WriteKind::Clr, 0);
            write(p, addr, 0x40, WriteKind::Set, 0);
            assert_eq!(read(p, addr, 0), Some(0x56));
        }
        for off in [0xc4, 0xc8] {
            assert_eq!(read(p, 0x4003_8000 + off, 0), Some(0x5a));
        }
        for (index, reset) in [0x56, 0x56, 0x56, 0x5a, 0x5a, 0x5a].into_iter().enumerate() {
            assert_eq!(read(p, 0x4004_0004 + index as u32 * 4, 0), Some(reset));
        }
        for base in [0x4003_8000, 0x4004_0000] {
            write(p, base, 0xffff_ffff, WriteKind::Set, 0);
            assert_eq!(read(p, base, 0), Some(1));
            write(p, base, 1, WriteKind::Xor, 0);
            assert_eq!(read(p, base, 0), Some(0));
        }
    }

    #[test]
    fn io_qspi_interrupts_and_syscfg_masks() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        for (off, status) in [
            (0x10, 0x2000),
            (0x18, 0x0402_2200),
            (0x20, 0),
            (0x28, 0),
            (0x30, 0x0402_0000),
            (0x38, 0x0402_0000),
        ] {
            assert_eq!(read(p, 0x4003_0000 + off, 0), Some(status));
            assert_eq!(read(p, 0x4003_0000 + off + 4, 0), Some(0));
            write(p, 0x4003_0000 + off + 4, u32::MAX, WriteKind::Normal, 0);
            assert_eq!(read(p, 0x4003_0000 + off + 4, 0), Some(0x3003_f01f));
        }
        for off in [0x21c, 0x220, 0x228, 0x22c, 0x234, 0x238] {
            write(p, 0x4003_0000 + off, 0x55, WriteKind::Set, 0);
            write(p, 0x4003_0000 + off, 0x50, WriteKind::Xor, 0);
            assert_eq!(read(p, 0x4003_0000 + off, 0), Some(5));
            write(p, 0x4003_0000 + off, 5, WriteKind::Clr, 0);
            assert_eq!(read(p, 0x4003_0000 + off, 0), Some(0));
        }
        write(p, 0x4003_021c, 0x40, WriteKind::Set, 0);
        write(p, 0x4003_0220, 0x40, WriteKind::Set, 0);
        assert_eq!(read(p, 0x4003_0224, 0), Some(0x40));
        write(p, 0x4003_0218, u32::MAX, WriteKind::Normal, 0);
        assert_eq!(read(p, 0x4003_0218, 0), Some(0x2222_2211));
        write(p, 0x4000_8000, u32::MAX, WriteKind::Set, 0);
        assert_eq!(read(p, 0x4000_8000, 0), Some(0));
        write(p, 0x4000_8008, u32::MAX, WriteKind::Normal, 0);
        assert_eq!(read(p, 0x4000_8008, 0), Some(0xff00_ffff));
        write(p, 0x4000_8010, u32::MAX, WriteKind::Normal, 0);
        assert_eq!(read(p, 0x4000_8010, 0), Some(0x1fff));
    }

    // RP2350 §6.4 POW_DELAY and LPOSC require analogue timing.
    #[test]
    fn supply_timing_writes_report_nominal_model() {
        let mut sys = Rp2350System::new();
        write(
            &mut sys.periph,
            0x4010_0040,
            0x5afe_1022,
            WriteKind::Normal,
            0,
        );
        assert!(sys.leniencies().contains(&Leniency::PowmanTiming));
    }

    #[test]
    fn usb_phy_writes_are_not_reported_as_approximate() {
        let mut sys = Rp2350System::new();
        assert!(!sys.leniencies().contains(&Leniency::PowmanTiming));
        write(&mut sys.periph, 0x5011_0040, 1, WriteKind::Set, 0);
        write(&mut sys.periph, 0x5011_0090, 0x20, WriteKind::Set, 0);
        write(&mut sys.periph, 0x5011_0094, 0x20, WriteKind::Set, 0);
        assert_eq!(read(&sys.periph, 0x5011_0098, 0), Some(0x20));
    }

    fn stock_setup(p: &mut crate::system::Peripherals, now: u64) {
        write(p, resets::BASE, (1 << 14) | (1 << 15), WriteKind::Clr, now);
        write(p, xosc::BASE + 12, 1, WriteKind::Normal, now);
        write(p, xosc::BASE, 0xaa0, WriteKind::Normal, now);
        write(p, xosc::BASE, 0x00fa_baa0, WriteKind::Normal, now);
        let stable_at = now + 3210;
        for (base, fbdiv, p1, p2) in [(pll::SYS_BASE, 125, 5, 2), (pll::USB_BASE, 100, 5, 5)] {
            write(p, base + 8, fbdiv, WriteKind::Normal, stable_at);
            write(p, base + 4, 0, WriteKind::Normal, stable_at);
            write(
                p,
                base + 12,
                (p1 << 16) | (p2 << 12),
                WriteKind::Normal,
                stable_at,
            );
        }
        write(p, clocks::BASE + 0x30, 2, WriteKind::Normal, stable_at);
        write(p, clocks::BASE + 0x3c, 1, WriteKind::Normal, stable_at);
        write(
            p,
            clocks::BASE + 0x48,
            (1 << 11) | (1 << 5),
            WriteKind::Normal,
            stable_at,
        );
    }

    #[test]
    fn usb_phy_clock_and_batch_deadlines() {
        use crate::system::CpuCore;
        use mimop::{
            state::SaveState,
            time::Tick,
            usb::{Status, UsbHost},
        };
        for dual in [false, true] {
            let mut sys = Rp2350System::new();
            let pc = 0x2000_0000;
            sys.bus.sram_mut().load(pc, &[1, 0x34, 0xfd, 0xe7]);
            let CpuCore::Arm(cpu) = &mut sys.core0 else {
                unreachable!()
            };
            cpu.reg.set_pc(pc);
            if dual {
                sys.launch_core1(pc | 1, 0x2004_0000, pc);
            }
            stock_setup(&mut sys.periph, 0);
            sys.current_tick = Tick(4000);
            let set = |s: &mut Rp2350System, addr, value, kind| {
                assert!(write(&mut s.periph, addr, value, kind, s.current_tick.0))
            };
            set(&mut sys, USB_REGS + 0x40, 1, WriteKind::Set);
            set(&mut sys, USB_REGS + 0x4c, 1 << 16, WriteKind::Normal);
            set(&mut sys, USB_REGS + 0x90, 1 << 12, WriteKind::Normal);
            set(&mut sys, clocks::BASE + 0x60, 1 << 11, WriteKind::Normal);
            assert_eq!(sys.periph.sysctrl.usb.due, u64::MAX);
            sys.set_cable(true);
            assert_eq!(sys.periph.sysctrl.usb.due, u64::MAX);
            set(&mut sys, USB_REGS + 0x40, 4, WriteKind::Clr);
            sys.run_until(Tick(4050));
            assert_eq!(sys.status(), Status::Debounce);
            set(&mut sys, clocks::BASE + 0x60, 1 << 11, WriteKind::Clr);
            assert_eq!(sys.status(), Status::Detached);
            set(&mut sys, clocks::BASE + 0x60, 1 << 11, WriteKind::Set);
            sys.run_until(Tick(4100));
            assert_eq!(sys.periph.sysctrl.usb.due, 454050);
            sys.current_tick = Tick(454050);
            sys.settle_usb();
            let due = sys.periph.sysctrl.usb.due;
            assert_eq!(due, 15_004_050);
            let mut asleep = sys.fork().unwrap();
            asleep.periph.sysctrl.xosc.power = mimop_rp_common::Dormant::Rosc;
            asleep.run_until(Tick(454050 + due));
            assert_eq!(asleep.status(), Status::Debounce);
            assert_eq!(asleep.periph.sysctrl.usb.due, due * 2);
            assert_eq!(asleep.fork().unwrap().periph.sysctrl.usb.due, due * 2);
            // Skip the quiet part of debounce, retaining a full paired window.
            sys.current_tick = Tick(due - 4096);
            let mut reference = sys.fork().unwrap();
            for target in [due - 1, due, due + 1] {
                sys.run_until(Tick(target));
                while reference.current_tick.0 < target {
                    assert!(reference.step_one());
                }
                assert_eq!(
                    sys.status(),
                    if target < due {
                        Status::Debounce
                    } else {
                        Status::Reset
                    }
                );
                assert_eq!(sys.nvic0.is_pending(14), target >= due);
                assert_eq!(sys.nvic1.is_pending(14), dual && target >= due);
                assert!(sys.save_state().unwrap() == reference.save_state().unwrap());
            }
            assert!(sys.batched_ticks() > 0);
            if dual {
                assert!(sys.dual_quantum_ticks() > 0);
            }
        }
    }

    #[test]
    fn hazard3_usb_register_store_reaches_the_external_line() {
        use crate::system::{Arch, ArchSel, CpuCore};
        let mut sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        });
        let CpuCore::RiscV(h) = &mut sys.core0 else {
            unreachable!()
        };
        h.set_pc(0x2000_0000);
        h.set_reg(1, USB_REGS + 0x2094);
        h.set_reg(2, 32);
        // sw x2,0(x1)
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0x0020_a023u32.to_le_bytes());
        assert!(sys.step_one());
        assert_eq!(read(&sys.periph, USB_REGS + 0x98, 1), Some(32));
        let CpuCore::RiscV(h) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(h.irq_levels(), 1 << 14);
    }
    #[test]
    fn frequency_counter_replays_sdk_register_sequence() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        stock_setup(p, 0);
        let now = 4000;
        assert_eq!(read(p, clocks::BASE + 0xa4, now), Some(0));
        write(p, clocks::BASE + 0x8c, 12_000, WriteKind::Normal, now);
        write(p, clocks::BASE + 0x9c, 10, WriteKind::Normal, now);
        write(p, clocks::BASE + 0x90, 0, WriteKind::Normal, now);
        write(p, clocks::BASE + 0x94, u32::MAX, WriteKind::Normal, now);
        write(p, clocks::BASE + 0xa0, 9, WriteKind::Normal, now);
        assert_ne!(read(p, clocks::BASE + 0xa4, now).unwrap() & FC0_RUNNING, 0);
        assert_eq!(
            read(p, clocks::BASE + 0xa4, now + 153612).unwrap() & FC0_DONE,
            0
        );
        let done = read(p, clocks::BASE + 0xa4, now + 153613).unwrap();
        assert_ne!(done & FC0_DONE, 0);
        assert_ne!(done & FC0_PASS, 0);
        assert_eq!(
            read(p, clocks::BASE + 0xa8, now + 153613).unwrap() >> 5,
            150_000
        );
        write(p, clocks::BASE + 0xa0, 0, WriteKind::Normal, now + 153613);
        assert_eq!(read(p, clocks::BASE + 0xa4, now + 200_000), Some(0));
        assert!(write(p, clocks::BASE + 0xa0, 3, WriteKind::Normal, now));
    }

    #[test]
    fn generators_keep_their_rate_when_clk_sys_changes() {
        let mut sys = Rp2350System::new();
        stock_setup(&mut sys.periph, 0);
        let p = &mut sys.periph;
        assert_eq!(p.sysctrl.sys_clock.hz(), 150_000_000);
        write(p, ticks::BASE + 0x1c, 24, WriteKind::Normal, 4000);
        write(p, ticks::BASE + 0x18, 1, WriteKind::Normal, 4000);
        let start = p.timer0.read(Tick(4000), 0x28);
        write(p, clocks::BASE + 0x40, 2 << 16, WriteKind::Normal, 4300);
        assert_eq!(p.sysctrl.sys_clock.hz(), 75_000_000);
        // 2 µs pass in 300 cycles and then in 150.
        for (now, count) in [(4300, 1), (4449, 1), (4450, 2), (4600, 3)] {
            assert_eq!(p.timer0.read(Tick(now), 0x28) - start, count, "tick {now}");
        }
    }

    #[test]
    fn ticks_count_goes_on_when_clk_ref_changes() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        stock_setup(p, 0);
        write(p, ticks::BASE + 4, 12, WriteKind::Normal, 4000);
        write(p, ticks::BASE, 1, WriteKind::Normal, 4000);
        assert_eq!(read(p, ticks::BASE + 8, 4075).unwrap() & 0x1ff, 6);
        write(p, clocks::BASE + 0x34, 2 << 16, WriteKind::Normal, 4075);
        assert_eq!(read(p, ticks::BASE + 8, 4125).unwrap() & 0x1ff, 4);
    }

    #[test]
    fn ticks_writes_do_not_record_timer_without_tick() {
        let mut sys = Rp2350System::new();
        write(&mut sys.periph, ticks::BASE, 1, WriteKind::Set, 0);
        assert!(!sys.leniencies().contains(&Leniency::TimerWithoutTick));
    }

    #[test]
    fn snapshot_and_reconstruction_cover_bringup_state() {
        let mut sys = Rp2350System::new();
        write(&mut sys.periph, 0x4003_8004, 0x40, WriteKind::Set, 0);
        write(
            &mut sys.periph,
            BOOTRAM + 0x20,
            0x1234_5678,
            WriteKind::Normal,
            0,
        );
        write(
            &mut sys.periph,
            USB_DPRAM + 0x20,
            0x8765_4321,
            WriteKind::Normal,
            0,
        );
        let mut snapshots = crate::snapshot::SnapshotRecorder::new();
        snapshots.capture_with_probes(&sys, "bringup", &[BOOTRAM + 0x20, USB_DPRAM + 0x20]);
        let snapshot = snapshots.find_first("bringup").unwrap();
        assert_eq!(snapshot.sysctrl.pads.read_bank0(4), 0x156);
        assert_eq!(snapshot.probes[0].1, Some(0x1234_5678));
        assert_eq!(snapshot.probes[1].1, Some(0x8765_4321));
        let reset = Rp2350System::new();
        assert_eq!(reset.periph.sysctrl.pads.read_bank0(4), 0x116);
        assert_eq!(read(&reset.periph, BOOTRAM + 0x20, 0), Some(0));
        assert_eq!(read(&reset.periph, USB_DPRAM + 0x20, 0), Some(0));
    }
}
