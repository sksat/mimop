//! Shared decode for RP2040 system-control registers outside the IO_BANK0 path.

use super::{Leniency, Peripherals, StepEffects, WriteKind, write_psm};
use crate::bus::ArbitratedBus;
use crate::clocks::{Clocks, Rosc};
use crate::psm::Psm;
use crate::resets::Resets;
use crate::syscfg::Syscfg;
use crate::tbman::Tbman;
use crate::vreg::Vreg;
use crate::watchdog::Watchdog;
use crate::xosc::Xosc;
use mimop_rp_common::dw_apb_ssi::XipReadiness;

impl Peripherals {
    pub(super) fn direct_adc_pads(&mut self, errata: crate::errata::ErrataSet) {
        if errata.has(crate::errata::RP2040_E6) {
            return;
        }
        let pads = self
            .stubs
            .iter_mut()
            .find(|s| s.contains(0x4001_c000))
            .expect("PADS_BANK0");
        for pin in 26..30 {
            let addr = 0x4001_c004 + 4 * pin;
            let cfg = pads.read(addr) & !64;
            pads.write(addr, cfg);
            self.io_bank0.pads.configure(pin, cfg, 0, 0, 0);
        }
    }
}
fn flash_register(periph: &Peripherals, addr: u32) -> bool {
    (crate::qspi::Qspi::contains(addr)
        && (periph.rom_flash || !(0x1400_0020..0x1400_4000).contains(&addr)))
        || (0x4003_0000..0x4003_0028).contains(&addr)
        || Syscfg::contains(addr)
        || Tbman::contains(addr)
}

#[cold]
#[inline(never)]
fn read_gated_flash(periph: &mut Peripherals, bus: &mut ArbitratedBus, addr: u32) -> Option<u32> {
    if periph.rom_flash && periph.qspi.readiness() != XipReadiness::Ready {
        return None;
    }
    let offset = (addr & 0xffffff) % bus.flash().size() as u32;
    if periph.qspi.exact() {
        bus.mark_xip_line(addr);
        return periph
            .qspi
            .exact_word(addr >> 24, offset, bus.flash().as_slice());
    }
    if addr >> 24 <= 0x11
        && let Some(word) = periph.qspi.cached_word(offset)
    {
        return Some(word);
    }
    if periph.qspi.fault().is_some() {
        return None;
    }
    if addr >> 24 == 0x12 && periph.qspi.needs_lookup() {
        periph.qspi.invalidate(0x10000000 + offset);
        bus.mark_xip_line(addr);
        bus.set_xip_gate(!periph.qspi.needs_lookup());
    }
    bus.flash().read32(0x10000000 + offset)
}

pub(super) fn read_timed(
    periph: &mut Peripherals,
    bus: &mut ArbitratedBus,
    addr: u32,
    now: u64,
) -> Option<u32> {
    if periph.qspi.finish_flush(now) {
        bus.set_xip_gate(
            !periph.qspi.needs_lookup()
                && (!periph.rom_flash || periph.qspi.readiness() == XipReadiness::Ready),
        );
    }
    if matches!(addr, 0x1400000c | 0x14000010) {
        return Some(periph.qspi.counter(addr & 0xff));
    }
    if addr == 0x14000008 {
        return Some(periph.qspi.status(now));
    }
    if addr >> 24 == 0x15 {
        return Some(u32::from_le_bytes(
            periph.qspi.ram_word(addr)?.try_into().ok()?,
        ));
    }
    if (0x10..=0x13).contains(&(addr >> 24)) {
        return read_gated_flash(periph, bus, addr);
    }
    if let Some(v) = periph.qspi.stream.read(addr, bus.flash()) {
        return Some(v);
    }
    if flash_register(periph, addr) {
        let ssi = (0x1800_0000..0x1800_1000).contains(&addr);
        let before = periph.qspi.flash.modification_generation();
        let value = if ssi {
            periph.qspi.read(
                addr,
                now,
                periph.sys_clock.time(now),
                bus.flash_storage_mut().as_mut_slice(),
                periph.bootsel,
            )
        } else if addr & !0xfff == 0x4003_0000 {
            periph.busctrl.read(addr & 0xfff)
        } else if Syscfg::contains(addr) {
            periph.syscfg.read(addr)
        } else if Tbman::contains(addr) {
            periph.tbman.read(addr)
        } else {
            periph.qspi.peek(addr, periph.bootsel)
        };
        if periph.qspi.flash.modification_generation() != before {
            bus.mark_flash_modified();
        }
        periph.sync_qspi();
        if periph.rom_flash {
            bus.set_xip_gate(
                periph.qspi.readiness() == XipReadiness::Ready && !periph.qspi.needs_lookup(),
            );
        }
        return Some(value);
    }
    if super::usb::REGS.contains(&addr) {
        periph.sample_usb_power();
        let time = periph.sys_clock.time(now);
        return Some(periph.usb.read(addr, time));
    }
    match addr {
        0x4002_401c | 0x4006_0020 if periph.warn_count => {
            periph.leniency.record(Leniency::UnreliableCount)
        }
        0x4006_0018 if periph.warn_badwrite => periph.leniency.record(Leniency::UnreliableBadwrite),
        _ => {}
    }
    if Rosc::contains(addr) {
        let time = periph.sys_clock.time(now);
        return Some(periph.rosc.read(addr & 0xfff, time));
    }
    read(periph, addr, now)
}

