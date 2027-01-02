use mimop::bus::BusAccessor;

use super::V6mProfile;
use super::decode::{self, DecodedInsn};
use super::exc_return;
use super::pmsav6::default_map_xn;
use super::state::CpuState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CpuError {
    BusError(mimop::bus::BusError),
    DecodeError(decode::DecodeError),
    UndefinedInstruction { halfword: u16 },
    ExecuteNever { address: u32 },
    InvalidState,
    Breakpoint { imm8: u8 },
}

impl From<mimop::bus::BusError> for CpuError {
    fn from(e: mimop::bus::BusError) -> Self {
        CpuError::BusError(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Whether an execution error is an architectural HardFault or emulator stop.
pub enum FaultClass {
    /// Architecturally delivered as HardFault.
    HardFault,
    /// Stops the emulator without architectural delivery.
    EmulatorStop,
}

/// Classify an execution error for architectural fault delivery.
pub fn classify(error: &CpuError) -> FaultClass {
    use mimop::bus::BusError;
    match error {
        CpuError::UndefinedInstruction { .. }
        | CpuError::Breakpoint { .. }
        | CpuError::InvalidState
        | CpuError::ExecuteNever { .. }
        | CpuError::BusError(
            BusError::AccessViolation { .. } | BusError::PrivilegeViolation { .. },
        )
        | CpuError::BusError(BusError::Alignment { .. }) => FaultClass::HardFault,
        _ => FaultClass::EmulatorStop,
    }
}

/// DDI 0419E B1.5.10 requires replay with the original base, even when PUSH
/// already moved SP or LDM loaded its own base. Checked callers snapshot
/// the registers for these transfers and restore them on a precise fault.
pub fn is_multiword(insn: &DecodedInsn) -> bool {
    matches!(
        insn,
        DecodedInsn::Ldm { .. }
            | DecodedInsn::Stm { .. }
            | DecodedInsn::Push { .. }
            | DecodedInsn::Pop { .. }
    )
}

/// ARM AddWithCarry: returns (result, carry_out, overflow).
fn add_with_carry(x: u32, y: u32, carry_in: bool) -> (u32, bool, bool) {
    let sum = (x as u64) + (y as u64) + (carry_in as u64);
    let result = sum as u32;
    let carry_out = sum > 0xFFFFFFFF;
    // Overflow: sign of result differs from sign of both inputs
    let overflow = ((x ^ result) & (y ^ result)) >> 31 != 0;
    (result, carry_out, overflow)
}

/// Evaluate ARM condition code against APSR flags.
fn eval_condition<P: V6mProfile>(cond: u8, apsr: &super::Apsr<P>) -> bool {
    match cond {
        0b0000 => apsr.z,                        // EQ: Z==1
        0b0001 => !apsr.z,                       // NE: Z==0
        0b0010 => apsr.c,                        // CS/HS: C==1
        0b0011 => !apsr.c,                       // CC/LO: C==0
        0b0100 => apsr.n,                        // MI: N==1
        0b0101 => !apsr.n,                       // PL: N==0
        0b0110 => apsr.v,                        // VS: V==1
        0b0111 => !apsr.v,                       // VC: V==0
        0b1000 => apsr.c && !apsr.z,             // HI: C==1 && Z==0
        0b1001 => !apsr.c || apsr.z,             // LS: C==0 || Z==1
        0b1010 => apsr.n == apsr.v,              // GE: N==V
        0b1011 => apsr.n != apsr.v,              // LT: N!=V
        0b1100 => !apsr.z && (apsr.n == apsr.v), // GT: Z==0 && N==V
        0b1101 => apsr.z || (apsr.n != apsr.v),  // LE: Z==1 || N!=V
        0b1110 => true,                          // AL (always)
        _ => false,                              // undefined
    }
}

/// Read special register by SYSm encoding (for MRS).
fn read_special_reg<P: V6mProfile>(state: &CpuState<P>, sysm: u8) -> u32 {
    match sysm {
        0 => state.xpsr() & 0xF000_0000,
        1 => state.xpsr() & 0xF000_003F,
        2 => state.xpsr() & 0xF000_0000,
        3 => state.xpsr() & 0xF000_003F,
        5 => state.xpsr() & 0x3F,
        6 => 0,
        7 => state.xpsr() & 0x3F,
        8 | 9 | 16 if !privileged(state) => 0,
        8 => state.sp_main,    // MSP
        9 => state.sp_process, // PSP
        16 => {
            // PRIMASK
            if state.primask { 1 } else { 0 }
        }
        20 => state.control as u32, // CONTROL
        _ => 0,
    }
}

fn privileged<P: V6mProfile>(state: &CpuState<P>) -> bool {
    state.mode == super::ExecMode::Handler || state.control & 1 == 0
}

/// Write special register by SYSm encoding (for MSR).
fn write_special_reg<P: V6mProfile>(state: &mut CpuState<P>, sysm: u8, value: u32) {
    // DDI0419 B4.2.3: only the APSR is writable from unprivileged Thread mode.
    if sysm > 3 && !privileged(state) {
        return;
    }
    match sysm {
        0..=3 => {
            // Write APSR bits (N/Z/C/V in bits [31:28])
            state.apsr = super::Apsr::from_xpsr_bits(value);
        }
        8 => state.sp_main = value & !0x3, // MSP (force word-aligned)
        9 => state.sp_process = value & !0x3, // PSP (force word-aligned)
        16 => state.primask = value & 1 != 0, // PRIMASK
        20 => {
            if (state.control ^ value as u8) & 1 != 0 {
                state.set_request(CpuState::<P>::PRIVILEGE_REQUEST);
            }
            // In Handler mode, SPSEL writes are ignored
            if state.mode == super::ExecMode::Handler {
                state.control = (state.control & 0x02) | (value as u8 & 0x01);
            } else {
                state.control = value as u8 & 0x03;
            }
        }
        _ => {} // ignore writes to unrecognized
    }
}

/// Execute one instruction. Fetches from bus at current PC, decodes, executes,
/// and advances PC.
///
/// BX and POP{pc} leave exception-return requests for the embedding SoC.
pub fn execute_one<P: V6mProfile, Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
) -> Result<(), CpuError> {
    let (insn, width) = fetch_decode(state, bus, ctx)?;
    execute_decoded(state, bus, ctx, &insn, width)
}

/// Peripheral, Device and System are execute-never without an MPU too (DDI 0419E Table B3-1).
#[cold]
#[inline(never)]
fn check_default_map(pc: u32) -> Result<(), CpuError> {
    if default_map_xn(pc) {
        return Err(CpuError::ExecuteNever { address: pc });
    }
    Ok(())
}

/// Fetch and decode the instruction at the current PC.
/// Returns the decoded instruction and its width in bytes.
pub fn fetch_decode<P: V6mProfile, Ctx, B: BusAccessor<Ctx>>(
    state: &CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
) -> Result<(DecodedInsn, u32), CpuError> {
    // Code and SRAM, where nearly every fetch lands, need only this compare.
    if state.pc >= 0x4000_0000 {
        check_default_map(state.pc)?;
    }
    let hw1 = bus.read16(ctx, state.pc)?;
    let hw2 = if decode::is_32bit_prefix(hw1) {
        Some(bus.read16(ctx, state.pc + 2)?)
    } else {
        None
    };
    let insn = decode::decode(hw1, hw2).map_err(CpuError::DecodeError)?;
    let width = insn.width();
    Ok((insn, width))
}

/// Execute an already-decoded instruction and advance PC.
#[inline]
pub fn execute_decoded<P: V6mProfile, Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
    width: u32,
) -> Result<(), CpuError> {
    if execute_insn(state, bus, ctx, insn)? {
        state.pc = state.pc.wrapping_add(width);
    }
    Ok(())
}

/// Execute the instruction. Returns `Ok(true)` when the caller should
/// advance PC (fallthrough), `Ok(false)` when the instruction already
/// set PC (branches, BX, POP with PC, high-register ops targeting R15).
// Inlined into each execute loop (step_cpu, the fused core-0 loop): the
// out-of-line call (prologue/epilogue of this large match, Result return
// through memory) cost ~40 host insn per emulated instruction (2026-11).
// Keep the number of call sites small; see `system::cached_decode`.
#[inline(always)]
fn execute_insn<P: V6mProfile, Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError> {
    match *insn {
        // === Shift (immediate) ===
        DecodedInsn::LslImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            let shift = imm5 as u32;
            if shift == 0 {
                // No shift, C unchanged
                let result = value;
                state.apsr.update_nz(result);
                state.write_reg(rd, result);
            } else {
                let carry = (value >> (32 - shift)) & 1 != 0;
                let result = value << shift;
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.write_reg(rd, result);
            }
        }
        DecodedInsn::LsrImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            let shift = if imm5 == 0 { 32 } else { imm5 as u32 };
            if shift == 32 {
                let carry = value >> 31 != 0;
                state.apsr.update_nz(0);
                state.apsr.c = carry;
                state.write_reg(rd, 0);
            } else {
                let carry = (value >> (shift - 1)) & 1 != 0;
                let result = value >> shift;
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.write_reg(rd, result);
            }
        }
        DecodedInsn::AsrImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm) as i32;
            let shift = if imm5 == 0 { 32 } else { imm5 as u32 };
            if shift >= 32 {
                let result = if value < 0 { -1i32 as u32 } else { 0u32 };
                let carry = value < 0;
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.write_reg(rd, result);
            } else {
                let carry = (value >> (shift - 1)) & 1 != 0;
                let result = (value >> shift) as u32;
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.write_reg(rd, result);
            }
        }

        // === Add/Sub (3-reg / imm3) ===
        DecodedInsn::AddReg3 { rd, rn, rm } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rn), state.read_reg(rm), false);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rd, result);
        }
        DecodedInsn::SubReg3 { rd, rn, rm } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rn), !state.read_reg(rm), true);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rd, result);
        }
        DecodedInsn::AddImm3 { rd, rn, imm3 } => {
            let (result, carry, overflow) = add_with_carry(state.read_reg(rn), imm3 as u32, false);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rd, result);
        }
        DecodedInsn::SubImm3 { rd, rn, imm3 } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rn), !(imm3 as u32), true);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rd, result);
        }

        // === Mov/Cmp/Add/Sub (imm8) ===
        DecodedInsn::MovImm { rd, imm8 } => {
            let result = imm8 as u32;
            state.apsr.update_nz(result);
            state.write_reg(rd, result);
        }
        DecodedInsn::CmpImm { rn, imm8 } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rn), !(imm8 as u32), true);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
        }
        DecodedInsn::AddImm8 { rdn, imm8 } => {
            let (result, carry, overflow) = add_with_carry(state.read_reg(rdn), imm8 as u32, false);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rdn, result);
        }
        DecodedInsn::SubImm8 { rdn, imm8 } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rdn), !(imm8 as u32), true);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rdn, result);
        }

        // === Data processing (register) ===
        DecodedInsn::AndReg { rdn, rm } => {
            let result = state.read_reg(rdn) & state.read_reg(rm);
            state.apsr.update_nz(result);
            state.write_reg(rdn, result);
        }
        DecodedInsn::EorReg { rdn, rm } => {
            let result = state.read_reg(rdn) ^ state.read_reg(rm);
            state.apsr.update_nz(result);
            state.write_reg(rdn, result);
        }
        DecodedInsn::LslReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            if shift == 0 {
                state.apsr.update_nz(value);
            } else if shift < 32 {
                state.apsr.c = (value >> (32 - shift)) & 1 != 0;
                let result = value << shift;
                state.apsr.update_nz(result);
                state.write_reg(rdn, result);
            } else if shift == 32 {
                state.apsr.c = value & 1 != 0;
                state.apsr.update_nz(0);
                state.write_reg(rdn, 0);
            } else {
                state.apsr.c = false;
                state.apsr.update_nz(0);
                state.write_reg(rdn, 0);
            }
        }
        DecodedInsn::LsrReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            if shift == 0 {
                state.apsr.update_nz(value);
            } else if shift < 32 {
                state.apsr.c = (value >> (shift - 1)) & 1 != 0;
                let result = value >> shift;
                state.apsr.update_nz(result);
                state.write_reg(rdn, result);
            } else if shift == 32 {
                state.apsr.c = value >> 31 != 0;
                state.apsr.update_nz(0);
                state.write_reg(rdn, 0);
            } else {
                state.apsr.c = false;
                state.apsr.update_nz(0);
                state.write_reg(rdn, 0);
            }
        }
        DecodedInsn::AsrReg { rdn, rs } => {
            let value = state.read_reg(rdn) as i32;
            let shift = state.read_reg(rs) & 0xFF;
            if shift == 0 {
                state.apsr.update_nz(value as u32);
            } else if shift < 32 {
                state.apsr.c = (value >> (shift - 1)) & 1 != 0;
                let result = (value >> shift) as u32;
                state.apsr.update_nz(result);
                state.write_reg(rdn, result);
            } else {
                // shift >= 32: result is all sign bits
                let result = if value < 0 { -1i32 as u32 } else { 0u32 };
                state.apsr.c = value < 0;
                state.apsr.update_nz(result);
                state.write_reg(rdn, result);
            }
        }
        DecodedInsn::AdcReg { rdn, rm } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rdn), state.read_reg(rm), state.apsr.c);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rdn, result);
        }
        DecodedInsn::SbcReg { rdn, rm } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rdn), !state.read_reg(rm), state.apsr.c);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rdn, result);
        }
        DecodedInsn::RorReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            if shift == 0 {
                state.apsr.update_nz(value);
            } else {
                let effective = shift & 31;
                if effective == 0 {
                    state.apsr.c = value >> 31 != 0;
                    state.apsr.update_nz(value);
                } else {
                    let result = value.rotate_right(effective);
                    state.apsr.c = result >> 31 != 0;
                    state.apsr.update_nz(result);
                    state.write_reg(rdn, result);
                }
            }
        }
        DecodedInsn::TstReg { rn, rm } => {
            let result = state.read_reg(rn) & state.read_reg(rm);
            state.apsr.update_nz(result);
        }
        DecodedInsn::RsbImm { rd, rn } => {
            // NEG: Rd = 0 - Rn = AddWithCarry(NOT(Rn), 0, 1)
            let (result, carry, overflow) = add_with_carry(!state.read_reg(rn), 0, true);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
            state.write_reg(rd, result);
        }
        DecodedInsn::CmpReg { rn, rm } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rn), !state.read_reg(rm), true);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
        }
        DecodedInsn::CmnReg { rn, rm } => {
            let (result, carry, overflow) =
                add_with_carry(state.read_reg(rn), state.read_reg(rm), false);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
        }
        DecodedInsn::OrrReg { rdn, rm } => {
            let result = state.read_reg(rdn) | state.read_reg(rm);
            state.apsr.update_nz(result);
            state.write_reg(rdn, result);
        }
        DecodedInsn::MulReg { rdn, rn } => {
            let result = state.read_reg(rdn).wrapping_mul(state.read_reg(rn));
            state.apsr.update_nz(result);
            state.write_reg(rdn, result);
        }
        DecodedInsn::BicReg { rdn, rm } => {
            let result = state.read_reg(rdn) & !state.read_reg(rm);
            state.apsr.update_nz(result);
            state.write_reg(rdn, result);
        }
        DecodedInsn::MvnReg { rd, rm } => {
            let result = !state.read_reg(rm);
            state.apsr.update_nz(result);
            state.write_reg(rd, result);
        }

        // === High register operations ===
        // These can reference PC (R15); reading R15 yields architectural PC (pc+4)
        DecodedInsn::AddRegHigh { rd, rm } => {
            let rd_val = if rd == 15 {
                state.architectural_pc()
            } else {
                state.read_reg(rd)
            };
            let rm_val = if rm == 15 {
                state.architectural_pc()
            } else {
                state.read_reg(rm)
            };
            let result = rd_val.wrapping_add(rm_val);
            if rd == 15 {
                state.pc = result & !1;
                return Ok(false);
            } else {
                state.write_reg(rd, result);
            }
            // No flag update
        }
        DecodedInsn::CmpRegHigh { rn, rm } => {
            let rn_val = if rn == 15 {
                state.architectural_pc()
            } else {
                state.read_reg(rn)
            };
            let rm_val = if rm == 15 {
                state.architectural_pc()
            } else {
                state.read_reg(rm)
            };
            let (result, carry, overflow) = add_with_carry(rn_val, !rm_val, true);
            state.apsr.update_nz(result);
            state.apsr.c = carry;
            state.apsr.v = overflow;
        }
        DecodedInsn::MovRegHigh { rd, rm } => {
            let value = if rm == 15 {
                state.architectural_pc()
            } else {
                state.read_reg(rm)
            };
            if rd == 15 {
                state.pc = value & !1;
                return Ok(false);
            } else {
                state.write_reg(rd, value);
            }
            // No flag update
        }

        // === ADR / SP-relative add / SP adjust ===
        DecodedInsn::Adr { rd, imm8 } => {
            let result = state.literal_base_pc().wrapping_add((imm8 as u32) * 4);
            state.write_reg(rd, result);
        }
        DecodedInsn::AddSpImm { rd, imm8 } => {
            let result = state.sp().wrapping_add((imm8 as u32) * 4);
            state.write_reg(rd, result);
        }
        DecodedInsn::AdjustSpAdd { imm7 } => {
            let value = state.sp().wrapping_add((imm7 as u32) * 4);
            state.set_sp(value);
        }
        DecodedInsn::AdjustSpSub { imm7 } => {
            let value = state.sp().wrapping_sub((imm7 as u32) * 4);
            state.set_sp(value);
        }

        // === Extend / Reverse ===
        DecodedInsn::Sxth { rd, rm } => {
            let result = (state.read_reg(rm) as i16) as i32 as u32;
            state.write_reg(rd, result);
        }
        DecodedInsn::Sxtb { rd, rm } => {
            let result = (state.read_reg(rm) as i8) as i32 as u32;
            state.write_reg(rd, result);
        }
        DecodedInsn::Uxth { rd, rm } => {
            let result = state.read_reg(rm) & 0xFFFF;
            state.write_reg(rd, result);
        }
        DecodedInsn::Uxtb { rd, rm } => {
            let result = state.read_reg(rm) & 0xFF;
            state.write_reg(rd, result);
        }
        DecodedInsn::Rev { rd, rm } => {
            let value = state.read_reg(rm);
            state.write_reg(rd, value.swap_bytes());
        }
        DecodedInsn::Rev16 { rd, rm } => {
            let value = state.read_reg(rm);
            let result = ((value & 0xFF00FF00) >> 8) | ((value & 0x00FF00FF) << 8);
            state.write_reg(rd, result);
        }
        DecodedInsn::Revsh { rd, rm } => {
            let value = state.read_reg(rm);
            let lo = (value & 0xFF) as u8;
            let hi = ((value >> 8) & 0xFF) as u8;
            let half = (lo as u16) << 8 | (hi as u16);
            let result = (half as i16) as i32 as u32;
            state.write_reg(rd, result);
        }

        // === Load/Store (immediate offset) ===
        DecodedInsn::LdrImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 4);
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
        }
        DecodedInsn::StrImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 4);
            bus.write32(ctx, addr, state.read_reg(rt))?;
        }
        DecodedInsn::LdrbImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add(imm5 as u32);
            let value = bus.read8(ctx, addr)?;
            state.write_reg(rt, value as u32);
        }
        DecodedInsn::StrbImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add(imm5 as u32);
            bus.write8(ctx, addr, state.read_reg(rt) as u8)?;
        }
        DecodedInsn::LdrhImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 2);
            let value = bus.read16(ctx, addr)?;
            state.write_reg(rt, value as u32);
        }
        DecodedInsn::StrhImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 2);
            bus.write16(ctx, addr, state.read_reg(rt) as u16)?;
        }

        // === Load/Store (register offset) ===
        DecodedInsn::LdrReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
        }
        DecodedInsn::StrReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            bus.write32(ctx, addr, state.read_reg(rt))?;
        }
        DecodedInsn::LdrbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read8(ctx, addr)?;
            state.write_reg(rt, value as u32);
        }
        DecodedInsn::StrbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            bus.write8(ctx, addr, state.read_reg(rt) as u8)?;
        }
        DecodedInsn::LdrhReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read16(ctx, addr)?;
            state.write_reg(rt, value as u32);
        }
        DecodedInsn::StrhReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            bus.write16(ctx, addr, state.read_reg(rt) as u16)?;
        }
        DecodedInsn::LdrsbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read8(ctx, addr)? as i8 as i32 as u32;
            state.write_reg(rt, value);
        }
        DecodedInsn::LdrshReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read16(ctx, addr)? as i16 as i32 as u32;
            state.write_reg(rt, value);
        }

        // === Load/Store (SP-relative) ===
        DecodedInsn::LdrSpImm { rt, imm8 } => {
            let addr = state.sp().wrapping_add((imm8 as u32) * 4);
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
        }
        DecodedInsn::StrSpImm { rt, imm8 } => {
            let addr = state.sp().wrapping_add((imm8 as u32) * 4);
            bus.write32(ctx, addr, state.read_reg(rt))?;
        }

        // === LDR (literal / PC-relative) ===
        DecodedInsn::LdrLiteral { rt, imm8 } => {
            let addr = state.literal_base_pc().wrapping_add((imm8 as u32) * 4);
            let value = bus.read32(ctx, addr)?;
            state.write_reg(rt, value);
        }

        // === Load/Store Multiple ===
        DecodedInsn::Ldm { rn, register_list } => {
            let mut addr = state.read_reg(rn);
            bus.before_transfer(ctx, addr, register_list.count_ones())?;
            for i in 0..8u8 {
                if register_list & (1 << i) != 0 {
                    let value = bus.read32(ctx, addr)?;
                    state.write_reg(i, value);
                    addr = addr.wrapping_add(4);
                }
            }
            // Writeback: update Rn if not in register list
            if register_list & (1 << rn) == 0 {
                state.write_reg(rn, addr);
            }
        }
        DecodedInsn::Stm { rn, register_list } => {
            let mut addr = state.read_reg(rn);
            bus.before_transfer(ctx, addr, register_list.count_ones())?;
            for i in 0..8u8 {
                if register_list & (1 << i) != 0 {
                    bus.write32(ctx, addr, state.read_reg(i))?;
                    addr = addr.wrapping_add(4);
                }
            }
            // Always writeback
            state.write_reg(rn, addr);
        }

        // === PUSH/POP ===
        DecodedInsn::Push { register_list, lr } => {
            let count = register_list.count_ones() + lr as u32;
            let mut addr = state.sp().wrapping_sub(count * 4);
            bus.before_transfer(ctx, addr, count)?;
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
        }
        DecodedInsn::Pop { register_list, pc } => {
            let mut addr = state.sp();
            bus.before_transfer(ctx, addr, register_list.count_ones() + pc as u32)?;
            for i in 0..8u8 {
                if register_list & (1 << i) != 0 {
                    let value = bus.read32(ctx, addr)?;
                    state.write_reg(i, value);
                    addr = addr.wrapping_add(4);
                }
            }
            if pc {
                let value = bus.read32(ctx, addr)?;
                if state.mode == super::ExecMode::Handler && exc_return::is_exc_return(value) {
                    state.exc_return_pc = state.pc;
                    state.pc = value;
                    state.set_request(CpuState::<P>::EXC_RETURN_REQUEST);
                } else {
                    state.pc = value & !1;
                    state.epsr_t = value & 1 != 0;
                }
                addr = addr.wrapping_add(4);
            }
            state.set_sp(addr);
            if pc {
                if !state.epsr_t {
                    return Err(CpuError::InvalidState);
                }
                return Ok(false);
            }
        }

        // === Branch ===
        DecodedInsn::BranchUncond { imm11 } => {
            // PC = architectural_pc + imm11 = (pc + 4) + offset
            state.pc = state.architectural_pc().wrapping_add(imm11 as u32);
            return Ok(false);
        }
        DecodedInsn::BranchCond { cond, imm8 } => {
            let taken = eval_condition(cond, &state.apsr);
            if taken {
                state.pc = state.architectural_pc().wrapping_add(imm8 as u32);
            } else {
                // Not taken: advance past this 16-bit instruction
                state.pc = state.pc.wrapping_add(2);
            }
            return Ok(false);
        }
        DecodedInsn::Bl { offset } => {
            // LR = address of next instruction | 1 (Thumb bit)
            state.lr = state.pc.wrapping_add(4) | 1;
            state.pc = state.architectural_pc().wrapping_add(offset as u32);
            return Ok(false);
        }
        DecodedInsn::Bx { rm } => {
            let addr = state.read_reg(rm);
            if state.mode == super::ExecMode::Handler && exc_return::is_exc_return(addr) {
                // Preserve the branch PC for a rejected EXC_RETURN frame.
                state.exc_return_pc = state.pc;
                state.pc = addr;
                state.set_request(CpuState::<P>::EXC_RETURN_REQUEST);
            } else {
                // Clear Thumb bit for PC
                state.pc = addr & !1;
                state.epsr_t = addr & 1 != 0;
                if !state.epsr_t {
                    return Err(CpuError::InvalidState);
                }
            }
            return Ok(false);
        }
        DecodedInsn::Blx { rm } => {
            let next = state.pc.wrapping_add(2) | 1;
            let addr = state.read_reg(rm);
            state.lr = next;
            state.pc = addr & !1;
            state.epsr_t = addr & 1 != 0;
            if !state.epsr_t {
                return Err(CpuError::InvalidState);
            }
            return Ok(false);
        }

        // === Misc ===
        DecodedInsn::Svc { .. } => {
            state.set_request(CpuState::<P>::SVC_REQUEST);
        }
        // DDI0419 B4.2.1: CPS has no effect from unprivileged Thread mode.
        DecodedInsn::Cpsie | DecodedInsn::Cpsid if !privileged(state) => {}
        DecodedInsn::Cpsie => {
            state.primask = false;
        }
        DecodedInsn::Cpsid => {
            state.primask = true;
        }
        DecodedInsn::Mrs { rd, sysm } => {
            let value = read_special_reg(state, sysm);
            state.write_reg(rd, value);
        }
        DecodedInsn::Msr { rn, sysm } => {
            let value = state.read_reg(rn);
            write_special_reg(state, sysm, value);
        }
        DecodedInsn::Breakpoint { imm8 } => return Err(CpuError::Breakpoint { imm8 }),

        // === Hints (NOP-like) ===
        DecodedInsn::Nop | DecodedInsn::Yield => {}
        DecodedInsn::Wfi => state.set_request(CpuState::<P>::WFI_REQUEST),
        DecodedInsn::Wfe => {
            state.set_request(CpuState::<P>::WFE_REQUEST);
        }
        DecodedInsn::Sev => {
            state.set_request(CpuState::<P>::SEV_REQUEST);
        }

        // === Barriers (NOP on single core) ===
        DecodedInsn::Dmb | DecodedInsn::Dsb | DecodedInsn::Isb => {
            // No effect in this model.
        }

        // === Undefined ===
        DecodedInsn::Undefined { halfword } => {
            return Err(CpuError::UndefinedInstruction { halfword });
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v6m::CortexM0Plus;
    type CpuState = super::CpuState<CortexM0Plus>;
    type Registers = crate::v6m::state::Registers<CortexM0Plus>;
    use mimop::bus::MockBus;

    #[test]
    fn svc_and_wfi_are_retired_requests() {
        let (mut state, mut bus) = setup(0x2000_0000, &[0xDF64, 0xBF30]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.has_request(CpuState::SVC_REQUEST));
        assert_eq!(state.pc, 0x2000_0002);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.has_request(CpuState::WFI_REQUEST));
    }

    #[test]
    fn bx_even_faults_on_branch() {
        let (mut state, mut bus) = setup(0x2000_0000, &[0x4700]);
        state.r[0] = 0x2000_0010;
        assert_eq!(
            execute_one(&mut state, &mut bus, &()),
            Err(CpuError::InvalidState)
        );
        assert_eq!(state.pc, 0x2000_0010);
    }

    #[test]
    fn fault_classification_keeps_emulator_stops_distinct() {
        use mimop::bus::{AccessWidth, BusError};
        assert_eq!(classify(&CpuError::InvalidState), FaultClass::HardFault);
        assert_eq!(
            classify(&CpuError::ExecuteNever {
                address: 0xffff_fff8
            }),
            FaultClass::HardFault
        );
        assert_eq!(
            classify(&CpuError::BusError(BusError::Alignment {
                address: 1,
                width: AccessWidth::Word
            })),
            FaultClass::HardFault
        );
        assert_eq!(
            classify(&CpuError::BusError(BusError::Unmapped { address: 0 })),
            FaultClass::EmulatorStop
        );
    }

    #[test]
    fn mrs_xpsr_views_mask_only_requested_fields() {
        let state = CpuState {
            reg: Registers {
                apsr: super::super::Apsr {
                    n: true,
                    ..Default::default()
                },
                ipsr: 14,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(read_special_reg(&state, 0), 1 << 31);
        assert_eq!(read_special_reg(&state, 5), 14);
        assert_eq!(read_special_reg(&state, 2), 1 << 31);
        assert_eq!(read_special_reg(&state, 3), (1 << 31) | 14);
        assert_eq!(read_special_reg(&state, 6), 0);
        assert_eq!(read_special_reg(&state, 1), (1 << 31) | 14);
        assert_eq!(read_special_reg(&state, 7), 14);
    }

    fn setup(pc: u32, instructions: &[u16]) -> (CpuState, MockBus) {
        let mut bus = MockBus::new(0x20000000, 0x10000);
        for (i, &hw) in instructions.iter().enumerate() {
            let addr = pc + (i as u32) * 2;
            bus.load(addr, &hw.to_le_bytes());
        }
        let state = CpuState {
            reg: Registers {
                pc,
                sp_main: 0x20040000,
                ..Default::default()
            },
            ..Default::default()
        };
        (state, bus)
    }

    // DDI0419 B4.2.3 (MSR) and B4.2.1 (CPS): unprivileged Thread mode cannot
    // change the stack pointers, PRIMASK or CONTROL; APSR stays writable.
    #[test]
    fn unprivileged_msr_and_cps_are_ignored() {
        for (stream, primask) in [
            (&[0xF380u16, 0x8808][..], false),
            (&[0xF380, 0x8809][..], false),
            (&[0xF380, 0x8810][..], false),
            (&[0xF380, 0x8814][..], false),
            (&[0xB672][..], false),
            (&[0xB662][..], true),
        ] {
            let (mut state, mut bus) = setup(0x20000000, stream);
            state.control = 1;
            state.primask = primask;
            state.sp_process = 0x2000_8000;
            state.r[0] = 0x2000_1001;
            execute_one(&mut state, &mut bus, &()).unwrap();
            assert_eq!(
                (
                    state.sp_main,
                    state.sp_process,
                    state.primask,
                    state.control
                ),
                (0x20040000, 0x2000_8000, primask, 1),
                "{stream:x?}"
            );
        }
        let (mut state, mut bus) = setup(0x20000000, &[0xF380, 0x8800]);
        state.control = 1;
        state.r[0] = 0x8000_0000;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.n);
    }

    #[test]
    fn movs_imm() {
        let (mut state, mut bus) = setup(0x20000000, &[0x202A]); // MOVS R0, #42
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 42);
        assert_eq!(state.pc, 0x20000002);
        assert!(!state.apsr.z);
        assert!(!state.apsr.n);
    }

    #[test]
    fn adds_carry() {
        let (mut state, mut bus) = setup(0x20000000, &[0x1C48]); // ADDS R0, R1, #1
        state.r[1] = 0xFFFFFFFF;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0);
        assert!(state.apsr.z);
        assert!(state.apsr.c);
        assert!(!state.apsr.v);
    }

    #[test]
    fn subs_borrow() {
        let (mut state, mut bus) = setup(0x20000000, &[0x1E48]); // SUBS R0, R1, #1
        state.r[1] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0xFFFFFFFF);
        assert!(state.apsr.n);
        assert!(!state.apsr.c); // borrow
    }

    #[test]
    fn cmp_equal() {
        let (mut state, mut bus) = setup(0x20000000, &[0x2800]); // CMP R0, #0
        state.r[0] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.z);
        assert!(state.apsr.c);
    }

    #[test]
    fn ands_reg() {
        let (mut state, mut bus) = setup(0x20000000, &[0x4008]); // ANDS R0, R1
        state.r[0] = 0xFF00FF00;
        state.r[1] = 0x0F0F0F0F;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x0F000F00);
    }

    #[test]
    fn lsls_imm() {
        let (mut state, mut bus) = setup(0x20000000, &[0x0048]); // LSLS R0, R1, #1
        state.r[1] = 1;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 2);
    }

    #[test]
    fn mov_high_reg() {
        let (mut state, mut bus) = setup(0x20000000, &[0x4608]); // MOV R0, R1
        state.r[1] = 0xDEADBEEF;
        state.apsr.z = true;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0xDEADBEEF);
        assert!(state.apsr.z); // flags unchanged
    }

    #[test]
    fn adjust_sp_sub() {
        let (mut state, mut bus) = setup(0x20000000, &[0xB084]); // SUB SP, #0x10
        state.sp_main = 0x20040000;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.sp(), 0x2003FFF0);
    }

    #[test]
    fn nop() {
        let (mut state, mut bus) = setup(0x20000000, &[0xBF00]); // NOP
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.pc, 0x20000002);
    }

    #[test]
    fn dmb_32bit() {
        let (mut state, mut bus) = setup(0x20000000, &[0xF3BF, 0x8F5F]); // DMB
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.pc, 0x20000004);
    }
}

