//! RP2350 register blocks needed by pico-sdk runtime initialization.

use essiun_rp_common::write_kind::WriteKind;

pub const PADS_BANK0: u32 = 0x4003_8000;
pub const PADS_QSPI: u32 = 0x4004_0000;
pub const IO_QSPI: u32 = 0x4003_0000;
pub const BOOTRAM: u32 = 0x400e_0000;
pub const SYSINFO: u32 = 0x4000_0000;
pub const SYSCFG: u32 = 0x4000_8000;
pub const WATCHDOG: u32 = 0x400d_8000;
pub const PSM: u32 = 0x4001_8000;
pub const USB_REGS: u32 = 0x5011_0000;
pub const USB_DPRAM: u32 = 0x5010_0000;
const WATCHDOG_MASK: u32 = 0x00ff_ffff;
const TICKS_PER_US: u64 = 150;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegSpec {
    offset: u32,
    reset: u32,
    writable: u32,
}

include!("bringup_specs.rs");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bringup {
    pub pads_bank0: [u32; 51],
    pads_qspi: [u32; 7],
    io_qspi: [u32; 0x240 / 4],
    bootram: [u32; 256],
    write_once: [u32; 2],
    bootlock_claimed: u8,
    usb_regs: [u32; 0x118 / 4],
    usb_dpram: [u32; 1024],
    syscfg: [u32; 6],
    psm: [u32; 3],
    watchdog_ctrl: u32,
    watchdog_remaining: u32,
    watchdog_set_at: u64,
    watchdog_tick_running: bool,
    watchdog_scratch: [u32; 8],
    watchdog_triggered: bool,
    watchdog_deadline: u64,
    pub usb_enabled: bool,
    pub psm_forced_off: bool,
    pub input_read_lo: bool,
    pub input_read_hi: bool,
}

impl Default for Bringup {
    fn default() -> Self {
        let mut pads_bank0 = [0x116; 51];
        pads_bank0[0] = 0;
        pads_bank0[49] = 0x5a;
        pads_bank0[50] = 0x5a;
        let pads_qspi = [0, 0x156, 0x156, 0x156, 0x15a, 0x15a, 0x15a];
        let mut io_qspi = [0; 0x240 / 4];
        for spec in IO_QSPI_SPECS {
            io_qspi[(spec.offset / 4) as usize] = spec.reset;
        }
        let mut usb_regs = [0; 0x118 / 4];
        for spec in USB_SPECS {
            usb_regs[(spec.offset / 4) as usize] = spec.reset;
        }
        Self {
            pads_bank0,
            pads_qspi,
            io_qspi,
            bootram: [0; 256],
            write_once: [0; 2],
            bootlock_claimed: 0,
            usb_regs,
            usb_dpram: [0; 1024],
            syscfg: [0, 0, 0, 6, 0, 0],
            psm: [0; 3],
            watchdog_ctrl: 0x0700_0000,
            watchdog_remaining: 0,
            watchdog_set_at: 0,
            watchdog_tick_running: false,
            watchdog_scratch: [0; 8],
            watchdog_triggered: false,
            watchdog_deadline: u64::MAX,
            usb_enabled: false,
            psm_forced_off: false,
            input_read_lo: false,
            input_read_hi: false,
        }
    }
}

impl Bringup {
    pub fn contains(addr: u32) -> bool {
        [
            PADS_BANK0, PADS_QSPI, IO_QSPI, BOOTRAM, SYSINFO, SYSCFG, WATCHDOG, PSM, USB_REGS,
            USB_DPRAM,
        ]
        .iter()
        .any(|base| (*base..*base + 0x1000).contains(&addr))
    }

    fn spec_read(regs: &[u32], specs: &[RegSpec], off: u32) -> u32 {
        if specs.iter().any(|spec| spec.offset == off) {
            regs[(off / 4) as usize]
        } else {
            0
        }
    }

    fn spec_write(regs: &mut [u32], specs: &[RegSpec], off: u32, val: u32, kind: WriteKind) {
        if let Some(spec) = specs.iter().find(|spec| spec.offset == off) {
            let reg = &mut regs[(off / 4) as usize];
            *reg = (*reg & !spec.writable) | (kind.apply(*reg, val) & spec.writable);
        }
    }

    fn watchdog_time(&self, now: u64) -> u32 {
        if self.watchdog_ctrl & (1 << 30) == 0 || !self.watchdog_tick_running {
            self.watchdog_remaining
        } else {
            let elapsed = (now.saturating_sub(self.watchdog_set_at) / TICKS_PER_US)
                .min(u64::from(u32::MAX)) as u32;
            self.watchdog_remaining.saturating_sub(elapsed)
        }
    }

    fn refresh_watchdog_deadline(&mut self) {
        self.watchdog_deadline = if self.watchdog_triggered {
            self.watchdog_set_at
        } else if self.watchdog_ctrl & (1 << 30) != 0 && self.watchdog_tick_running {
            self.watchdog_set_at
                .saturating_add(u64::from(self.watchdog_remaining) * TICKS_PER_US)
        } else {
            u64::MAX
        };
    }

    #[inline]
    pub fn watchdog_deadline(&self) -> u64 {
        self.watchdog_deadline
    }

    pub fn set_watchdog_tick_running(&mut self, running: bool, now: u64) {
        self.watchdog_remaining = self.watchdog_time(now);
        self.watchdog_set_at = now;
        self.watchdog_tick_running = running;
        self.refresh_watchdog_deadline();
    }