pub(super) fn read(periph: &Peripherals, addr: u32, now: u64) -> Option<u32> {
    if Rosc::contains(addr) {
        let time = periph.sys_clock.time(now);
        return Some(periph.rosc.peek(addr & 0xfff, time));
    }
    if addr == 0x14000008 {
        return Some(periph.qspi.status(now));
    }
    if let Some(v) = periph.qspi.stream.peek(addr) {
        return Some(v);
    }
    if flash_register(periph, addr) {
        return Some(if addr & !0xfff == 0x4003_0000 {
            periph.busctrl.read(addr & 0xfff)
        } else if Syscfg::contains(addr) {
            periph.syscfg.read(addr)
        } else if Tbman::contains(addr) {
            periph.tbman.read(addr)
        } else {
            periph.qspi.peek(addr, periph.bootsel)
        });
    }
    if super::usb::DPRAM.contains(&addr) {
        return periph.usb.word(addr);
    }
    if super::usb::REGS.contains(&addr) {
        return Some(periph.usb.clone().read(addr, periph.sys_clock.time(now)));
    }
    if (0x4000_0000..0x4000_1000).contains(&addr) {
        return Some(match addr & 0xfff {
            // RP2040 SYSINFO CHIP_ID table: PART=2 and PLATFORM=ASIC; pico-sdk platform.c includes the JEP-106 stop bit (manufacturer 0x927).
            0 => ((periph.sysinfo_variant.chip_revision() as u32) << 28) | 0x2927,
            4 => 2,
            _ => 0,
        });
    }
    if (0x4001_c000..0x4001_d000).contains(&addr) {
        return periph
            .stubs
            .iter()
            .find(|s| s.contains(addr))
            .map(|s| s.read(addr));
    }
    if Psm::contains(addr) {
        return Some(periph.psm.read(addr & 0xfff));
    }
    if Resets::contains(addr) {
        return Some(periph.resets.read(addr & 0xfff));
    }
    if Vreg::contains(addr) {
        return Some(periph.vreg.read(addr & 0xfff));
    }
    if Clocks::contains(addr) {
        let time = periph.sys_clock.time(now);
        return Some(periph.clocks.read_at(addr & 0xfff, time));
    }
    if Xosc::contains(addr) {
        let time = periph.sys_clock.time(now);
        return Some(periph.xosc.read(addr & 0xfff, time));
    }
    let stable = periph.xosc.stable(periph.sys_clock.time(now));
    if periph.pll_sys.contains(addr) {
        return Some(periph.pll_sys.read(addr & 0xfff, stable));
    }
    if periph.pll_usb.contains(addr) {
        return Some(periph.pll_usb.read(addr & 0xfff, stable));
    }
    if Watchdog::contains(addr) {
        return Some(periph.watchdog.read(addr & 0xfff, now));
    }
    periph
        .stubs
        .iter()
        .find(|s| s.contains(addr))
        .map(|s| s.read(addr))
}

