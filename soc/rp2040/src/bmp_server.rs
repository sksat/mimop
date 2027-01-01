mod fabric;
#[cfg(test)]
mod tests;
use mimop::arm::core_debug::{self, DcrsrAction};
use mimop::debug::DebugTarget;

use crate::core_debug::Rp2040FpbUnit;
use crate::system::Rp2040System;
/// RP2040 ARM DAP identifiers (same as probe_adapter.rs).
const DP_DPIDR: u32 = 0x2BA0_1477;
/// RP2040 TARGETID: designer=ARM(0x23B), part=0x1002, revision=0x0
const DP_TARGETID: u32 = 0x0100_2927;
const MEM_AP_IDR: u32 = 0x0477_0001;
const MEM_AP_BASE: u32 = 1;
const MEM_AP_CFG: u32 = 0;

use mimop_cortex_m::debug::{Ap, DapTarget, DebugExecution};
pub struct Target {
    core1_fpb: Rp2040FpbUnit,
    limit: u64,
    sys: Rp2040System,
    running: bool,
    dfsr: [u32; 2],
    selected: usize,
}
impl Target {
    pub fn new(sys: Rp2040System, running: bool, limit: u64) -> Self {
        Self {
            sys,
            dfsr: [0; 2],
            core1_fpb: Rp2040FpbUnit::new(),
            selected: 0,
            running,
            limit,
        }
    }
    pub fn into_system(self) -> Rp2040System {
        self.sys
    }

    fn any_running(&self) -> bool {
        !DebugTarget::is_halted(&self.sys, 0)
            || (self.sys.core1.is_running() && !DebugTarget::is_halted(&self.sys, 1))
    }

    fn breakpoint(&mut self, core: usize) {
        self.dfsr[core] |= core_debug::DFSR_BKPT;
        self.sys.core_debug[core].write_dhcsr(
            core_debug::DHCSR_DBGKEY | core_debug::dhcsr::C_DEBUGEN | core_debug::dhcsr::C_HALT,
        );
        self.running = self.any_running();
    }
}
impl DapTarget for Target {
    fn select_dp(&mut self, instance: u8) {
        self.selected = (0..2)
            .find(|&i| self.sys.periph.syscfg.targetsel(i) >> 28 == u32::from(instance))
            .unwrap_or(2);
    }

    const DPIDR: u32 = DP_DPIDR;
    const TARGETID: u32 = DP_TARGETID;
    fn ap(i: u8) -> Option<Ap> {
        (i == 0).then_some(Ap {
            idr: MEM_AP_IDR,
            base: MEM_AP_BASE,
            cfg: MEM_AP_CFG,
        })
    }
    fn rescue_request(&mut self, asserted: bool) {
        if asserted {
            self.running = false;
            self.sys.run_pin_reset();
            self.sys.periph.vreg.reset_rescue();
            self.core1_fpb = Rp2040FpbUnit::new();
            self.dfsr = [0; 2];
        } else if matches!(self.sys.boot_mode(), crate::bootrom::BootMode::DirectElf) {
            // Mirror the early ROM acknowledgement before debugger reattachment.
            self.sys
                .periph
                .vreg
                .write(8, 1 << 24, crate::bus::WriteKind::Normal);
            self.sys.halt(0);
        } else {
            self.running = true;
        }
    }
    fn reset(&mut self) {
        self.sys.halt(0);
        self.sys.reset();
        self.core1_fpb = Rp2040FpbUnit::new();
        self.running = false;
    }
    fn read(&mut self, _: u8, a: u32, b: &mut [u8]) -> bool {
        if self.selected >= 2 || self.sys.periph.syscfg.read(20) & (8 << (self.selected * 4)) != 0 {
            return false;
        }
        if a == 0xd0000000 && b.len() == 4 {
            b.copy_from_slice(&(self.selected as u32).to_le_bytes())
        } else if b.len() == 4 && self.is_debug_reg(a) {
            b.copy_from_slice(&self.read_debug_reg(a).to_le_bytes())
        } else {
            self.sys.read_memory(a, b);
        }
        true
    }
    fn write(&mut self, _: u8, a: u32, b: &[u8]) -> bool {
        if self.selected >= 2 || self.sys.periph.syscfg.read(20) & (8 << (self.selected * 4)) != 0 {
            return false;
        }
        if b.len() == 4 && self.is_debug_reg(a) {
            self.write_debug_reg(a, u32::from_le_bytes(b.try_into().unwrap()))
        } else {
            if a >= 0x4000_0000 {
                return self.sys.debug_io_write(self.selected, a, b);
            }
            return self.sys.write_memory(a, b) == b.len();
        }
        true
    }
}

impl DebugExecution for Target {
    fn warnings(&self) {
        for w in self.sys.lenient_mmio_warnings() {
            eprintln!("warning: {w}");
        }
    }
    fn poll(&mut self) -> bool {
        for _ in 0..1000 {
            if !self.running || self.sys.current_tick.0 >= self.limit {
                return false;
            }
            for core in 0..2 {
                if (core == 1 && !self.sys.core1.is_running())
                    || DebugTarget::is_halted(&self.sys, core as u8)
                    || !self.sys.core_debug[core].debug_enabled()
                {
                    continue;
                }
                let (fpb, pc) = if core == 0 {
                    (&self.sys.fpb, self.sys.core0.cpu.pc)
                } else {
                    (&self.core1_fpb, self.sys.core1.cpu.pc)
                };
                if fpb.matches(pc) {
                    self.sys.halt(core as u8);
                    self.breakpoint(core);
                    if !self.running {
                        return false;
                    }
                }
            }
            if self.sys.step_one().is_none() || self.sys.is_halted() {
                self.running = false;
                return false;
            }
            for core in 0..2 {
                if DebugTarget::is_halted(&self.sys, core as u8)
                    && !self.sys.core_debug[core].is_c_halt()
                {
                    self.breakpoint(core);
                }
            }
        }
        self.running
    }
}