    pub fn read(&self, addr: u32, now: u64) -> u32 {
        let base = addr & !0xfff;
        let off = addr & 0xfff;
        match base {
            PADS_BANK0 => self
                .pads_bank0
                .get((off / 4) as usize)
                .copied()
                .unwrap_or(0),
            PADS_QSPI => self.pads_qspi.get((off / 4) as usize).copied().unwrap_or(0),
            IO_QSPI => match off {
                0x224 | 0x230 | 0x23c => {
                    let enable = self.io_qspi[((off - 8) / 4) as usize];
                    let force = self.io_qspi[((off - 4) / 4) as usize];
                    (self.io_qspi[0x218 / 4] | force) & enable
                }
                _ => Self::spec_read(&self.io_qspi, IO_QSPI_SPECS, off),
            },
            BOOTRAM => match off {
                0..=0x3ff => self.bootram[(off / 4) as usize],
                0x800 | 0x804 => self.write_once[((off - 0x800) / 4) as usize],
                0x808 => u32::from(!self.bootlock_claimed),
                _ => 0,
            },
            SYSINFO => match off {
                0 => 0x2000_4927, // RP2350 A2: CHIP_ID.REVISION=2, ROM version=2.
                4 => 1,           // Pico 2 and XIAO RP2350 use QFN60 RP2350A.
                8 => 2,           // ASIC.
                0x14 => 0,        // Silicon gitref is not specified by the datasheet.
                _ => 0,
            },
            SYSCFG => self.syscfg.get((off / 4) as usize).copied().unwrap_or(0),
            WATCHDOG => match off {
                0 => self.watchdog_ctrl | self.watchdog_time(now),
                8 => 0,
                0xc..=0x28 => self.watchdog_scratch[((off - 0xc) / 4) as usize],
                _ => 0,
            },
            PSM => match off {
                0..=8 => self.psm[(off / 4) as usize],
                0xc => 0x01ff_ffff,
                _ => 0,
            },
            USB_REGS if off == 0x98 => {
                (self.usb_regs[0x8c / 4] | self.usb_regs[0x94 / 4]) & self.usb_regs[0x90 / 4]
            }
            USB_REGS => Self::spec_read(&self.usb_regs, USB_SPECS, off),
            USB_DPRAM => self.usb_dpram[(off / 4) as usize],
            _ => 0,
        }
    }

    pub fn read_mut(&mut self, addr: u32, now: u64) -> u32 {
        let off = addr & 0xfff;
        if addr & !0xfff == BOOTRAM && (0x80c..=0x828).contains(&off) && off.is_multiple_of(4) {
            let bit = 1 << ((off - 0x80c) / 4);
            if self.bootlock_claimed & bit == 0 {
                self.bootlock_claimed |= bit;
                return u32::from(bit);
            }
            return 0;
        }
        self.read(addr, now)
    }

    pub fn write(&mut self, addr: u32, val: u32, kind: WriteKind, now: u64) {
        let base = addr & !0xfff;
        let off = addr & 0xfff;
        match base {
            PADS_BANK0 if off <= 0xc8 => {
                let mask = if off == 0 { 1 } else { 0x1ff };
                let r = &mut self.pads_bank0[(off / 4) as usize];
                *r = kind.apply(*r, val) & mask;
            }
            PADS_QSPI if off <= 0x18 => {
                let mask = if off == 0 { 1 } else { 0x1ff };
                let r = &mut self.pads_qspi[(off / 4) as usize];
                *r = kind.apply(*r, val) & mask;
            }
            IO_QSPI => Self::spec_write(&mut self.io_qspi, IO_QSPI_SPECS, off, val, kind),
            BOOTRAM => match off {
                0..=0x3ff => {
                    let r = &mut self.bootram[(off / 4) as usize];
                    *r = kind.apply(*r, val);
                }
                0x800 | 0x804 => {
                    let r = &mut self.write_once[((off - 0x800) / 4) as usize];
                    *r |= kind.apply(*r, val);
                }
                0x80c..=0x828 => self.bootlock_claimed &= !(1 << ((off - 0x80c) / 4)),
                _ => {}
            },
            SYSCFG if off <= 0x14 => {
                let mask = [0, u32::MAX, 0xff00_ffff, 0xe, 0x1fff, 0xff][(off / 4) as usize];
                let r = &mut self.syscfg[(off / 4) as usize];
                *r = (*r & !mask) | (kind.apply(*r, val) & mask);
            }
            WATCHDOG => match off {
                0 => {
                    let time = self.watchdog_time(now);
                    let old = self.watchdog_ctrl;
                    let next = kind.apply(old, val);
                    self.watchdog_ctrl = next & 0x4700_0000;
                    self.watchdog_remaining = time;
                    self.watchdog_set_at = now;
                    self.watchdog_triggered |= next & (1 << 31) != 0;
                    self.refresh_watchdog_deadline();
                }
                4 => {
                    self.watchdog_remaining = val & WATCHDOG_MASK;
                    self.watchdog_set_at = now;
                    self.refresh_watchdog_deadline();
                }
                0xc..=0x28 => {
                    let r = &mut self.watchdog_scratch[((off - 0xc) / 4) as usize];
                    *r = kind.apply(*r, val);
                }
                _ => {}
            },
            PSM if off <= 8 => {
                let r = &mut self.psm[(off / 4) as usize];
                *r = kind.apply(*r, val) & 0x01ff_ffff;
                if off == 4 && *r != 0 {
                    self.psm_forced_off = true;
                }
            }
            USB_REGS => {
                Self::spec_write(&mut self.usb_regs, USB_SPECS, off, val, kind);
                self.usb_enabled |= self.usb_regs[0x40 / 4] & 1 != 0;
            }
            USB_DPRAM => {
                let r = &mut self.usb_dpram[(off / 4) as usize];
                *r = kind.apply(*r, val);
            }
            _ => {}
        }
    }
}