pub(super) fn write(
    periph: &mut Peripherals,
    bus: &mut ArbitratedBus,
    effects: &mut StepEffects,
    addr: u32,
    value: u32,
    kind: WriteKind,
    now: u64,
) -> bool {
    let accepted = write_register(periph, bus, effects, addr, value, kind, now);
    // CLOCKS, RESETS, PSM, XOSC, both PLLs and ROSC.
    if matches!(
        addr & !0xfff,
        0x4000_8000
            | 0x4000_c000
            | 0x4001_0000
            | 0x4002_4000
            | 0x4002_8000
            | 0x4002_c000
            | 0x4006_0000
    ) {
        periph.refresh_sys_clock(now);
        effects.cpu_flags |= super::CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
        effects.batch_break |= periph.xosc.power != mimop_rp_common::Dormant::Running;
    }
    accepted
}

fn write_register(
    periph: &mut Peripherals,
    bus: &mut ArbitratedBus,
    effects: &mut StepEffects,
    addr: u32,
    value: u32,
    kind: WriteKind,
    now: u64,
) -> bool {
    if Rosc::contains(addr) {
        let time = periph.sys_clock.time(now);
        periph.rosc.write(addr & 0xfff, value, kind, time);
        if periph.rosc.dormant() {
            periph.xosc.power = mimop_rp_common::Dormant::Rosc;
            effects.batch_break = true;
        }
        return true;
    }
    if (0x10..=0x13).contains(&(addr >> 24)) {
        let stale = periph.qspi.needs_lookup();
        let accepted = periph.qspi.invalidate(addr);
        if stale && accepted {
            bus.mark_xip_line(addr);
            bus.set_xip_gate(
                (!periph.rom_flash || periph.qspi.readiness() == XipReadiness::Ready)
                    && !periph.qspi.needs_lookup(),
            );
        }
        return accepted;
    }
    if addr >> 24 == 0x15 {
        let Some(word) = periph.qspi.ram_word(addr) else {
            return false;
        };
        word.copy_from_slice(&value.to_le_bytes());
        periph.qspi.ram_written(now);
        return true;
    }
    if periph.qspi.stream.write(addr, value, bus.flash()) {
        return true;
    }
    if flash_register(periph, addr) {
        let stale = periph.qspi.needs_lookup();
        let needs_storage = (0x1800_0000..0x1800_1000).contains(&addr)
            || addr & !0x3fff == 0x4001_8000 && addr & 0xfff == 0xc;
        let before = periph.qspi.flash.modification_generation();
        if addr & !0xfff == 0x4003_0000 {
            periph.busctrl.write(addr & 0xfff, value, kind);
            periph.refresh_bus();
            if periph.busctrl.active() || periph.busctrl.read(0) != 0 {
                periph.leniency.record(Leniency::BusTiming);
            }
            effects.batch_break = true;
        } else if Syscfg::contains(addr) {
            let cfg = &mut periph.syscfg;
            let old = cfg.read(24);
            cfg.write(addr, value, kind);
            cfg.memory.write(old, cfg.read(24), now);
            if cfg.read(20) & 0x88 != 0 || cfg.read(8) != 0x10000000 {
                periph.leniency.record(Leniency::DebugPins);
            }
            periph.refresh_bus();
            effects.batch_break = true;
        } else if Tbman::contains(addr) {
            // PLATFORM is read-only.
        } else if needs_storage {
            periph.qspi.write(
                addr,
                value,
                kind,
                now,
                periph.sys_clock.time(now),
                bus.flash_storage_mut().as_mut_slice(),
            );
        } else {
            let time = periph.sys_clock.time(now);
            periph.qspi.write(addr, value, kind, now, time, &mut []);
        }
        if periph.qspi.flash.modification_generation() != before {
            bus.mark_flash_modified();
        }
        periph.sync_qspi();
        effects.cpu_flags |= super::CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
        // A flush also invalidates instructions decoded while the flash was parked.
        if stale != periph.qspi.needs_lookup()
            || (addr & !0x3000 == 0x14000004 && kind.apply(0, value) & 1 != 0)
        {
            bus.mark_all_stale();
        }
        if periph.rom_flash || stale || periph.qspi.needs_lookup() {
            bus.set_xip_gate(
                (!periph.rom_flash || periph.qspi.readiness() == XipReadiness::Ready)
                    && !periph.qspi.needs_lookup(),
            );
        }
        effects.batch_break = true;
        return true;
    }
    if (0x4001_c000..0x4001_d000).contains(&addr)
        && let Some(stub) = periph.stubs.iter_mut().find(|s| s.contains(addr))
    {
        let mut cfg = kind.apply(stub.read(addr), value);
        if (0x4001_c004..=0x4001_c078).contains(&addr) {
            cfg &= 0xff;
            periph
                .io_bank0
                .pads
                .configure((addr - 0x4001_c004) / 4, cfg, 0, 0, 0);
            effects.gpio_dirty = true;
            effects.cpu_flags |= super::CPU_EFFECT_PAD_WRITE;
            effects.batch_break = true;
        }
        stub.write(addr, cfg);
        if effects.gpio_dirty {
            periph.sample_modem(now);
        }
        return true;
    }
    if super::usb::REGS.contains(&addr) || super::usb::DPRAM.contains(&addr) {
        return periph.write_usb(addr, value, kind, now, effects);
    }
    if Psm::contains(addr) {
        write_psm(periph, effects, addr, value, kind);
        return true;
    }
    if Resets::contains(addr) {
        let before = periph.resets.read(0);
        periph.resets.write(addr & 0xfff, value, kind);
        let asserted = periph.resets.read(0) & !before;
        if asserted & (1 << 16) != 0 {
            periph.spi0 = Default::default();
            periph.refresh_spi_due();
            effects.gpio_dirty = true;
        }
        if asserted & (1 << 17) != 0 {
            periph.spi1 = Default::default();
            periph.refresh_spi_due();
            effects.gpio_dirty = true;
        }
        if asserted & (1 << 12) != 0 {
            periph.pll_sys = crate::pll::Pll::new(0x4002_8000);
        }
        if asserted & (1 << 13) != 0 {
            periph.pll_usb = crate::pll::Pll::new(0x4002_c000);
        }
        if asserted & super::usb::RESET_USBCTRL != 0 {
            periph.reset_usb(now);
        } else {
            periph.schedule_usb(now);
        }
        effects.batch_break = true;
        if asserted & (1 << 6) != 0 {
            periph
                .qspi
                .reset_io(now, bus.flash_storage_mut().as_mut_slice());
        }
        if asserted & (1 << 8) != 0 {
            super::Rp2040System::reset_bank0_pads(periph);
            effects.gpio_dirty = true;
            effects.cpu_flags |= super::CPU_EFFECT_PAD_WRITE;
        }
        if asserted & (1 << 9) != 0 {
            periph.qspi.reset_pads();
        }
        if asserted & 2 != 0 {
            periph.busctrl = Default::default();
        }
        if asserted & (1 << 18) != 0 {
            periph.syscfg.reset();
            effects.cpu_flags |= super::CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
        }
        periph.refresh_bus();
        if asserted & ((1 << 6) | (1 << 9)) != 0 {
            periph.sync_qspi();
            effects.cpu_flags |= super::CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
        }
        if periph.rom_flash && asserted & ((1 << 6) | (1 << 9) | (1 << 18)) != 0 {
            bus.set_xip_gate(
                periph.qspi.readiness() == XipReadiness::Ready && !periph.qspi.needs_lookup(),
            );
        }
        if addr & 0xfff == 0 {
            periph.leniency.record(Leniency::ResetsAccessUngated);
        }
        return true;
    }
    if Vreg::contains(addr) {
        periph.vreg.write(addr & 0xfff, value, kind);
        return true;
    }
    if Clocks::contains(addr) {
        periph.clocks.write(addr & 0xfff, value, kind);
        periph.refresh_gates(now);
        effects.cpu_flags |= super::CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
        if addr & 0xfff == 0x94 {
            let c = &mut periph.clocks;
            let src = c.read(0x94);
            let now = periph.sys_clock.time(now);
            let hz = c.source_hz(src, &periph.pll_sys, &periph.pll_usb, &periph.xosc, now);
            if src != 0 && (hz.is_none() || c.read(0x80) == 0) {
                periph.leniency.record(Leniency::FrequencyCounter);
            }
            c.start_count(now, hz);
        }
        if matches!(addr & 0xfff, 0x6c | 0x70) {
            effects.sync_rtc(periph, mimop::time::Tick(now));
            periph.refresh_rtc(now);
        }
        periph.update_uart_clock(now);
        periph.schedule_usb(now);
        effects.batch_break = true;
        return true;
    }
    if Xosc::contains(addr) {
        let time = periph.sys_clock.time(now);
        periph.xosc.write(addr & 0xfff, value, kind, time);
        if matches!(addr & 0xfff, 0 | 12) && periph.clocks.read(0x6c) != 0 {
            periph.refresh_rtc(now);
        }
        periph.update_uart_clock(now);
        periph.schedule_usb(now);
        effects.batch_break = true;
        return true;
    }
    if periph.pll_sys.contains(addr) {
        periph.pll_sys.write(addr & 0xfff, value, kind);
        if periph.clocks.read(0x6c) != 0 {
            periph.refresh_rtc(now);
        }
        periph.update_uart_clock(now);
        periph.schedule_usb(now);
        effects.batch_break = true;
        return true;
    }
    if periph.pll_usb.contains(addr) {
        periph.pll_usb.write(addr & 0xfff, value, kind);
        if periph.clocks.read(0x6c) != 0 {
            periph.refresh_rtc(now);
        }
        periph.update_uart_clock(now);
        periph.schedule_usb(now);
        effects.batch_break = true;
        return true;
    }
    if Watchdog::contains(addr) {
        periph.watchdog.write(addr & 0xfff, value, kind, now);
        if addr & 0xfff == 0x2c {
            periph.sync_tick_generator(now);
            effects.cpu_flags |= super::CPU_EFFECT_SYSTEM_DEADLINE_DIRTY;
            effects.batch_break = true;
        }
        return true;
    }
    for stub in &mut periph.stubs {
        if stub.contains(addr) {
            if kind == WriteKind::Normal {
                stub.write(addr, value);
            } else {
                stub.write(addr, kind.apply(stub.read(addr), value));
            }
            return true;
        }
    }
    false
}

