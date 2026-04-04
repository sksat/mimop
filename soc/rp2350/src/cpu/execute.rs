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

/// ARM AddWithCarry: returns (result, carry_out, overflow).
fn add_with_carry(x: u32, y: u32, carry_in: bool) -> (u32, bool, bool) {
    let sum = (x as u64) + (y as u64) + (carry_in as u64);
    let result = sum as u32;
    let carry_out = sum > 0xFFFF_FFFF;
    let overflow = ((x ^ result) & (y ^ result)) >> 31 != 0;
    (result, carry_out, overflow)
}

/// Perform ADD/SUB with NZCV flag update, writing result to `rd`.
fn add_flags_writeback(state: &mut CpuState, rd: u8, x: u32, y: u32, carry_in: bool) {
    let (result, carry, overflow) = add_with_carry(x, y, carry_in);
    state.write_reg(rd, result);
    state.apsr.update_nz(result);
    state.apsr.c = carry;
    state.apsr.v = overflow;
}

/// Update NZCV flags from a compare operation (no writeback).
fn compare_flags(state: &mut CpuState, x: u32, y: u32, carry_in: bool) {
    let (result, carry, overflow) = add_with_carry(x, y, carry_in);
    state.apsr.update_nz(result);
    state.apsr.c = carry;
    state.apsr.v = overflow;
}

/// Read a register; for R15 returns the architectural PC value (pc + 4).
fn read_reg_or_pc(state: &CpuState, reg: u8) -> u32 {
    if reg == 15 {
        state.architectural_pc()
    } else {
        state.read_reg(reg)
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
    match *insn {
        // --- Move ---
        DecodedInsn::MovsImm8 { rd, imm8 } => {
            let value = imm8 as u32;
            state.write_reg(rd, value);
            state.apsr.update_nz(value);
            Ok(true)
        }

        DecodedInsn::MovRegHigh { rd, rm } => {
            // MOV (register, high) does NOT update flags; Rd or Rm may be PC.
            let value = read_reg_or_pc(state, rm);
            if rd == 15 {
                state.pc = value & !1;
                Ok(false)
            } else {
                state.write_reg(rd, value);
                Ok(true)
            }
        }

        // --- Add ---
        DecodedInsn::AddReg3 { rd, rn, rm } => {
            add_flags_writeback(state, rd, state.read_reg(rn), state.read_reg(rm), false);
            Ok(true)
        }

        DecodedInsn::AddImm3 { rd, rn, imm3 } => {
            add_flags_writeback(state, rd, state.read_reg(rn), imm3 as u32, false);
            Ok(true)
        }

        DecodedInsn::AddImm8 { rdn, imm8 } => {
            add_flags_writeback(state, rdn, state.read_reg(rdn), imm8 as u32, false);
            Ok(true)
        }

        DecodedInsn::AddRegHigh { rd, rm } => {
            // ADD (register, high) does NOT update flags; Rd or Rm may be PC.
            let rd_val = read_reg_or_pc(state, rd);
            let rm_val = read_reg_or_pc(state, rm);
            let result = rd_val.wrapping_add(rm_val);
            if rd == 15 {
                state.pc = result & !1;
                Ok(false)
            } else {
                state.write_reg(rd, result);
                Ok(true)
            }
        }

        // --- Sub ---
        DecodedInsn::SubReg3 { rd, rn, rm } => {
            add_flags_writeback(state, rd, state.read_reg(rn), !state.read_reg(rm), true);
            Ok(true)
        }

        DecodedInsn::SubImm3 { rd, rn, imm3 } => {
            add_flags_writeback(state, rd, state.read_reg(rn), !(imm3 as u32), true);
            Ok(true)
        }

        DecodedInsn::SubImm8 { rdn, imm8 } => {
            add_flags_writeback(state, rdn, state.read_reg(rdn), !(imm8 as u32), true);
            Ok(true)
        }

        // --- Compare ---
        DecodedInsn::CmpImm8 { rn, imm8 } => {
            compare_flags(state, state.read_reg(rn), !(imm8 as u32), true);
            Ok(true)
        }

        DecodedInsn::CmpReg { rn, rm } => {
            compare_flags(state, state.read_reg(rn), !state.read_reg(rm), true);
            Ok(true)
        }

        DecodedInsn::CmpRegHigh { rn, rm } => {
            // CMP (register, high) — Rn or Rm may be PC.
            let rn_val = read_reg_or_pc(state, rn);
            let rm_val = read_reg_or_pc(state, rm);
            compare_flags(state, rn_val, !rm_val, true);
            Ok(true)
        }

        DecodedInsn::CmnReg { rn, rm } => {
            compare_flags(state, state.read_reg(rn), state.read_reg(rm), false);
            Ok(true)
        }

        DecodedInsn::Undefined { halfword } => Err(CpuError::UndefinedInstruction { halfword }),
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
        let (mut state, mut bus) = setup(0x202A);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 42);
        assert_eq!(state.pc, BUS_BASE + 2);
        assert!(!state.apsr.z);
        assert!(!state.apsr.n);
    }

    #[test]
    fn execute_movs_r3_0_sets_z() {
        let (mut state, mut bus) = setup(0x2300);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0);
        assert!(state.apsr.z);
        assert!(!state.apsr.n);
    }

    #[test]
    fn execute_movs_preserves_c_v() {
        let (mut state, mut bus) = setup(0x202A);
        state.apsr.c = true;
        state.apsr.v = true;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.c);
        assert!(state.apsr.v);
    }

    #[test]
    fn execute_adds_overflow() {
        let (mut state, mut bus) = setup(0x1C48); // ADDS R0, R1, #1
        state.r[1] = 0x7FFF_FFFF;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x8000_0000);
        assert!(state.apsr.n);
        assert!(state.apsr.v);
        assert!(!state.apsr.c);
    }

    #[test]
    fn execute_subs_underflow() {
        let (mut state, mut bus) = setup(0x1E48); // SUBS R0, R1, #1
        state.r[1] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0xFFFF_FFFF);
        assert!(state.apsr.n);
        assert!(!state.apsr.c);
    }

    #[test]
    fn execute_cmp_equal() {
        let (mut state, mut bus) = setup(0x2800); // CMP R0, #0
        state.r[0] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.z);
        assert!(state.apsr.c);
    }
}
