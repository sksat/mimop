//! Session-local ARMv7-M debug fabric. Only CPU-visible SCS state belongs in snapshots.
use super::Stm32h743System;
use essiun_bmp::{Ap, DapTarget};
use essiun_core::{
    arm::core_debug::*,
    debug::{BreakpointId, DebugTarget, StopReason},
    time::Tick,
};

pub struct Target {
    system: Stm32h743System,
    regs: CoreDebugRegs,
    enabled: bool,
    comp: [u32; 8],
    installed: Vec<BreakpointId>,
    dfsr: u32,
}
impl Target {
    pub fn new(system: Stm32h743System) -> Self {
        Self {
            system,
            regs: CoreDebugRegs::new(),
            enabled: false,
            comp: [0; 8],
            installed: vec![],
            dfsr: 0,
        }
    }
    fn sync(&mut self) {
        // DDI0403E C1.11, rev 2. Duplicate comparators can share a single stop.
        for id in self.installed.drain(..) {
            self.system.clear_breakpoint(id);
        }
        if self.enabled {
            for c in self.comp {
                if c & 1 != 0
                    && let Some(id) = self.system.set_breakpoint(c & !1)
                {
                    self.installed.push(id)
                }
            }
        }
    }
    fn halt(&mut self, reason: u32) {
        self.system.halt(0);
        self.regs.write_dhcsr(0xa05f0003);
        self.dfsr |= reason;
    }
    fn transfer(&mut self, v: u32) {
        // ARMv7-M with FP uses seven REGSEL bits. Selector 20 packs four special registers.
        let reg = (v & 127) as u16;
        let write = matches!(self.regs.write_dcrsr(v), DcrsrAction::WriteReg { .. });
        let data = self.regs.read_dcrdr();
        let mut result = 0;
        let ids = match reg {
            20 => 19..=22,
            0..=18 | 33 | 64..=95 => reg..=reg,
            _ => return,
        };
        for (i, id) in ids.enumerate() {
            if write {
                self.system.write_register(0, id, data >> (8 * i));
            } else {
                result |= self.system.read_register(0, id).unwrap_or(0) << (8 * i);
            }
        }
        if !write {
            self.regs.set_dcrdr(result);
        }
    }
    fn word(&mut self, ap: u8, a: u32) -> Option<u32> {
        let ap = view(ap, a);
        if let Some(v) = component(ap, a) {
            return Some(v);
        }
        if ap == 2 {
            return self.system.cpu_read32(alias(a)?).ok();
        }
        Some(match a {
            DHCSR_ADDR => self
                .regs
                .read_dhcsr(DebugTarget::is_halted(&self.system, 0), false),
            DCRDR_ADDR => self.regs.read_dcrdr(),
            DEMCR_ADDR => self.regs.read_demcr() & !(1 << 24) | self.system.scs.read(a).ok()?,
            0xe000ed30 => self.dfsr,
            FP_CTRL_ADDR => 0x10000082 | self.enabled as u32,
            0xe0002004 => 0,
            FP_COMP_BASE..=0xe0002024 => self.comp[((a - FP_COMP_BASE) / 4) as usize],
            // SysTick COUNTFLAG must survive observation.
            0xe000e010..=0xe000e01c => self
                .system
                .scs
                .clone()
                .read_at(a, self.system.tick.0)
                .ok()?,
            0xe0001004 => self.system.scs.read_at(a, self.system.tick.0).ok()?,
            0xe0001000..=0xe0001fff | 0xe000e000..=0xe000efff => self.system.scs.read(a).ok()?,
            _ => self.system.cpu_read32(a).ok()?,
        })
    }
    fn store(&mut self, ap: u8, a: u32, v: u32) -> bool {
        if view(ap, a) == 2 {
            return alias(a).is_some_and(|addr| self.system.cpu_write32(addr, v).is_ok());
        }
        match a {
            DHCSR_ADDR if v >> 16 == 0xa05f => {
                let (_, step) = self.regs.write_dhcsr(v);
                if v & 3 == 3 {
                    self.system.halt(0);
                    self.dfsr |= 1;
                } else if step && v & 1 != 0 {
                    self.system.single_step(0);
                    self.halt(1)
                } else {
                    self.system.resume(0)
                }
            }
            DHCSR_ADDR => {}
            DCRSR_ADDR => self.transfer(v),
            DCRDR_ADDR => self.regs.write_dcrdr(v),
            DEMCR_ADDR => {
                self.regs.write_demcr(v);
                return self.system.scs.write_at(a, v, self.system.tick.0).is_ok();
            }
            0xe000ed30 => self.dfsr &= !v,
            0xe000ed0c if v >> 16 == 0x05fa && v & 4 != 0 => {
                if let Err(reason) = self.system.system_reset(true) {
                    self.system.halt = Some(reason);
                    return false;
                }
                let demcr = self.regs.read_demcr();
                self.system.scs.write(DEMCR_ADDR, demcr).unwrap();
                if demcr & 1 != 0 {
                    self.halt(8)
                } else {
                    self.regs.write_dhcsr(0xa05f0001);
                    self.system.resume(0)
                }
            }
            0xe000ed0c => return self.system.cpu_write32(a, v & !3).is_ok(),
            FP_CTRL_ADDR => {
                if v & 2 != 0 {
                    self.enabled = v & 1 != 0;
                    self.sync()
                }
            }
            FP_COMP_BASE..=0xe0002024 => {
                self.comp[((a - FP_COMP_BASE) / 4) as usize] = v;
                self.sync()
            }
            _ => return self.system.cpu_write32(a, v).is_ok(),
        }
        true
    }
}
// probe-rs 0.31 blackmagic/arm.rs sets apsel=0 on memory packets even
// for AP2. Mirror only debug APB pages, leaving the core ROM on AP0.
fn view(ap: u8, a: u32) -> u8 {
    match ap {
        2 => 2,
        0 if matches!(a & !4095, 0xe00e0000 | 0xe00e1000 | 0xe00e4000 | 0xe00f3000) => 2,
        _ => 0,
    }
}
fn alias(a: u32) -> Option<u32> {
    matches!(
        a,
        0xe00e1000 | 0xe00e1004 | 0xe00e1034 | 0xe00e103c | 0xe00e104c | 0xe00e1054
    )
    .then(|| 0x5c001000 + (a & 4095))
}
impl DapTarget for Target {
    const DPIDR: u32 = 0x6ba02477;
    // Synthetic TARGETID using ST's JEP106 code and DBGMCU device 0x450. Revision unverified.
    const TARGETID: u32 = 0x04500041;
    fn ap(i: u8) -> Option<Ap> {
        // D3 reuses the system view without modelling domain isolation or a separate ROM.
        let (idr, base) = match i {
            0 | 1 => (0x8477_0001, 0xe00fe003),
            2 => (0x5477_0002, 0xe00e0003),
            _ => return None,
        };
        Some(Ap { idr, base, cfg: 0 })
    }
    fn memory(&mut self, ap: u8) -> Option<&mut dyn DebugTarget> {
        (ap != 2).then_some(&mut self.system)
    }
    fn read(&mut self, i: u8, a: u32, b: &mut [u8]) -> bool {
        if self
            .memory(i)
            .is_some_and(|core| core.read_memory(a, b) == b.len())
        {
            return true;
        }
        let Some(v) = self.word(i, a & !3) else {
            return false;
        };
        let off = (a & 3) as usize;
        b.copy_from_slice(&v.to_le_bytes()[off..off + b.len()]);
        true
    }
    fn write(&mut self, i: u8, a: u32, b: &[u8]) -> bool {
        if i != 2 && self.system.peek(a, 1).is_some() {
            return self.system.write_memory(a, b) == b.len();
        }
        if let Ok(bytes) = b.try_into() {
            return self.store(i, a, u32::from_le_bytes(bytes));
        }
        false
    }
    fn reset(&mut self) {
        DebugTarget::reset(&mut self.system);
        self.halt(8)
    }
    fn poll(&mut self) -> bool {
        if DebugTarget::is_halted(&self.system, 0) {
            return false;
        }
        let limit = Tick(self.system.tick.0.saturating_add(1000));
        if matches!(self.system.run_until_stop(limit), StopReason::Breakpoint(_)) {
            self.halt(2)
        }
        !DebugTarget::is_halted(&self.system, 0)
    }
    fn warnings(&self) {
        for w in self.system.lenient_mmio_warnings() {
            eprintln!("warning: {w}")
        }
    }
}

