//! Register access shared by mainline M-profile debuggers.
use super::execute::{CONTROL_FPCA, CONTROL_SFPA};
use super::{
    FpExtension, V7mProfile, profile::SecurityState as _, security::CONTROL_BANKED, softfp,
    state::CpuState,
};
use mimop::debug::{RegisterId, arm_reg::*};

pub fn read_debug_register<P: V7mProfile>(cpu: &CpuState<P>, id: RegisterId) -> Option<u32> {
    let r = &cpu.reg;
    Some(match id {
        R0..=PC => r.r[id as usize],
        XPSR => r.xpsr(),
        MSP => r.sp_main(),
        PSP => r.sp_process(),
        PRIMASK => r.primask as u32,
        BASEPRI => r.basepri as u32,
        FAULTMASK => r.faultmask as u32,
        CONTROL => r.control() as u32,
        FPSCR if P::FPU != FpExtension::None => r.fpscr,
        S0..=S31 if P::FPU != FpExtension::None => r.s[(id - S0) as usize],
        _ => return read_banked(cpu, id),
    })
}

/// Whether a register that names its security state belongs to Non-secure state.
fn bank_of(id: RegisterId) -> Option<bool> {
    match id {
        MSP_NS | PSP_NS | MSPLIM_NS | PSPLIM_NS | PRIMASK_NS..=CONTROL_NS => Some(true),
        MSP_S | PSP_S | MSPLIM_S | PSPLIM_S | PRIMASK_S..=CONTROL_S => Some(false),
        _ => None,
    }
}

fn read_banked<P: V7mProfile>(cpu: &CpuState<P>, id: RegisterId) -> Option<u32> {
    let non_secure = bank_of(id)?;
    cpu.coproc.bank()?;
    let bank = cpu.security_bank(non_secure);
    Some(match id {
        MSP_S | MSP_NS => bank.sp_main,
        PSP_S | PSP_NS => bank.sp_process,
        MSPLIM_S | MSPLIM_NS => bank.msplim,
        PSPLIM_S | PSPLIM_NS => bank.psplim,
        PRIMASK_S | PRIMASK_NS => u32::from(bank.primask),
        BASEPRI_S | BASEPRI_NS => u32::from(bank.basepri),
        FAULTMASK_S | FAULTMASK_NS => u32::from(bank.faultmask),
        _ => u32::from(bank.control | cpu.control() & shared_control(non_secure)),
    })
}

/// The CONTROL bits that exist once, as far as one security state sees them.
fn shared_control(non_secure: bool) -> u8 {
    if non_secure {
        CONTROL_FPCA
    } else {
        CONTROL_FPCA | CONTROL_SFPA
    }
}

fn write_banked<P: V7mProfile>(cpu: &mut CpuState<P>, id: RegisterId, value: u32) -> bool {
    let Some(non_secure) = bank_of(id).filter(|_| cpu.coproc.bank().is_some()) else {
        return false;
    };
    if matches!(id, CONTROL_S | CONTROL_NS) {
        let shared = shared_control(non_secure);
        let control = cpu.control() & !shared | value as u8 & shared;
        cpu.reg.set_control(control);
    }
    cpu.update_security_bank(non_secure, |bank| match id {
        MSP_S | MSP_NS => bank.sp_main = value & !3,
        PSP_S | PSP_NS => bank.sp_process = value & !3,
        MSPLIM_S | MSPLIM_NS => bank.msplim = value & !7,
        PSPLIM_S | PSPLIM_NS => bank.psplim = value & !7,
        PRIMASK_S | PRIMASK_NS => bank.primask = value & 1 != 0,
        BASEPRI_S | BASEPRI_NS => bank.basepri = value as u8 & super::BASEPRI_MASK,
        FAULTMASK_S | FAULTMASK_NS => bank.faultmask = value & 1 != 0,
        _ => bank.control = value as u8 & CONTROL_BANKED,
    });
    true
}
pub fn write_debug_register<P: V7mProfile>(
    cpu: &mut CpuState<P>,
    id: RegisterId,
    value: u32,
) -> bool {
    let r = &mut cpu.reg;
    let fp = P::FPU != FpExtension::None;
    match id {
        R0..=R12 => r.write_reg(id as u8, value),
        SP => r.set_sp(value),
        LR => r.set_lr(value),
        PC => r.set_pc(value & !1),
        XPSR => r.restore_xpsr(value),
        MSP => r.set_sp_main(value),
        PSP => r.set_sp_process(value),
        PRIMASK => r.primask = value & 1 != 0,
        BASEPRI => r.basepri = value as u8 & super::BASEPRI_MASK,
        FAULTMASK => r.faultmask = value & 1 != 0,
        CONTROL => r.set_control(
            value as u8
                & if fp {
                    3 | super::execute::fp_context_mask::<P>()
                } else {
                    3
                },
        ),
        FPSCR if fp => r.fpscr = value & softfp::FPSCR_MASK,
        S0..=S31 if fp => r.s[(id - S0) as usize] = value,
        _ => return write_banked(cpu, id, value),
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::v7m::{CortexM3, CortexM7};
    #[test]
    fn roundtrip() {
        let mut c = CpuState::<CortexM7>::default();
        for id in 0..=96 {
            let v = match id {
                XPSR => 0x81000000,
                PRIMASK | FAULTMASK => 1,
                CONTROL => 7,
                FPSCR => 0x400000,
                _ => 128,
            };
            let valid = id <= CONTROL || id == FPSCR || (S0..=S31).contains(&id);
            assert_eq!(write_debug_register(&mut c, id, v), valid);
            assert_eq!(read_debug_register(&c, id), valid.then_some(v), "{id}");
        }
    }
    #[test]
    fn m3() {
        let mut c = CpuState::<CortexM3>::default();
        for id in [FPSCR, S0, S31, u16::MAX] {
            assert!(!write_debug_register(&mut c, id, 42));
            assert_eq!(read_debug_register(&c, id), None);
        }
        write_debug_register(&mut c, MSP, 100);
        write_debug_register(&mut c, PSP, 200);
        write_debug_register(&mut c, CONTROL, 7);
        assert_eq!(c.control(), 3);
        assert_eq!(c.sp(), 200);
        write_debug_register(&mut c, CONTROL, 0);
        assert_eq!(c.sp(), 100);
    }
}