#[cfg(test)]
mod oscillator_tests {
    use super::*;
    use crate::{errata::*, system::Rp2040System};

    // B.2.1 and B.2.2 give no erroneous value. Tables 264 and 274 define COUNT.
    #[test]
    fn unreliable_oscillator_reads() {
        for revision in REGISTRY.revisions {
            for affected in [true, false] {
                let mut c = ErrataConfig::new(REGISTRY.variant(revision, "QFN56").unwrap());
                if !affected {
                    for id in ["RP2040-E7", "RP2040-E10"] {
                        c = c.with_override(id, Override::ForceOff);
                    }
                }
                let mut s = Rp2040System::with_errata(c).unwrap();
                s.periph.xosc.write(0, 0xfab_aa0, WriteKind::Normal, 0);
                s.periph.xosc.write(0x1c, 24, WriteKind::Normal, 1000000);
                assert_eq!(
                    read_timed(&mut s.periph, &mut s.bus, 0x4002401c, 1000125),
                    Some(12)
                );
                let mut s = s.fork().unwrap();
                assert_eq!(
                    read_timed(&mut s.periph, &mut s.bus, 0x4002401c, 1000250),
                    Some(0)
                );
                for address in [0x40060018, 0x40060020] {
                    read_timed(&mut s.periph, &mut s.bus, address, 1000250);
                }
                assert_eq!(s.periph.leniency.has(Leniency::UnreliableCount), affected);
                assert_eq!(
                    s.periph.leniency.has(Leniency::UnreliableBadwrite),
                    affected
                );
            }
        }
    }
}
