//! AVR instruction executor.
//!
//! Executes a decoded instruction, updating CPU state and accessing the data bus.
//! Returns the number of clock cycles consumed.

use mimop_core::bus::{BusAccessor, BusError};

use super::decode::DecodedInsn;
use super::state::*;

/// Result of executing one instruction.
pub struct ExecResult {
    /// Clock cycles consumed by this instruction (base count).
    ///
    /// For skip instructions (CPSE/SBRC/SBRS/SBIC/SBIS), when `skip_next` is true,
    /// the caller must add extra cycles based on the skipped instruction's size:
    /// +1 for a 1-word instruction, +2 for a 2-word instruction.
    /// The base `cycles` here is 1 (the skip instruction itself).
    pub cycles: u8,
    /// Whether the next instruction should be skipped (CPSE/SBRC/SBRS/SBIC/SBIS).
    pub skip_next: bool,
}

/// Why an instruction did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecError {
    Bus(BusError),
    /// `SPM`, or an opcode the ATmega328P does not define.
    Unsupported {
        opcode: u16,
    },
}

// A larger result leaves the registers and slows every instruction.
const _: () = assert!(size_of::<Result<ExecResult, ExecError>>() <= 8);

impl From<BusError> for ExecError {
    fn from(error: BusError) -> Self {
        Self::Bus(error)
    }
}

/// Execute a single decoded instruction.
///
/// **Important**: The caller must advance `cpu.pc` by the instruction's word
/// count (1 or 2) BEFORE calling this function. Relative branches (RJMP, RCALL,
/// BRBS, BRBC) and return address pushes (RCALL, ICALL, CALL) assume `cpu.pc`
/// already points to the next instruction.
///
/// `flash` is needed for LPM instructions (read program memory as data).
/// `bus` is the data bus (registers 0x00-0x1F are NOT routed through bus;
/// they are accessed directly via `cpu.r[]`).
pub fn execute<Ctx, B: BusAccessor<Ctx> + ?Sized>(
    cpu: &mut AvrCpuState,
    bus: &mut B,
    ctx: &Ctx,
    flash: &[u8],
    insn: DecodedInsn,
) -> Result<ExecResult, ExecError> {
    execute_inline(cpu, bus, ctx, flash, insn)
}

