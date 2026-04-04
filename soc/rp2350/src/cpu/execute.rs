use essiun_core::bus::BusAccessor;

use super::decode::{self, DecodedInsn};
use super::state::CpuState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CpuError {
    BusError(essiun_core::bus::BusError),
    DecodeError(decode::DecodeError),
    /// Instruction not yet implemented.
    Unimplemented(DecodedInsn),
    UndefinedInstruction {
        halfword: u16,
    },
}

impl From<essiun_core::bus::BusError> for CpuError {
    fn from(e: essiun_core::bus::BusError) -> Self {
        CpuError::BusError(e)
    }
}

/// Execute one instruction. Fetches from bus at current PC, decodes, executes,
/// and advances PC.
pub fn execute_one<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
) -> Result<(), CpuError> {
    // Fetch first halfword
    let hw1 = bus.read16(ctx, state.pc).map_err(CpuError::BusError)?;

    // Fetch second halfword if 32-bit prefix
    let hw2 = if decode::is_32bit_prefix(hw1) {
        Some(
            bus.read16(ctx, state.pc.wrapping_add(2))
                .map_err(CpuError::BusError)?,
        )
    } else {
        None
    };

    // Decode
    let insn = decode::decode(hw1, hw2).map_err(CpuError::DecodeError)?;

    // Execute
    let pc_advanced = execute_insn(state, bus, ctx, &insn)?;

    // Advance PC if the instruction didn't set it directly
    if pc_advanced {
        state.pc = state.pc.wrapping_add(insn.width());
    }

    Ok(())
}

/// Execute a decoded instruction.
/// Returns `true` if PC should advance by instruction width (fallthrough),
/// `false` if the instruction set PC directly (branch).
fn execute_insn<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    _bus: &mut B,
    _ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError> {
    match insn {
        DecodedInsn::MovsImm8 { rd, imm8 } => {
            let value = *imm8 as u32;
            state.write_reg(*rd, value);
            state.apsr.update_nz(value);
            Ok(true)
        }

        DecodedInsn::Undefined { halfword } => Err(CpuError::UndefinedInstruction {
            halfword: *halfword,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::bus::MockBus;

    const BUS_BASE: u32 = 0x2000_0000;
    const BUS_SIZE: usize = 0x1000;

    fn setup(instruction: u16) -> (CpuState, MockBus) {
        let state = CpuState {
            reg: super::super::state::Registers {
                pc: BUS_BASE,
                sp_main: 0x2004_0000,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bus = MockBus::new(BUS_BASE, BUS_SIZE);
        bus.load(state.pc, &instruction.to_le_bytes());
        (state, bus)
    }

    #[test]
    fn execute_movs_r0_42() {
        let (mut state, mut bus) = setup(0x202A); // MOVS R0, #42
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 42);
        assert_eq!(state.pc, BUS_BASE + 2);
        assert!(!state.apsr.z);
        assert!(!state.apsr.n);
    }

    #[test]
    fn execute_movs_r3_0_sets_z() {
        let (mut state, mut bus) = setup(0x2300); // MOVS R3, #0
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0);
        assert!(state.apsr.z);
        assert!(!state.apsr.n);
    }

    #[test]
    fn execute_movs_preserves_c_v() {
        let (mut state, mut bus) = setup(0x202A); // MOVS R0, #42
        state.apsr.c = true;
        state.apsr.v = true;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.c); // preserved
        assert!(state.apsr.v); // preserved
    }
}
