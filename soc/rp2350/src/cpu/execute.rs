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

/// Update NZ flags and write result to `rd`. Used by logic/shift instructions
/// that do not touch C or V.
fn logic_writeback(state: &mut CpuState, rd: u8, result: u32) {
    state.write_reg(rd, result);
    state.apsr.update_nz(result);
}

/// LSL with carry-out. For shift==0, C is unchanged (caller passes current C).
/// For 0 < shift < 32, C = bit (32-shift) of value.
/// For shift == 32, C = bit 0; result = 0.
/// For shift > 32, C = 0; result = 0.
fn lsl_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    if shift == 0 {
        (value, carry_in)
    } else if shift < 32 {
        let carry = (value >> (32 - shift)) & 1 != 0;
        (value << shift, carry)
    } else if shift == 32 {
        (0, value & 1 != 0)
    } else {
        (0, false)
    }
}

/// LSR with carry-out.
/// For shift == 0: C unchanged, result = value (matches register form with rs_low8 == 0).
/// Immediate-form callers must pre-transform imm5 == 0 to shift = 32.
fn lsr_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    if shift == 0 {
        (value, carry_in)
    } else if shift < 32 {
        let carry = (value >> (shift - 1)) & 1 != 0;
        (value >> shift, carry)
    } else if shift == 32 {
        (0, value >> 31 != 0)
    } else {
        (0, false)
    }
}

/// ASR with carry-out.
/// For shift == 0: C unchanged, result = value (matches register form with rs_low8 == 0).
/// Immediate-form callers must pre-transform imm5 == 0 to shift = 32.
fn asr_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    let signed = value as i32;
    if shift == 0 {
        (value, carry_in)
    } else if shift < 32 {
        let carry = (signed >> (shift - 1)) & 1 != 0;
        ((signed >> shift) as u32, carry)
    } else {
        // shift >= 32: result is replicated sign bit
        let result = if signed < 0 { u32::MAX } else { 0 };
        (result, signed < 0)
    }
}

