//! Register access shared by mainline M-profile debuggers.
use super::{FpExtension, MainlineProfile, softfp, state::CpuState};
use mimop_core::debug::{RegisterId, arm_reg::*};

pub fn read_debug_register<P: MainlineProfile>(cpu: &CpuState<P>, id: RegisterId) -> Option<u32> {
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
        _ => return None,
    })
}
pub fn write_debug_register<P: MainlineProfile>(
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
        _ => return false,
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mainline::{CortexM3, CortexM7};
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
