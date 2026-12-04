//! APB system-control dispatcher for the RP2350 register blocks.
mod clocks;
mod pll;
mod resets;
mod ticks;
mod xosc;

use crate::leniency::{Leniency, LeniencyBits};
use crate::system::Peripherals;
use essiun_peripheral_ip::pl011::UART_REF_CLK_HZ;
use essiun_rp_common::write_kind::WriteKind;

pub use self::{clocks::Clocks, pll::Pll, resets::Resets, ticks::Ticks, xosc::Xosc};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SysCtrl {
    pub clocks: Clocks,
    pub resets: Resets,
    pub xosc: Xosc,
    pub pll_sys: Pll,
    pub pll_usb: Pll,
    pub ticks: Ticks,
    pub leniency: LeniencyBits,
    uart_clock_refresh_at: Option<u64>,
}
impl SysCtrl {
    pub fn clk_peri_hz(&self, now: u64) -> Option<u64> {
        self.clocks
            .clk_peri_hz(&self.pll_sys, &self.pll_usb, &self.xosc, now)
    }
    pub fn update_uart_clock(
        &mut self,
        uart0: &mut crate::uart::Uart,
        uart1: &mut crate::uart::Uart,
        now: u64,
    ) {
        self.uart_clock_refresh_at = self.xosc.stable_at().filter(|&tick| tick > now);
        let hz = self.clk_peri_hz(now).unwrap_or(UART_REF_CLK_HZ);
        uart0.set_ref_clk_hz(hz);
        uart1.set_ref_clk_hz(hz);
    }
    pub fn refresh_uart_clock_if_due(
        &mut self,
        uart0: &mut crate::uart::Uart,
        uart1: &mut crate::uart::Uart,
        now: u64,
    ) {
        if self.uart_clock_refresh_at.is_some_and(|tick| now >= tick) {
            self.update_uart_clock(uart0, uart1, now);
        }
    }
}

pub fn contains(addr: u32) -> bool {
    [
        clocks::BASE,
        resets::BASE,
        xosc::BASE,
        pll::SYS_BASE,
        pll::USB_BASE,
        ticks::BASE,
    ]
    .iter()
    .any(|base| (*base..*base + 0x1000).contains(&addr))
}
pub fn read(periph: &Peripherals, addr: u32, now: u64) -> Option<u32> {
    let s = &periph.sysctrl;
    if !contains(addr) {
        return None;
    }
    Some(match addr & !0xfff {
        clocks::BASE => s.clocks.read(addr & 0xfff),
        resets::BASE => s.resets.read(addr & 0xfff),
        xosc::BASE => s.xosc.read(addr & 0xfff, now),
        pll::SYS_BASE => {
            if s.resets.reset & (1 << 14) != 0 {
                Pll::default().read(addr & 0xfff, false)
            } else {
                s.pll_sys.read(addr & 0xfff, s.xosc.stable(now))
            }
        }
        pll::USB_BASE => {
            if s.resets.reset & (1 << 15) != 0 {
                Pll::default().read(addr & 0xfff, false)
            } else {
                s.pll_usb.read(addr & 0xfff, s.xosc.stable(now))
            }
        }
        ticks::BASE => s.ticks.read(addr & 0xfff),
        _ => unreachable!(),
    })
}
pub fn write(periph: &mut Peripherals, addr: u32, value: u32, kind: WriteKind, now: u64) -> bool {
    if !contains(addr) {
        return false;
    }
    let s = &mut periph.sysctrl;
    let offset = addr & 0xfff;
    let refresh = match addr & !0xfff {
        clocks::BASE => {
            s.clocks.write(offset, value, kind);
            if offset == 0x3c || offset == 0x40 {
                s.leniency.record(Leniency::FixedSysClock);
            }
            true
        }
        resets::BASE => {
            let old = s.resets.reset;
            s.resets.write(offset, value, kind);
            if offset == 0 {
                s.leniency.record(Leniency::ResetsAccessUngated);
            }
            if (old ^ s.resets.reset) & s.resets.reset & (1 << 14) != 0 {
                s.pll_sys = Pll::default();
            }
            if (old ^ s.resets.reset) & s.resets.reset & (1 << 15) != 0 {
                s.pll_usb = Pll::default();
            }
            (old ^ s.resets.reset) & ((1 << 14) | (1 << 15)) != 0
        }
        xosc::BASE => {
            s.xosc.write(offset, value, kind, now);
            if s.xosc.dormant_ignored {
                s.leniency.record(Leniency::XoscDormantIgnored);
            }
            true
        }
        pll::SYS_BASE | pll::USB_BASE => {
            let reset_bit = if addr & !0xfff == pll::SYS_BASE {
                14
            } else {
                15
            };
            if s.resets.reset & (1 << reset_bit) != 0 {
                return true;
            }
            let pll = if addr & !0xfff == pll::SYS_BASE {
                &mut s.pll_sys
            } else {
                &mut s.pll_usb
            };
            pll.write(offset, value, kind);
            if pll.locked(s.xosc.stable(now)) {
                s.leniency.record(Leniency::PllInstantLock);
            }
            true
        }
        ticks::BASE => {
            s.ticks.write(offset, value, kind);
            if !s.ticks.running(2) || !s.ticks.running(3) {
                s.leniency.record(Leniency::TimerWithoutTick);
            }
            false
        }
        _ => unreachable!(),
    };
    if refresh {
        s.update_uart_clock(&mut periph.uart0, &mut periph.uart1, now);
    }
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
}