/// ROR with carry-out. Shift of 0 means no rotation; effective shift is `shift & 31`.
fn ror_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    if shift == 0 {
        (value, carry_in)
    } else {
        let effective = shift & 31;
        if effective == 0 {
            // shift is a multiple of 32: value unchanged, C = bit 31
            (value, value >> 31 != 0)
        } else {
            let result = value.rotate_right(effective);
            let carry = result >> 31 != 0;
            (result, carry)
        }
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
    bus: &mut B,
    ctx: &Ctx,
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

        // --- Shift (immediate) ---
        DecodedInsn::LslImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            // LSL #0 = MOV Rd, Rm (carry unchanged).
            let (result, carry) = lsl_c(value, imm5 as u32, state.apsr.c);
            state.apsr.c = carry;
            logic_writeback(state, rd, result);
            Ok(true)
        }

        DecodedInsn::LsrImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            // LSR #0 encodes LSR #32.
            let shift = if imm5 == 0 { 32 } else { imm5 as u32 };
            let (result, carry) = lsr_c(value, shift, state.apsr.c);
            state.apsr.c = carry;
            logic_writeback(state, rd, result);
            Ok(true)
        }

        DecodedInsn::AsrImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            // ASR #0 encodes ASR #32.
            let shift = if imm5 == 0 { 32 } else { imm5 as u32 };
            let (result, carry) = asr_c(value, shift, state.apsr.c);
            state.apsr.c = carry;
            logic_writeback(state, rd, result);
            Ok(true)
        }

        // --- Data processing (register) ---
        DecodedInsn::AndReg { rdn, rm } => {
            let result = state.read_reg(rdn) & state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::EorReg { rdn, rm } => {
            let result = state.read_reg(rdn) ^ state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::OrrReg { rdn, rm } => {
            let result = state.read_reg(rdn) | state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::BicReg { rdn, rm } => {
            let result = state.read_reg(rdn) & !state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::MvnReg { rd, rm } => {
            let result = !state.read_reg(rm);
            logic_writeback(state, rd, result);
            Ok(true)
        }

        DecodedInsn::TstReg { rn, rm } => {
            // AND, set flags, discard result.
            let result = state.read_reg(rn) & state.read_reg(rm);
            state.apsr.update_nz(result);
            Ok(true)
        }

        DecodedInsn::MulReg { rdn, rn } => {
            // MULS Rdn, Rn: Rdn = Rdn * Rn, sets N/Z.
            let result = state.read_reg(rdn).wrapping_mul(state.read_reg(rn));
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::LslReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = lsl_c(value, shift, state.apsr.c);
            state.apsr.c = carry;
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::LsrReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = lsr_c(value, shift, state.apsr.c);
            state.apsr.c = carry;
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::AsrReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = asr_c(value, shift, state.apsr.c);
            state.apsr.c = carry;
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::RorReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = ror_c(value, shift, state.apsr.c);
            state.apsr.c = carry;
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::AdcReg { rdn, rm } => {
            let carry_in = state.apsr.c;
            add_flags_writeback(
                state,
                rdn,
                state.read_reg(rdn),
                state.read_reg(rm),
                carry_in,
            );
            Ok(true)
        }

        DecodedInsn::SbcReg { rdn, rm } => {
            let carry_in = state.apsr.c;
            add_flags_writeback(
                state,
                rdn,
                state.read_reg(rdn),
                !state.read_reg(rm),
                carry_in,
            );
            Ok(true)
        }

        DecodedInsn::RsbImm { rd, rn } => {
            // RSBS Rd, Rn, #0: Rd = 0 - Rn = AddWithCarry(NOT(Rn), 0, 1)
            add_flags_writeback(state, rd, !state.read_reg(rn), 0, true);
            Ok(true)
        }

        // --- Sign/zero extend ---
        DecodedInsn::Sxth { rd, rm } => {
            let value = state.read_reg(rm) as u16 as i16 as i32 as u32;
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Sxtb { rd, rm } => {
            let value = state.read_reg(rm) as u8 as i8 as i32 as u32;
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Uxth { rd, rm } => {
            let value = state.read_reg(rm) & 0xFFFF;
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Uxtb { rd, rm } => {
            let value = state.read_reg(rm) & 0xFF;
            state.write_reg(rd, value);
            Ok(true)
        }

        // --- Reverse bytes ---
        DecodedInsn::Rev { rd, rm } => {
            let value = state.read_reg(rm).swap_bytes();
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Rev16 { rd, rm } => {
            // Swap bytes within each halfword.
            let v = state.read_reg(rm);
            let lo = ((v & 0xFF) << 8) | ((v >> 8) & 0xFF);
            let hi = (((v >> 16) & 0xFF) << 8) | ((v >> 24) & 0xFF);
            state.write_reg(rd, (hi << 16) | lo);
            Ok(true)
        }

        DecodedInsn::Revsh { rd, rm } => {
            // Reverse bytes of low halfword, sign-extend to 32 bits.
            let v = state.read_reg(rm) as u16;
            let swapped = v.rotate_left(8);
            state.write_reg(rd, swapped as i16 as i32 as u32);
            Ok(true)
        }

        // --- Load/Store (immediate offset) ---
        DecodedInsn::LdrImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 4);
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StrImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 4);
            bus.write32(ctx, addr, state.read_reg(rt))?;
            Ok(true)
        }

        DecodedInsn::LdrbImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add(imm5 as u32);
            let value = bus.read8(ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrbImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add(imm5 as u32);
            bus.write8(ctx, addr, state.read_reg(rt) as u8)?;
            Ok(true)
        }

        DecodedInsn::LdrhImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 2);
            let value = bus.read16(ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrhImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 2);
            bus.write16(ctx, addr, state.read_reg(rt) as u16)?;
            Ok(true)
        }

        // --- Load/Store (register offset) ---
        DecodedInsn::LdrReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StrReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            bus.write32(ctx, addr, state.read_reg(rt))?;
            Ok(true)
        }

        DecodedInsn::LdrbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read8(ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            bus.write8(ctx, addr, state.read_reg(rt) as u8)?;
            Ok(true)
        }

        DecodedInsn::LdrhReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read16(ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrhReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            bus.write16(ctx, addr, state.read_reg(rt) as u16)?;
            Ok(true)
        }

        DecodedInsn::LdrsbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read8(ctx, addr)? as i8 as i32 as u32;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::LdrshReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read16(ctx, addr)? as i16 as i32 as u32;
            state.write_reg(rt, value);
            Ok(true)
        }

        // --- Load/Store (SP-relative) ---
        DecodedInsn::LdrSpImm { rt, imm8 } => {
            let addr = state.sp().wrapping_add((imm8 as u32) * 4);
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StrSpImm { rt, imm8 } => {
            let addr = state.sp().wrapping_add((imm8 as u32) * 4);
            bus.write32(ctx, addr, state.read_reg(rt))?;
            Ok(true)
        }

        // --- LDR literal (PC-relative) ---
        DecodedInsn::LdrLiteral { rt, imm8 } => {
            let addr = state.literal_base_pc().wrapping_add((imm8 as u32) * 4);
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        // --- Generate address ---
        DecodedInsn::Adr { rd, imm8 } => {
            let result = state.literal_base_pc().wrapping_add((imm8 as u32) * 4);
            state.write_reg(rd, result);
            Ok(true)
        }

        DecodedInsn::AddSpImm { rd, imm8 } => {
            let result = state.sp().wrapping_add((imm8 as u32) * 4);
            state.write_reg(rd, result);
            Ok(true)
        }

        DecodedInsn::AddSpSp { imm7 } => {
            let value = state.sp().wrapping_add((imm7 as u32) * 4);
            state.set_sp(value);
            Ok(true)
        }

        DecodedInsn::SubSpSp { imm7 } => {
            let value = state.sp().wrapping_sub((imm7 as u32) * 4);
            state.set_sp(value);
            Ok(true)
        }

        // --- Load/Store Multiple ---
        DecodedInsn::Ldm { rn, register_list } => {
            let mut addr = state.read_reg(rn);
            for i in 0..8u8 {
                if register_list & (1 << i) != 0 {
                    let value = bus.read32(ctx, addr)?;
                    state.write_reg(i, value);
                    addr = addr.wrapping_add(4);
                }
            }
            // Writeback: update Rn unless it was in the loaded register list
            // (in which case the loaded value wins).
            if register_list & (1 << rn) == 0 {
                state.write_reg(rn, addr);
            }
            Ok(true)
        }

        DecodedInsn::Stm { rn, register_list } => {
            let mut addr = state.read_reg(rn);
            for i in 0..8u8 {
                if register_list & (1 << i) != 0 {
                    bus.write32(ctx, addr, state.read_reg(i))?;
                    addr = addr.wrapping_add(4);
                }
            }
            state.write_reg(rn, addr);
            Ok(true)
        }

        // --- Push / Pop ---
        DecodedInsn::Push { register_list, lr } => {
            let count = register_list.count_ones() + lr as u32;
            let mut addr = state.sp().wrapping_sub(count * 4);
            state.set_sp(addr);
            for i in 0..8u8 {
                if register_list & (1 << i) != 0 {
                    bus.write32(ctx, addr, state.read_reg(i))?;
                    addr = addr.wrapping_add(4);
                }
            }
            if lr {
                bus.write32(ctx, addr, state.lr)?;
            }
            Ok(true)
        }

        DecodedInsn::Pop { register_list, pc } => {
            let mut addr = state.sp();
            for i in 0..8u8 {
                if register_list & (1 << i) != 0 {
                    let value = bus.read32(ctx, addr)?;
                    state.write_reg(i, value);
                    addr = addr.wrapping_add(4);
                }
            }
            if pc {
                let value = bus.read32(ctx, addr)?;
                state.pc = value & !1;
                addr = addr.wrapping_add(4);
            }
            state.set_sp(addr);
            // If PC was popped, the instruction set PC directly — don't advance.
            Ok(!pc)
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