#[cfg(test)]
mod protection_tests {
    use super::*;
    use mimop::bus::BusError;
    type Cpu = CpuState<crate::v6m::CortexM0Plus>;

    // DDI 0419E Table B3-1.
    #[test]
    fn default_map_execute_never() {
        for (base, xn) in [
            (0x0000_0000, false),
            (0x2000_0000, false),
            (0x4000_0000, true),
            (0x5fff_ff00, true),
            (0x6000_0000, false),
            (0x9fff_ff00, false),
            (0xa000_0000, true),
            (0xdfff_ff00, true),
            (0xe000_0000, true),
        ] {
            let mut bus = mimop::bus::MockBus::new(base, 256);
            bus.load(base, &[0, 0xbf]);
            let cpu = Cpu {
                reg: crate::v6m::Registers {
                    pc: base,
                    ..Default::default()
                },
                ..Default::default()
            };
            let result = fetch_decode(&cpu, &mut bus, &());
            assert_eq!(
                matches!(result, Err(CpuError::ExecuteNever { address }) if address == base),
                xn,
                "{base:#x}: {result:?}"
            );
        }
    }

    #[test]
    fn special_register_privilege() {
        let mut cpu = Cpu {
            reg: crate::v6m::Registers {
                sp_main: 256,
                sp_process: 512,
                primask: true,
                ..Default::default()
            },
            ..Default::default()
        };
        write_special_reg(&mut cpu, 20, 2);
        assert_eq!(cpu.take_requests(), 0);
        write_special_reg(&mut cpu, 20, 3);
        assert_eq!(cpu.take_requests(), Cpu::PRIVILEGE_REQUEST);
        for (reg, value) in [(8, 256), (9, 512), (16, 1)] {
            cpu.mode = crate::v6m::ExecMode::Thread;
            assert_eq!(read_special_reg(&cpu, reg), 0);
            assert_eq!(read_special_reg(&cpu, 20), 3);
            cpu.mode = crate::v6m::ExecMode::Handler;
            assert_eq!(read_special_reg(&cpu, reg), value);
        }
        write_special_reg(&mut cpu, 20, 0);
        assert_eq!(cpu.take_requests(), Cpu::PRIVILEGE_REQUEST);
    }

    #[test]
    fn precise_transfer_faults() {
        for error in [
            BusError::AccessViolation { address: 4 },
            BusError::PrivilegeViolation { address: 4 },
        ] {
            assert_eq!(classify(&error.into()), FaultClass::HardFault);
        }
        for hw in [0xc803, 0xc003, 0xb403, 0xbc03, 0x2000] {
            assert_eq!(
                is_multiword(&decode::decode(hw, None).unwrap()),
                hw != 0x2000
            );
        }
    }
}
