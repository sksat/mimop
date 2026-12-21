mod fabric;
#[cfg(test)]
mod tests;
use essiun_core::arm::core_debug::{self, DcrsrAction};
use essiun_core::debug::DebugTarget;

use crate::system::Rp2040System;
/// RP2040 ARM DAP identifiers (same as probe_adapter.rs).
const DP_DPIDR: u32 = 0x2BA0_1477;
/// RP2040 TARGETID: designer=ARM(0x23B), part=0x1002, revision=0x0
const DP_TARGETID: u32 = 0x0100_2927;
const MEM_AP_IDR: u32 = 0x0477_0001;
const MEM_AP_BASE: u32 = 1;
const MEM_AP_CFG: u32 = 0;

use essiun_bmp::{Ap, DapTarget};
pub fn run_bmp_server(sys: Rp2040System, port: u16) -> Result<Rp2040System, String> {
    listen(sys, port, None)
}

pub fn listen(sys: Rp2040System, port: u16, until: Option<u64>) -> Result<Rp2040System, String> {
    essiun_bmp::listen(
        Target {
            sys,
            running: until.is_some(),
            limit: until.unwrap_or(u64::MAX),
        },
        port,
        until.is_some(),
    )
    .map(|t| t.sys)
}
struct Target {
    limit: u64,
    sys: Rp2040System,
    running: bool,
}
impl DapTarget for Target {
    const DPIDR: u32 = DP_DPIDR;
    const TARGETID: u32 = DP_TARGETID;
    fn ap(i: u8) -> Option<Ap> {
        (i == 0).then_some(Ap {
            idr: MEM_AP_IDR,
            base: MEM_AP_BASE,
            cfg: MEM_AP_CFG,
        })
    }
    fn warnings(&self) {
        for w in self.sys.lenient_mmio_warnings() {
            eprintln!("warning: {w}");
        }
    }
    fn reset(&mut self) {
        self.sys.halt(0);
        self.sys.reset();
        self.running = false;
    }
    fn poll(&mut self) -> bool {
        if self.running {
            for _ in 0..1000 {
                if self.sys.current_tick.0 >= self.limit {
                    return false;
                }
                // FPB breakpoint check (before executing the instruction)
                if self.sys.fpb.matches(self.sys.core0.cpu.pc) {
                    self.sys.halt(0);
                    self.running = false;
                    break;
                }
                if self.sys.step_one().is_none() {
                    self.running = false;
                    break;
                }
            }
        }
        self.running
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