#[inline(always)]
pub(crate) fn execute_inline<Ctx, B: BusAccessor<Ctx> + ?Sized>(
    cpu: &mut AvrCpuState,
    bus: &mut B,
    ctx: &Ctx,
    flash: &[u8],
    insn: DecodedInsn,
) -> Result<ExecResult, ExecError> {
    let ok = |cycles: u8| {
        Ok(ExecResult {
            cycles,
            skip_next: false,
        })
    };
    let skip = |cycles: u8| {
        Ok(ExecResult {
            cycles,
            skip_next: true,
        })
    };

    match insn {
        DecodedInsn::Add { d, r } => {
            let rd = cpu.r[d as usize];
            let rr = cpu.r[r as usize];
            let result = rd.wrapping_add(rr);
            let r3 = (rd & 0x08) != 0;
            let d3 = (rr & 0x08) != 0;
            let res3 = (result & 0x08) != 0;
            cpu.set_flag(SREG_H, (r3 & d3) | (d3 & !res3) | (!res3 & r3));
            cpu.set_flag(SREG_C, (rd as u16 + rr as u16) > 0xFF);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            let rd7 = rd & 0x80 != 0;
            let rr7 = rr & 0x80 != 0;
            let r7 = result & 0x80 != 0;
            cpu.set_flag(SREG_V, (rd7 & rr7 & !r7) | (!rd7 & !rr7 & r7));
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Adc { d, r } => {
            let rd = cpu.r[d as usize];
            let rr = cpu.r[r as usize];
            let c = cpu.c() as u8;
            let result = rd.wrapping_add(rr).wrapping_add(c);
            let sum = rd as u16 + rr as u16 + c as u16;
            let r3 = (rd & 0x08) != 0;
            let d3 = (rr & 0x08) != 0;
            let res3 = (result & 0x08) != 0;
            cpu.set_flag(SREG_H, (r3 & d3) | (d3 & !res3) | (!res3 & r3));
            cpu.set_flag(SREG_C, sum > 0xFF);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            // ADC: Z is only cleared, not set — preserves previous Z for multi-byte chains
            if result != 0 {
                cpu.set_flag(SREG_Z, false);
            }
            let rd7 = rd & 0x80 != 0;
            let rr7 = rr & 0x80 != 0;
            let r7 = result & 0x80 != 0;
            cpu.set_flag(SREG_V, (rd7 & rr7 & !r7) | (!rd7 & !rr7 & r7));
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Sub { d, r } => {
            let rd = cpu.r[d as usize];
            let rr = cpu.r[r as usize];
            let result = rd.wrapping_sub(rr);
            set_sub_flags_with_carry(cpu, rd, rr, 0, result, false);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Sbc { d, r } => {
            let rd = cpu.r[d as usize];
            let rr = cpu.r[r as usize];
            let c = cpu.c() as u16;
            let result = rd.wrapping_sub(rr).wrapping_sub(c as u8);
            set_sub_flags_with_carry(cpu, rd, rr, c, result, true);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Mul { d, r } => {
            // 8 × 8 → 16-bit unsigned, result in R1:R0.
            // Read source bytes BEFORE writing R1/R0 so aliasing
            // (d ∈ {0, 1} or r ∈ {0, 1}) uses the pre-mul values.
            let rd = cpu.r[d as usize];
            let rr = cpu.r[r as usize];
            let result = (rd as u16) * (rr as u16);
            cpu.r[0] = result as u8;
            cpu.r[1] = (result >> 8) as u8;
            // C ← bit 15 of result; Z ← (result == 0). Other flags unchanged.
            cpu.set_flag(SREG_C, result & 0x8000 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            ok(2)
        }

        DecodedInsn::Muls { d, r } => {
            // 8 × 8 → 16-bit *signed*, result in R1:R0.
            // d/r are decoded as actual register indices (16..=31),
            // so they're disjoint from R0/R1 — no aliasing concern.
            let rd_signed = cpu.r[d as usize] as i8 as i16;
            let rr_signed = cpu.r[r as usize] as i8 as i16;
            let result = rd_signed.wrapping_mul(rr_signed) as u16;
            cpu.r[0] = result as u8;
            cpu.r[1] = (result >> 8) as u8;
            // C ← bit 15 of result (= sign bit when interpreted signed);
            // Z ← (result == 0). Other flags unchanged.
            cpu.set_flag(SREG_C, result & 0x8000 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            ok(2)
        }

        DecodedInsn::Mulsu { d, r } => {
            // 8 × 8 → 16-bit signed × unsigned, result in R1:R0.
            // Rd is treated as i8 (sign-extended), Rr as u8 (zero-extended).
            // Both operands ∈ R16..R23 by encoding, so no aliasing with R0/R1.
            let rd_signed = cpu.r[d as usize] as i8 as i16;
            let rr_unsigned = cpu.r[r as usize] as i16; // u8 → i16 via as: zero-extends
            let result = rd_signed.wrapping_mul(rr_unsigned) as u16;
            cpu.r[0] = result as u8;
            cpu.r[1] = (result >> 8) as u8;
            cpu.set_flag(SREG_C, result & 0x8000 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            ok(2)
        }

        DecodedInsn::Fmul { d, r } => {
            // Fractional unsigned 8 × 8 → 16-bit, then shift left by 1
            // (Q1.7 × Q1.7 → Q1.15). C ← bit 15 of pre-shift product;
            // Z ← (post-shift result == 0).
            let unshifted = (cpu.r[d as usize] as u16).wrapping_mul(cpu.r[r as usize] as u16);
            let shifted = unshifted.wrapping_shl(1);
            cpu.r[0] = shifted as u8;
            cpu.r[1] = (shifted >> 8) as u8;
            cpu.set_flag(SREG_C, unshifted & 0x8000 != 0);
            cpu.set_flag(SREG_Z, shifted == 0);
            ok(2)
        }

        DecodedInsn::Fmuls { d, r } => {
            // Fractional signed 8 × 8 → 16-bit, then shift left by 1.
            let rd_signed = cpu.r[d as usize] as i8 as i16;
            let rr_signed = cpu.r[r as usize] as i8 as i16;
            let unshifted = rd_signed.wrapping_mul(rr_signed) as u16;
            let shifted = unshifted.wrapping_shl(1);
            cpu.r[0] = shifted as u8;
            cpu.r[1] = (shifted >> 8) as u8;
            cpu.set_flag(SREG_C, unshifted & 0x8000 != 0);
            cpu.set_flag(SREG_Z, shifted == 0);
            ok(2)
        }

        DecodedInsn::Fmulsu { d, r } => {
            // Fractional signed × unsigned 8 × 8, then shift left by 1.
            let rd_signed = cpu.r[d as usize] as i8 as i16;
            let rr_unsigned = cpu.r[r as usize] as i16;
            let unshifted = rd_signed.wrapping_mul(rr_unsigned) as u16;
            let shifted = unshifted.wrapping_shl(1);
            cpu.r[0] = shifted as u8;
            cpu.r[1] = (shifted >> 8) as u8;
            cpu.set_flag(SREG_C, unshifted & 0x8000 != 0);
            cpu.set_flag(SREG_Z, shifted == 0);
            ok(2)
        }

        DecodedInsn::Subi { d, k } => {
            let rd = cpu.r[d as usize];
            let result = rd.wrapping_sub(k);
            set_sub_flags_with_carry(cpu, rd, k, 0, result, false);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Sbci { d, k } => {
            let rd = cpu.r[d as usize];
            let c = cpu.c() as u16;
            let result = rd.wrapping_sub(k).wrapping_sub(c as u8);
            set_sub_flags_with_carry(cpu, rd, k, c, result, true);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Cp { d, r } => {
            let rd = cpu.r[d as usize];
            let rr = cpu.r[r as usize];
            let result = rd.wrapping_sub(rr);
            set_sub_flags_with_carry(cpu, rd, rr, 0, result, false);
            ok(1)
        }

        DecodedInsn::Cpc { d, r } => {
            let rd = cpu.r[d as usize];
            let rr = cpu.r[r as usize];
            let c = cpu.c() as u16;
            let result = rd.wrapping_sub(rr).wrapping_sub(c as u8);
            set_sub_flags_with_carry(cpu, rd, rr, c, result, true);
            ok(1)
        }

        DecodedInsn::Cpi { d, k } => {
            let rd = cpu.r[d as usize];
            let result = rd.wrapping_sub(k);
            set_sub_flags_with_carry(cpu, rd, k, 0, result, false);
            ok(1)
        }

        DecodedInsn::Inc { d } => {
            let rd = cpu.r[d as usize];
            let result = rd.wrapping_add(1);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_V, rd == 0x7F);
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            // C unchanged
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Dec { d } => {
            let rd = cpu.r[d as usize];
            let result = rd.wrapping_sub(1);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_V, rd == 0x80);
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Neg { d } => {
            let rd = cpu.r[d as usize];
            let result = 0u8.wrapping_sub(rd);
            cpu.set_flag(SREG_C, result != 0);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_V, result == 0x80);
            cpu.set_flag(SREG_H, (result & 0x08) != 0 || (rd & 0x08) != 0);
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Com { d } => {
            let result = !cpu.r[d as usize];
            cpu.set_flag(SREG_C, true);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_V, false);
            cpu.set_flag(SREG_S, cpu.n());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Adiw { d, k } => {
            let val = cpu.reg_pair(d);
            let result = val.wrapping_add(k as u16);
            cpu.set_flag(SREG_C, (result & 0x8000 == 0) & (val & 0x8000 != 0));
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_N, result & 0x8000 != 0);
            cpu.set_flag(SREG_V, (val & 0x8000 == 0) & (result & 0x8000 != 0));
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.set_reg_pair(d, result);
            ok(2)
        }

        DecodedInsn::Sbiw { d, k } => {
            let val = cpu.reg_pair(d);
            let result = val.wrapping_sub(k as u16);
            cpu.set_flag(SREG_C, (result & 0x8000 != 0) & (val & 0x8000 == 0));
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_N, result & 0x8000 != 0);
            cpu.set_flag(SREG_V, (val & 0x8000 != 0) & (result & 0x8000 == 0));
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.set_reg_pair(d, result);
            ok(2)
        }

        DecodedInsn::And { d, r } => {
            let result = cpu.r[d as usize] & cpu.r[r as usize];
            set_logic_flags(cpu, result);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Andi { d, k } => {
            let result = cpu.r[d as usize] & k;
            set_logic_flags(cpu, result);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Or { d, r } => {
            let result = cpu.r[d as usize] | cpu.r[r as usize];
            set_logic_flags(cpu, result);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Ori { d, k } => {
            let result = cpu.r[d as usize] | k;
            set_logic_flags(cpu, result);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Eor { d, r } => {
            let result = cpu.r[d as usize] ^ cpu.r[r as usize];
            set_logic_flags(cpu, result);
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Lsr { d } => {
            let rd = cpu.r[d as usize];
            let result = rd >> 1;
            cpu.set_flag(SREG_C, rd & 1 != 0);
            cpu.set_flag(SREG_N, false);
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_V, cpu.c()); // N xor C, N=0 so V=C
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Asr { d } => {
            let rd = cpu.r[d as usize];
            let result = (rd >> 1) | (rd & 0x80);
            cpu.set_flag(SREG_C, rd & 1 != 0);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_V, cpu.n() ^ cpu.c());
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Ror { d } => {
            let rd = cpu.r[d as usize];
            let old_c = cpu.c() as u8;
            let result = (rd >> 1) | (old_c << 7);
            cpu.set_flag(SREG_C, rd & 1 != 0);
            cpu.set_flag(SREG_N, result & 0x80 != 0);
            cpu.set_flag(SREG_Z, result == 0);
            cpu.set_flag(SREG_V, cpu.n() ^ cpu.c());
            cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
            cpu.r[d as usize] = result;
            ok(1)
        }

        DecodedInsn::Swap { d } => {
            let rd = cpu.r[d as usize];
            cpu.r[d as usize] = rd.rotate_left(4);
            ok(1)
        }

        DecodedInsn::Rjmp { k } => {
            cpu.pc = (cpu.pc as i32 + k as i32) as u32;
            ok(2)
        }

        DecodedInsn::Rcall { k } => {
            // Push PC (2 bytes, big-endian: high byte first)
            let ret = cpu.pc as u16;
            bus.write8(ctx, cpu.sp as u32, (ret >> 8) as u8)?;
            cpu.sp = cpu.sp.wrapping_sub(1);
            bus.write8(ctx, cpu.sp as u32, ret as u8)?;
            cpu.sp = cpu.sp.wrapping_sub(1);
            cpu.pc = (cpu.pc as i32 + k as i32) as u32;
            ok(3)
        }

        DecodedInsn::Ret => {
            cpu.sp = cpu.sp.wrapping_add(1);
            let lo = bus.read8(ctx, cpu.sp as u32)? as u16;
            cpu.sp = cpu.sp.wrapping_add(1);
            let hi = bus.read8(ctx, cpu.sp as u32)? as u16;
            cpu.pc = ((hi << 8) | lo) as u32;
            ok(4)
        }

        DecodedInsn::Reti => {
            cpu.sp = cpu.sp.wrapping_add(1);
            let lo = bus.read8(ctx, cpu.sp as u32)? as u16;
            cpu.sp = cpu.sp.wrapping_add(1);
            let hi = bus.read8(ctx, cpu.sp as u32)? as u16;
            cpu.pc = ((hi << 8) | lo) as u32;
            cpu.set_flag(SREG_I, true);
            ok(4)
        }

        DecodedInsn::Ijmp => {
            cpu.pc = cpu.z_reg() as u32;
            ok(2)
        }

        DecodedInsn::Icall => {
            let ret = cpu.pc as u16;
            bus.write8(ctx, cpu.sp as u32, (ret >> 8) as u8)?;
            cpu.sp = cpu.sp.wrapping_sub(1);
            bus.write8(ctx, cpu.sp as u32, ret as u8)?;
            cpu.sp = cpu.sp.wrapping_sub(1);
            cpu.pc = cpu.z_reg() as u32;
            ok(3)
        }

        DecodedInsn::Brbs { s, k } => {
            if cpu.flag(s) {
                cpu.pc = (cpu.pc as i32 + k as i32) as u32;
                ok(2)
            } else {
                ok(1)
            }
        }

        DecodedInsn::Brbc { s, k } => {
            if !cpu.flag(s) {
                cpu.pc = (cpu.pc as i32 + k as i32) as u32;
                ok(2)
            } else {
                ok(1)
            }
        }

        DecodedInsn::Cpse { d, r } => {
            if cpu.r[d as usize] == cpu.r[r as usize] {
                skip(1)
            } else {
                ok(1)
            }
        }

        DecodedInsn::Sbrc { r, b } => {
            if cpu.r[r as usize] & (1 << b) == 0 {
                skip(1)
            } else {
                ok(1)
            }
        }

        DecodedInsn::Sbrs { r, b } => {
            if cpu.r[r as usize] & (1 << b) != 0 {
                skip(1)
            } else {
                ok(1)
            }
        }

        DecodedInsn::Sbic { a, b } => {
            let val = bus.read8(ctx, 0x20 + a as u32)?;
            if val & (1 << b) == 0 { skip(1) } else { ok(1) }
        }

        DecodedInsn::Sbis { a, b } => {
            let val = bus.read8(ctx, 0x20 + a as u32)?;
            if val & (1 << b) != 0 { skip(1) } else { ok(1) }
        }

        DecodedInsn::Mov { d, r } => {
            cpu.r[d as usize] = cpu.r[r as usize];
            ok(1)
        }

        DecodedInsn::Movw { d, r } => {
            cpu.r[d as usize] = cpu.r[r as usize];
            cpu.r[(d + 1) as usize] = cpu.r[(r + 1) as usize];
            ok(1)
        }

        DecodedInsn::Ldi { d, k } => {
            cpu.r[d as usize] = k;
            ok(1)
        }

        DecodedInsn::LdX { d } => {
            cpu.r[d as usize] = bus.read8(ctx, cpu.x_reg() as u32)?;
            ok(2)
        }
        DecodedInsn::LdXInc { d } => {
            let addr = cpu.x_reg();
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            cpu.set_x_reg(addr.wrapping_add(1));
            ok(2)
        }
        DecodedInsn::LdXDec { d } => {
            let addr = cpu.x_reg().wrapping_sub(1);
            cpu.set_x_reg(addr);
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            ok(2)
        }

        DecodedInsn::LdYInc { d } => {
            let addr = cpu.y_reg();
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            cpu.set_y_reg(addr.wrapping_add(1));
            ok(2)
        }
        DecodedInsn::LdYDec { d } => {
            let addr = cpu.y_reg().wrapping_sub(1);
            cpu.set_y_reg(addr);
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            ok(2)
        }
        DecodedInsn::LddY { d, q } => {
            let addr = cpu.y_reg().wrapping_add(q as u16);
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            ok(2)
        }

        DecodedInsn::LdZInc { d } => {
            let addr = cpu.z_reg();
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            cpu.set_z_reg(addr.wrapping_add(1));
            ok(2)
        }
        DecodedInsn::LdZDec { d } => {
            let addr = cpu.z_reg().wrapping_sub(1);
            cpu.set_z_reg(addr);
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            ok(2)
        }
        DecodedInsn::LddZ { d, q } => {
            let addr = cpu.z_reg().wrapping_add(q as u16);
            cpu.r[d as usize] = bus.read8(ctx, addr as u32)?;
            ok(2)
        }

        DecodedInsn::StX { r } => {
            bus.write8(ctx, cpu.x_reg() as u32, cpu.r[r as usize])?;
            ok(2)
        }
        DecodedInsn::StXInc { r } => {
            let addr = cpu.x_reg();
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            cpu.set_x_reg(addr.wrapping_add(1));
            ok(2)
        }
        DecodedInsn::StXDec { r } => {
            let addr = cpu.x_reg().wrapping_sub(1);
            cpu.set_x_reg(addr);
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            ok(2)
        }

        DecodedInsn::StYInc { r } => {
            let addr = cpu.y_reg();
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            cpu.set_y_reg(addr.wrapping_add(1));
            ok(2)
        }
        DecodedInsn::StYDec { r } => {
            let addr = cpu.y_reg().wrapping_sub(1);
            cpu.set_y_reg(addr);
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            ok(2)
        }
        DecodedInsn::StdY { r, q } => {
            let addr = cpu.y_reg().wrapping_add(q as u16);
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            ok(2)
        }

        DecodedInsn::StZInc { r } => {
            let addr = cpu.z_reg();
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            cpu.set_z_reg(addr.wrapping_add(1));
            ok(2)
        }
        DecodedInsn::StZDec { r } => {
            let addr = cpu.z_reg().wrapping_sub(1);
            cpu.set_z_reg(addr);
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            ok(2)
        }
        DecodedInsn::StdZ { r, q } => {
            let addr = cpu.z_reg().wrapping_add(q as u16);
            bus.write8(ctx, addr as u32, cpu.r[r as usize])?;
            ok(2)
        }

        DecodedInsn::Lds { d, k } => {
            cpu.r[d as usize] = bus.read8(ctx, k as u32)?;
            ok(2)
        }

        DecodedInsn::Sts { r, k } => {
            bus.write8(ctx, k as u32, cpu.r[r as usize])?;
            ok(2)
        }

        DecodedInsn::Lpm => {
            let addr = cpu.z_reg() as usize;
            cpu.r[0] = flash.get(addr).copied().unwrap_or(0);
            ok(3)
        }

        DecodedInsn::LpmZ { d } => {
            let addr = cpu.z_reg() as usize;
            cpu.r[d as usize] = flash.get(addr).copied().unwrap_or(0);
            ok(3)
        }

        DecodedInsn::LpmZInc { d } => {
            let addr = cpu.z_reg();
            cpu.r[d as usize] = flash.get(addr as usize).copied().unwrap_or(0);
            cpu.set_z_reg(addr.wrapping_add(1));
            ok(3)
        }

        DecodedInsn::Push { r } => {
            bus.write8(ctx, cpu.sp as u32, cpu.r[r as usize])?;
            cpu.sp = cpu.sp.wrapping_sub(1);
            ok(2)
        }

        DecodedInsn::Pop { d } => {
            cpu.sp = cpu.sp.wrapping_add(1);
            cpu.r[d as usize] = bus.read8(ctx, cpu.sp as u32)?;
            ok(2)
        }

        DecodedInsn::In { d, a } => {
            cpu.r[d as usize] = bus.read8(ctx, 0x20 + a as u32)?;
            ok(1)
        }

        DecodedInsn::Out { a, r } => {
            bus.write8(ctx, 0x20 + a as u32, cpu.r[r as usize])?;
            ok(1)
        }

        DecodedInsn::Sbi { a, b } => {
            // AVR SBI is NOT a bus-level read-modify-write. The hardware
            // performs an atomic bit-set on the I/O register. For PINx
            // (write-1-to-toggle), only the target bit receives a '1' write.
            //
            // We implement this as: read current value, OR the bit, write back.
            // For PINx, bus intercepts the write and uses the written value as
            // the toggle mask. To make this work correctly, we write ONLY the
            // target bit to PINx addresses, not `read | (1<<b)`.
            let addr = 0x20 + a as u32;
            let is_pinx = addr == 0x23 || addr == 0x26 || addr == 0x29;
            if is_pinx {
                bus.write8(ctx, addr, 1 << b)?;
            } else {
                let val = bus.read8(ctx, addr)?;
                bus.write8(ctx, addr, val | (1 << b))?;
            }
            ok(2)
        }

        DecodedInsn::Cbi { a, b } => {
            // CBI on PINx: writing 0 has no toggle effect (only 1s toggle).
            // For normal registers: read-modify-write to clear the bit.
            let addr = 0x20 + a as u32;
            let is_pinx = addr == 0x23 || addr == 0x26 || addr == 0x29;
            if is_pinx {
                // Writing 0 to PINx has no effect (only 1s toggle)
                bus.write8(ctx, addr, 0)?;
            } else {
                let val = bus.read8(ctx, addr)?;
                bus.write8(ctx, addr, val & !(1 << b))?;
            }
            ok(2)
        }

        DecodedInsn::Bst { d, b } => {
            cpu.set_flag(SREG_T, cpu.r[d as usize] & (1 << b) != 0);
            ok(1)
        }

        DecodedInsn::Bld { d, b } => {
            if cpu.flag(SREG_T) {
                cpu.r[d as usize] |= 1 << b;
            } else {
                cpu.r[d as usize] &= !(1 << b);
            }
            ok(1)
        }

        DecodedInsn::Bset { s } => {
            cpu.set_flag(s, true);
            ok(1)
        }

        DecodedInsn::Bclr { s } => {
            cpu.set_flag(s, false);
            ok(1)
        }

        DecodedInsn::Nop => ok(1),
        DecodedInsn::Sleep => ok(1), // Simplified: just 1 cycle, no sleep mode
        DecodedInsn::Wdr => {
            cpu.wdr_pending = true;
            ok(1)
        }
        DecodedInsn::Break => ok(1), // Simplified: no debug break

        DecodedInsn::Jmp { k } => {
            cpu.pc = k;
            ok(3)
        }

        DecodedInsn::Call { k } => {
            let ret = cpu.pc as u16;
            bus.write8(ctx, cpu.sp as u32, (ret >> 8) as u8)?;
            cpu.sp = cpu.sp.wrapping_sub(1);
            bus.write8(ctx, cpu.sp as u32, ret as u8)?;
            cpu.sp = cpu.sp.wrapping_sub(1);
            cpu.pc = k;
            ok(4)
        }

        DecodedInsn::Unknown { opcode } => Err(ExecError::Unsupported { opcode }),
    }
}

/// Set flags for SUB/SBC/CP/CPC/SUBI/SBCI/CPI.
/// `carry_in`: 0 for SUB/CP/SUBI/CPI, previous C for SBC/SBCI/CPC (as u16).
/// `preserve_z`: for SBC/SBCI/CPC, Z is only cleared (not set) — preserves previous Z.
fn set_sub_flags_with_carry(
    cpu: &mut AvrCpuState,
    rd: u8,
    rr: u8,
    carry_in: u16,
    result: u8,
    preserve_z: bool,
) {
    let rd3 = rd & 0x08 != 0;
    let rr3 = rr & 0x08 != 0;
    let r3 = result & 0x08 != 0;
    cpu.set_flag(SREG_H, (!rd3 & rr3) | (rr3 & r3) | (r3 & !rd3));
    // C: set if absolute value of subtrahend (Rr + C) is larger than Rd
    cpu.set_flag(SREG_C, (rd as u16) < (rr as u16 + carry_in));
    cpu.set_flag(SREG_N, result & 0x80 != 0);
    if preserve_z {
        if result != 0 {
            cpu.set_flag(SREG_Z, false);
        }
    } else {
        cpu.set_flag(SREG_Z, result == 0);
    }
    let rd7 = rd & 0x80 != 0;
    let rr7 = rr & 0x80 != 0;
    let r7 = result & 0x80 != 0;
    cpu.set_flag(SREG_V, (rd7 & !rr7 & !r7) | (!rd7 & rr7 & r7));
    cpu.set_flag(SREG_S, cpu.n() ^ cpu.v());
}

/// Set flags for AND/ANDI/OR/ORI/EOR.
fn set_logic_flags(cpu: &mut AvrCpuState, result: u8) {
    cpu.set_flag(SREG_N, result & 0x80 != 0);
    cpu.set_flag(SREG_Z, result == 0);
    cpu.set_flag(SREG_V, false);
    cpu.set_flag(SREG_S, cpu.n());
}
