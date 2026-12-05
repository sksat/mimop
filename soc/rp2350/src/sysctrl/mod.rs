//! APB system-control dispatcher for the RP2350 register blocks.
mod bootram;
mod clocks;
mod io_qspi;
mod pads;
mod pll;
mod psm;
mod reg_spec;
mod resets;
mod syscfg;
mod sysinfo;
mod ticks;
mod usb;
mod watchdog;
mod xosc;

use crate::leniency::{Leniency, LeniencyBits};
use crate::system::Peripherals;
use essiun_peripheral_ip::pl011::UART_REF_CLK_HZ;
use essiun_rp_common::write_kind::WriteKind;

pub use self::{
    bootram::Bootram, clocks::Clocks, io_qspi::IoQspi, pads::Pads, pll::Pll, psm::Psm,
    resets::Resets, syscfg::Syscfg, sysinfo::Sysinfo, ticks::Ticks, usb::Usb, watchdog::Watchdog,
    xosc::Xosc,
};
pub use bootram::BASE as BOOTRAM;
pub use usb::{DPRAM_BASE as USB_DPRAM, REGS_BASE as USB_REGS};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SysCtrl {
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
    pub syscfg: Syscfg,
    pub watchdog: Watchdog,
    pub psm: Psm,
    pub usb: Usb,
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
        pads::BANK0_BASE,
        pads::QSPI_BASE,
        io_qspi::BASE,
        bootram::BASE,
        sysinfo::BASE,
        syscfg::BASE,
        watchdog::BASE,
        psm::BASE,
        usb::REGS_BASE,
        usb::DPRAM_BASE,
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
    let base = addr & !0xfff;
    let off = addr & 0xfff;
    Some(match base {
        pads::BANK0_BASE => s.pads.read_bank0(off),
        pads::QSPI_BASE => s.pads.read_qspi(off),
        io_qspi::BASE => s.io_qspi.read(off),
        bootram::BASE => s.bootram.read(off),
        sysinfo::BASE => s.sysinfo.read(off),
        syscfg::BASE => s.syscfg.read(off),
        watchdog::BASE => s.watchdog.read(off, now),
        psm::BASE => s.psm.read(off),
        usb::REGS_BASE => s.usb.read_regs(off),
        usb::DPRAM_BASE => s.usb.read_dpram(off),
        clocks::BASE => s.clocks.read(off),
        resets::BASE => s.resets.read(off),
        xosc::BASE => s.xosc.read(off, now),
        pll::SYS_BASE => {
            if s.resets.reset & (1 << 14) != 0 {
                Pll::default().read(off, false)
            } else {
                s.pll_sys.read(off, s.xosc.stable(now))
            }
        }
        pll::USB_BASE => {
            if s.resets.reset & (1 << 15) != 0 {
                Pll::default().read(off, false)
            } else {
                s.pll_usb.read(off, s.xosc.stable(now))
            }
        }
        ticks::BASE => s.ticks.read(off),
        _ => unreachable!(),
    })
}
pub fn read_mut(periph: &mut Peripherals, addr: u32, now: u64) -> Option<u32> {
    if addr & !0xfff == bootram::BASE {
        return Some(periph.sysctrl.bootram.read_mut(addr & 0xfff));
    }
    read(periph, addr, now)
}
pub fn write(periph: &mut Peripherals, addr: u32, value: u32, kind: WriteKind, now: u64) -> bool {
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
            | syscfg::BASE
            | watchdog::BASE
            | psm::BASE
            | usb::REGS_BASE
            | usb::DPRAM_BASE
    ) {
        let s = &mut periph.sysctrl;
        match base {
            pads::BANK0_BASE => s.pads.write_bank0(off, value, kind),
            pads::QSPI_BASE => s.pads.write_qspi(off, value, kind),
            io_qspi::BASE => s.io_qspi.write(off, value, kind),
            bootram::BASE => s.bootram.write(off, value, kind),
            sysinfo::BASE => {}
            syscfg::BASE => s.syscfg.write(off, value, kind),
            watchdog::BASE => s.watchdog.write(off, value, kind, now),
            psm::BASE => s.psm.write(off, value, kind),
            usb::REGS_BASE => s.usb.write_regs(off, value, kind),
            usb::DPRAM_BASE => s.usb.write_dpram(off, value, kind),
            _ => unreachable!(),
        }
        if s.usb.enabled {
            s.leniency.record(Leniency::UsbNotModelled);
        }
        if s.psm.forced_off {
            s.leniency.record(Leniency::PsmNotModelled);
        }
        return true;
    }
    let s = &mut periph.sysctrl;
    let refresh = match base {
        clocks::BASE => {
            s.clocks.write(off, value, kind);
            if off == 0x3c || off == 0x40 {
                s.leniency.record(Leniency::FixedSysClock);
            }
            true
        }
        resets::BASE => {
            let old = s.resets.reset;
            s.resets.write(off, value, kind);
            if off == 0 {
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
            s.xosc.write(off, value, kind, now);
            if s.xosc.dormant_ignored {
                s.leniency.record(Leniency::XoscDormantIgnored);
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
            pll.write(off, value, kind);
            if pll.locked(s.xosc.stable(now)) {
                s.leniency.record(Leniency::PllInstantLock);
            }
            true
        }
        ticks::BASE => {
            let watchdog_running = s.ticks.running(4);
            s.ticks.write(off, value, kind);
            let next_watchdog_running = s.ticks.running(4);
            if watchdog_running != next_watchdog_running {
                s.watchdog
                    .set_watchdog_tick_running(next_watchdog_running, now);
            }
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

    #[test]
    fn bringup_register_contracts_through_dispatcher() {
        let mut sys = Rp2350System::new();
        let p = &mut sys.periph;
        let cases = [
            (0x4003_8004, 0x116, 0x1ff),
            (0x4003_80c4, 0x5a, 0x1ff),
            (0x4004_0004, 0x156, 0x1ff),
            (0x4003_0014, 0x1f, 0x3003_f01f),
            (0x4000_0000, 0x2000_4927, 0),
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
        for (index, reset) in [0x156, 0x156, 0x156, 0x15a, 0x15a, 0x15a]
            .into_iter()
            .enumerate()
        {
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
        for off in (0x10..0x40).step_by(8) {
            assert_eq!(read(p, 0x4003_0000 + off, 0), Some(0));
            assert_eq!(read(p, 0x4003_0000 + off + 4, 0), Some(0x1f));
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
        assert_eq!(read(p, 0x4003_0218, 0), Some(0));
        write(p, 0x4000_8000, u32::MAX, WriteKind::Set, 0);
        assert_eq!(read(p, 0x4000_8000, 0), Some(0));
        write(p, 0x4000_8008, u32::MAX, WriteKind::Normal, 0);
        assert_eq!(read(p, 0x4000_8008, 0), Some(0xff00_ffff));
        write(p, 0x4000_8010, u32::MAX, WriteKind::Normal, 0);
        assert_eq!(read(p, 0x4000_8010, 0), Some(0x1fff));
    }

    #[test]
    fn usb_psm_leniencies_follow_enable_writes() {
        let mut sys = Rp2350System::new();
        assert!(!sys.leniencies().contains(&Leniency::UsbNotModelled));
        assert!(!sys.leniencies().contains(&Leniency::PsmNotModelled));
        write(&mut sys.periph, 0x5011_0040, 1, WriteKind::Set, 0);
        write(&mut sys.periph, 0x5011_0090, 0x20, WriteKind::Set, 0);
        write(&mut sys.periph, 0x5011_0094, 0x20, WriteKind::Set, 0);
        assert_eq!(read(&sys.periph, 0x5011_0098, 0), Some(0x20));
        write(&mut sys.periph, 0x4001_8004, 1 << 20, WriteKind::Set, 0);
        assert!(sys.leniencies().contains(&Leniency::UsbNotModelled));
        assert!(sys.leniencies().contains(&Leniency::PsmNotModelled));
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
