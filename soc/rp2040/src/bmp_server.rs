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
    essiun_bmp::run_bmp_server(
        Target {
            sys,
            running: false,
        },
        port,
    )
    .map(|t| t.sys)
}
struct Target {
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
        if !self.running {
            return false;
        }
        for _ in 0..1000 {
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
        true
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
    fn read_bulk(&mut self, mut addr: u32, mut data: &mut [u8]) {
        while data.len() >= 4 && addr.is_multiple_of(4) && self.is_debug_reg(addr) {
            data[..4].copy_from_slice(&self.read_debug_reg(addr).to_le_bytes());
            addr += 4;
            data = &mut data[4..];
        }
        if !data.is_empty() {
            self.sys.read_memory(addr, data);
        }
    }
    fn write_bulk(&mut self, mut addr: u32, data: &[u8]) {
        let mut i = 0;
        while i + 4 <= data.len() && addr.is_multiple_of(4) && self.is_debug_reg(addr) {
            let value = u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
            self.write_debug_reg(addr, value);
            addr += 4;
            i += 4;
        }
        if i < data.len() {
            self.sys.write_memory(addr, &data[i..]);
        }
    }
}
