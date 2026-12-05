//! Shared decode for RP2040 system-control registers outside the IO_BANK0 path.

use super::{Leniency, Peripherals, StepEffects, WriteKind, write_psm};
use crate::clocks::Clocks;
use crate::psm::Psm;
use crate::resets::Resets;
use crate::vreg::Vreg;
use crate::watchdog::Watchdog;
use crate::xosc::Xosc;

pub(super) fn read(periph: &Peripherals, addr: u32, now: u64) -> Option<u32> {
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
        return Some(periph.clocks.read(addr & 0xfff));
    }
    if Xosc::contains(addr) {
        return Some(periph.xosc.read(addr & 0xfff, now));
    }
    let stable = periph.xosc.stable(now);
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
    effects: &mut StepEffects,
    addr: u32,
    value: u32,
    kind: WriteKind,
    now: u64,
) -> bool {
    if (0x4001_c000..0x4001_d000).contains(&addr)
        && let Some(stub) = periph.stubs.iter_mut().find(|s| s.contains(addr))
    {
        stub.write(addr, kind.apply(stub.read(addr), value));
        return true;
    }
    if Psm::contains(addr) {
        write_psm(periph, effects, addr, value, kind);
        if !periph.psm.done(15) {
            periph.leniency.record(Leniency::PsmProc0ResetIgnored);
        }
        return true;
    }
    if Resets::contains(addr) {
        periph.resets.write(addr & 0xfff, value, kind);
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
        periph.update_uart_clock(now);
        return true;
    }
    if Xosc::contains(addr) {
        periph.xosc.write(addr & 0xfff, value, kind, now);
        periph.update_uart_clock(now);
        return true;
    }
    if periph.pll_sys.contains(addr) {
        periph.pll_sys.write(addr & 0xfff, value, kind);
        periph.update_uart_clock(now);
        return true;
    }
    if periph.pll_usb.contains(addr) {
        periph.pll_usb.write(addr & 0xfff, value, kind);
        periph.update_uart_clock(now);
        return true;
    }
    if Watchdog::contains(addr) {
        periph.watchdog.write(addr & 0xfff, value, kind, now);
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
