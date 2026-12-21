use super::{CpuState, V6mProfile};
use essiun_core::debug::RegisterId;
pub fn read_debug_register<P: V6mProfile>(cpu: &CpuState<P>, reg: RegisterId) -> Option<u32> {
    match reg {
        0..=12 => Some(cpu.r[reg as usize]),
        13 => Some(cpu.sp()),
        14 => Some(cpu.lr),
        15 => Some(cpu.pc),
        16 => Some(cpu.xpsr()),
        17 => Some(cpu.sp_main),
        18 => Some(cpu.sp_process),
        19 => Some(if cpu.primask { 1 } else { 0 }),
        20 => Some(0), // BASEPRI: not present on M0+
        21 => Some(0), // FAULTMASK: not present on M0+
        22 => Some(cpu.control as u32),
        _ => None,
    }
}

pub fn write_debug_register<P: V6mProfile>(
    cpu: &mut CpuState<P>,
    reg: RegisterId,
    value: u32,
) -> bool {
    match reg {
        0..=12 => cpu.r[reg as usize] = value,
        13 => cpu.set_sp(value),
        14 => cpu.lr = value,
        15 => {
            // On Cortex-M, writing the PC via debug interface (DCRSR)
            // clears bit 0 — bit 0 selects Thumb mode (EPSR.T), not
            // part of the instruction address.
            cpu.pc = value & !1;
        }
        16 => cpu.restore_xpsr(value),
        17 => cpu.sp_main = value,
        18 => cpu.sp_process = value,
        19 => cpu.primask = value & 1 != 0,
        20 | 21 => {} // BASEPRI/FAULTMASK: ignore writes on M0+
        22 => cpu.control = (value & 0x03) as u8,
        _ => return false,
    }
    true
}