// Class 1 ROM entries are signed page offsets with PRESENT and FORMAT set.
// Trace funnels expose discovery metadata only (probe-rs STM32H7 sequence).
fn component(ap: u8, a: u32) -> Option<u32> {
    let off = a & 4095;
    let (class, part, ty) = match (ap, a & !4095) {
        (0, 0xe00fe000) | (2, 0xe00e0000) => {
            if off < 0xf00 {
                let dest = match (ap, off) {
                    (0, 0) => 0xe000e000u32,
                    (0, 4) => 0xe0001000,
                    (0, 8) => 0xe0002000,
                    (2, 0) => 0xe00e4000,
                    (2, 4) => 0xe00f3000,
                    (_, 0..=12) => return Some(0),
                    _ => return None,
                };
                return Some(dest.wrapping_sub(a & !4095) | 3);
            }
            (1, 0x4c7, 0)
        }
        (0, 0xe000e000) => (14, 0x00c, 0),
        (0, 0xe0001000) => (14, 0x002, 0),
        (0, 0xe0002000) => (14, 0x00e, 0),
        (2, 0xe00e4000 | 0xe00f3000) => (9, 0x908, 0x12),
        _ => return None,
    };
    Some(match off {
        0xfbc | 0xfd4..=0xfdc | 0xfec => 0,
        0xfcc => ty,
        0xfd0 => 4,
        0xfe0 => part & 255,
        0xfe4 => 0xb0 | (part >> 8),
        0xfe8 => 11,
        0xff0 => 13,
        0xff4 => class << 4,
        0xff8 => 5,
        0xffc => 0xb1,
        _ => return None,
    })
}
pub fn run_bmp_server(sys: Stm32h743System, port: u16) -> Result<Stm32h743System, String> {
    essiun_bmp::run_bmp_server(Target::new(sys), port).map(|mut t| {
        t.enabled = false;
        t.sync();
        t.system
    })
}
