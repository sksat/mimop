mod fabric;
#[cfg(test)]
mod tests;
use mimop_core::arm::core_debug::{self, DcrsrAction};
use mimop_core::debug::DebugTarget;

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
pub fn run_bmp_server(sys: Rp2040System, port: u16) -> Result<Rp2040System, String> {
    listen(sys, port, None)
}

pub fn listen(sys: Rp2040System, port: u16, until: Option<u64>) -> Result<Rp2040System, String> {
    listen_limited(sys, port, until.is_some(), until.unwrap_or(u64::MAX))
}

pub fn listen_limited(
    sys: Rp2040System,
    port: u16,
    keep_alive: bool,
    limit: u64,
) -> Result<Rp2040System, String> {
    mimop_bmp::listen(
        Target {
            sys,
            dfsr: [0; 2],
            core1_fpb: Rp2040FpbUnit::new(),
            selected: 0,
            running: keep_alive,
            limit,
        },
        port,
        keep_alive,
    )
    .map(|t| t.sys)
}
struct Target {
    core1_fpb: Rp2040FpbUnit,
    limit: u64,
    sys: Rp2040System,
    running: bool,
    dfsr: [u32; 2],
    selected: usize,
}
impl Target {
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
        self.selected = usize::from(instance == 1);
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
    fn reset(&mut self) {
        self.sys.halt(0);
        self.sys.reset();
        self.core1_fpb = Rp2040FpbUnit::new();
        self.running = false;
    }
    fn read(&mut self, _: u8, a: u32, b: &mut [u8]) -> bool {
        if b.len() == 4 && self.is_debug_reg(a) {
            b.copy_from_slice(&self.read_debug_reg(a).to_le_bytes())
        } else {
            self.sys.read_memory(a, b);
        }
        true
    }
    fn write(&mut self, _: u8, a: u32, b: &[u8]) -> bool {
        if b.len() == 4 && self.is_debug_reg(a) {
            self.write_debug_reg(a, u32::from_le_bytes(b.try_into().unwrap()))
        } else {
            self.sys.write_memory(a, b);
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
