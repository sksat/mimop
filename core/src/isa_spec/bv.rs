//! Bit-vector helpers shared across instruction specs.
//!
//! Pure `const fn` where possible. All helpers take and return primitive
//! integer types; no heap allocations. These helpers are the single source
//! of truth for arithmetic reference semantics across RP2040 / RP2350 / AVR.
//!
//! Naming: `<op>_<width>` where `<width>` is the operand bit width
//! (`u8` for AVR, `u32` for ARM Cortex-M).

// ---------------------------------------------------------------------------
// AddWithCarry (ARM ARM A2.2.1, generalized over width)
// ---------------------------------------------------------------------------

/// ARM `AddWithCarry` reference for 32-bit operands.
///
/// Returns `(result, carry_out, overflow)` where:
/// - `result` is `(a + b + c_in)` truncated to 32 bits
/// - `carry_out` is the unsigned overflow of the 33-bit sum
/// - `overflow` is the signed overflow (N bit of `(a ^ result) & (b ^ result)`)
#[inline]
pub const fn add_with_carry_u32(a: u32, b: u32, c_in: bool) -> (u32, bool, bool) {
    let sum = a as u64 + b as u64 + c_in as u64;
    let result = sum as u32;
    let carry = sum > u32::MAX as u64;
    let overflow = ((a ^ result) & (b ^ result)) >> 31 != 0;
    (result, carry, overflow)
}

/// AVR `AddWithCarry` reference for 8-bit operands.
///
/// Returns `(result, carry_out, overflow)`. AVR additionally needs the
/// half-carry (`half_carry_u8`); callers compute it separately because
/// it is not universally needed (e.g., subtraction uses the same formula
/// with inverted operand).
#[inline]
pub const fn add_with_carry_u8(a: u8, b: u8, c_in: bool) -> (u8, bool, bool) {
    let sum = a as u16 + b as u16 + c_in as u16;
    let result = sum as u8;
    let carry = sum > u8::MAX as u16;
    let overflow = ((a ^ result) & (b ^ result)) >> 7 != 0;
    (result, carry, overflow)
}

/// AVR half-carry for 8-bit addition (bit 3 carry-out).
///
/// Used by ADD / ADC / INC to set SREG.H. Formula kept in the exact
/// shape of the ATmega328P datasheet §6.3.1 (SREG.H definition) so it
/// stays trivially auditable against the spec:
/// `Rd[3]·Rr[3] + Rr[3]·/R[3] + /R[3]·Rd[3]`.
#[inline]
#[allow(clippy::nonminimal_bool)] // keep datasheet form; minimization would obscure provenance
pub const fn half_carry_add_u8(a: u8, b: u8, result: u8) -> bool {
    let r3 = (a & 0x08) != 0;
    let d3 = (b & 0x08) != 0;
    let res3 = (result & 0x08) != 0;
    (r3 && d3) || (d3 && !res3) || (!res3 && r3)
}

/// AVR `SubWithBorrow` reference for 8-bit operands.
///
/// Returns `(result, borrow_out, overflow)` where:
/// - `result` is `Rd - Rr - c_in` truncated to 8 bits
/// - `borrow_out` is AVR-style SREG.C for subtract: `1` when the
///   subtraction underflowed (i.e., `Rd < Rr + c_in`), matching the
///   ATmega328P datasheet §6.4.101 (SUB) C formula
///   `!Rd7·Rr7 + Rr7·R7 + R7·!Rd7`.
/// - `overflow` is the signed two's-complement overflow:
///   `Rd7·!Rr7·!R7 + !Rd7·Rr7·R7`
///
/// **Note**: AVR's C flag on subtract is the opposite of ARM's:
/// - AVR `C = 1` means "borrow happened" (result underflowed).
/// - ARM `C = 1` means "no borrow" (result did NOT underflow).
///
/// This helper returns the AVR convention. ARM callers should use
/// [`add_with_carry_u32`] with `!Rm` and `c_in = true` for SUBS; the
/// resulting carry is then already in ARM's "no-borrow" form.
#[inline]
#[allow(clippy::nonminimal_bool)] // keep datasheet form
pub const fn sub_with_borrow_u8(rd: u8, rr: u8, c_in: bool) -> (u8, bool, bool) {
    // Use u16 arithmetic so `rr + c_in` cannot overflow when evaluating
    // the borrow predicate: `rr: u8` is in [0, 255] and `c_in as u16`
    // is in [0, 1], so `rr as u16 + c_in as u16 <= 256`, well within u16.
    // `u8::wrapping_sub` via `u16::wrapping_sub` + `as u8` then produces
    // the correct 8-bit result under two's-complement semantics.
    let sum = (rd as u16)
        .wrapping_sub(rr as u16)
        .wrapping_sub(c_in as u16);
    let result = sum as u8;
    let borrow = (rd as u16) < (rr as u16 + c_in as u16);
    // Overflow (V): (Rd7 & !Rr7 & !R7) | (!Rd7 & Rr7 & R7)
    let rd7 = rd & 0x80 != 0;
    let rr7 = rr & 0x80 != 0;
    let r7 = result & 0x80 != 0;
    let overflow = (rd7 && !rr7 && !r7) || (!rd7 && rr7 && r7);
    (result, borrow, overflow)
}

/// AVR half-borrow for 8-bit subtraction (bit 3 borrow-out).
///
/// Used by SUB / SUBI / SBC / SBCI / CP / CPC / CPI / NEG to set
/// SREG.H. Formula kept in the exact shape of the ATmega328P datasheet
/// §6.4.101 (SUB): `/Rd[3]·Rr[3] + Rr[3]·R[3] + R[3]·/Rd[3]`.
#[inline]
#[allow(clippy::nonminimal_bool)] // keep datasheet form
pub const fn half_borrow_sub_u8(rd: u8, rr: u8, result: u8) -> bool {
    let rd3 = (rd & 0x08) != 0;
    let rr3 = (rr & 0x08) != 0;
    let r3 = (result & 0x08) != 0;
    (!rd3 && rr3) || (rr3 && r3) || (r3 && !rd3)
}

// ---------------------------------------------------------------------------
// ARM Shift_C helpers (ARM ARM A5.2.2)
// ---------------------------------------------------------------------------
//
// Every ARM register-form shift returns `(result, carry_out)` where
// `carry_out` has a critical property:
//
//   **If shift amount == 0, C is preserved (unchanged from pre-state).**
//   **If shift amount >= 1, C is computed from the value being shifted.**
//
// These helpers encode that as `Option<bool>` — `None` means "C
// unchanged", `Some(c)` means "C = c". Callers (spec property checks)
// resolve `None` via `pre.apsr.c` to produce the expected post-state C.
//
// The 8-bit mask on `shift_amount` matches Thumb-16's register-form
// shifts which read the low byte of Rs as the shift count (ARM ARM
// A8.8.94 et al.).

/// ARM LSL (Logical Shift Left) with carry-out — `LSL_C(x, n)`.
///
/// Returns `(result, carry_out)`. `carry_out = None` iff
/// `shift_amount & 0xFF == 0`, in which case APSR.C is preserved per
/// ARM ARM. For `n = 32`, the carry-out is bit 0 of the original
/// value. For `n > 32`, both result and carry are 0.
#[inline]
pub const fn lsl_c_u32(value: u32, shift_amount: u32) -> (u32, Option<bool>) {
    let n = shift_amount & 0xFF;
    if n == 0 {
        (value, None)
    } else if n < 32 {
        let c_out = (value >> (32 - n)) & 1 != 0;
        (value << n, Some(c_out))
    } else if n == 32 {
        (0, Some(value & 1 != 0))
    } else {
        (0, Some(false))
    }
}

/// ARM LSR (Logical Shift Right) with carry-out — `LSR_C(x, n)`.
#[inline]
pub const fn lsr_c_u32(value: u32, shift_amount: u32) -> (u32, Option<bool>) {
    let n = shift_amount & 0xFF;
    if n == 0 {
        (value, None)
    } else if n < 32 {
        let c_out = (value >> (n - 1)) & 1 != 0;
        (value >> n, Some(c_out))
    } else if n == 32 {
        (0, Some(value >> 31 != 0))
    } else {
        (0, Some(false))
    }
}

/// ARM ASR (Arithmetic Shift Right) with carry-out — `ASR_C(x, n)`.
///
/// Result is sign-extended for `n >= 32`: either all-zeros (positive
/// input) or all-ones (negative input). Carry-out is bit 31 of the
/// original value when `n >= 32`.
#[inline]
pub const fn asr_c_u32(value: u32, shift_amount: u32) -> (u32, Option<bool>) {
    let n = shift_amount & 0xFF;
    if n == 0 {
        (value, None)
    } else if n < 32 {
        let signed = value as i32;
        let c_out = (signed >> (n - 1)) & 1 != 0;
        ((signed >> n) as u32, Some(c_out))
    } else {
        // Shift by >= 32: fill with sign bit.
        let sign = value >> 31 != 0;
        let result = if sign { 0xFFFF_FFFF } else { 0 };
        (result, Some(sign))
    }
}

/// ARM ROR (Rotate Right) with carry-out — `ROR_C(x, n)`.
///
/// For `shift_amount & 0xFF != 0`, the effective rotation is
/// `(shift_amount & 0xFF) & 31`. If the effective rotation is 0
/// (shift by a multiple of 32), the value is unchanged but the
/// carry-out is bit 31 of the value (matching ARM ARM). Otherwise
/// the carry-out is bit 31 of the rotated result, which equals
/// bit `(effective - 1)` of the original value.
#[inline]
pub const fn ror_c_u32(value: u32, shift_amount: u32) -> (u32, Option<bool>) {
    let n = shift_amount & 0xFF;
    if n == 0 {
        (value, None)
    } else {
        let effective = n & 31;
        if effective == 0 {
            // Rotation by a multiple of 32: value unchanged, C from bit 31.
            (value, Some(value >> 31 != 0))
        } else {
            let result = value.rotate_right(effective);
            (result, Some(result >> 31 != 0))
        }
    }
}

// ---------------------------------------------------------------------------
// Flag extraction
// ---------------------------------------------------------------------------

/// N and Z flags from a 32-bit result (ARM).
#[inline]
pub const fn nz_u32(result: u32) -> (bool, bool) {
    (result & 0x8000_0000 != 0, result == 0)
}

/// N and Z flags from an 8-bit result (AVR).
#[inline]
pub const fn nz_u8(result: u8) -> (bool, bool) {
    (result & 0x80 != 0, result == 0)
}

// ---------------------------------------------------------------------------
// Bit extraction (for encoding field decoders in specs)
// ---------------------------------------------------------------------------

/// Extract `width` bits starting at `lsb` from `value`.
#[inline]
pub const fn extract_bits(value: u32, lsb: u8, width: u8) -> u32 {
    let mask = if width >= 32 {
        !0u32
    } else {
        (1u32 << width) - 1
    };
    (value >> lsb) & mask
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_with_carry_u32_basic() {
        assert_eq!(add_with_carry_u32(1, 2, false), (3, false, false));
        assert_eq!(add_with_carry_u32(0xFFFF_FFFF, 1, false), (0, true, false));
        assert_eq!(
            add_with_carry_u32(0x7FFF_FFFF, 1, false),
            (0x8000_0000, false, true)
        );
    }

    #[test]
    fn add_with_carry_u32_carry_in() {
        assert_eq!(add_with_carry_u32(0, 0, true), (1, false, false));
        assert_eq!(add_with_carry_u32(0xFFFF_FFFF, 0, true), (0, true, false));
    }

    #[test]
    fn add_with_carry_u8_basic() {
        assert_eq!(add_with_carry_u8(1, 2, false), (3, false, false));
        assert_eq!(add_with_carry_u8(0xFF, 1, false), (0, true, false));
        assert_eq!(add_with_carry_u8(0x7F, 1, false), (0x80, false, true));
    }

    #[test]
    fn half_carry_add_u8_basic() {
        // 0x0F + 0x01 = 0x10 → half carry
        assert!(half_carry_add_u8(0x0F, 0x01, 0x10));
        // 0x07 + 0x08 = 0x0F → no half carry
        assert!(!half_carry_add_u8(0x07, 0x08, 0x0F));
    }

    #[test]
    fn nz_u32_basic() {
        assert_eq!(nz_u32(0), (false, true));
        assert_eq!(nz_u32(1), (false, false));
        assert_eq!(nz_u32(0x8000_0000), (true, false));
    }

    #[test]
    fn nz_u8_basic() {
        assert_eq!(nz_u8(0), (false, true));
        assert_eq!(nz_u8(0x80), (true, false));
    }

    #[test]
    fn extract_bits_basic() {
        assert_eq!(extract_bits(0xABCD_1234, 0, 4), 0x4);
        assert_eq!(extract_bits(0xABCD_1234, 4, 4), 0x3);
        assert_eq!(extract_bits(0xABCD_1234, 16, 16), 0xABCD);
    }

    #[test]
    fn sub_with_borrow_u8_basic() {
        // 10 - 3 = 7, no borrow, no overflow
        assert_eq!(sub_with_borrow_u8(10, 3, false), (7, false, false));
        // 0 - 1 = 0xFF, borrow (underflow), no signed overflow
        assert_eq!(sub_with_borrow_u8(0, 1, false), (0xFF, true, false));
        // 0x80 - 1 = 0x7F, no borrow, signed overflow (min_i8 - 1)
        assert_eq!(sub_with_borrow_u8(0x80, 1, false), (0x7F, false, true));
        // 0x7F - 0xFF = 0x80, borrow, signed overflow (max_i8 - (-1) wraps)
        assert_eq!(sub_with_borrow_u8(0x7F, 0xFF, false), (0x80, true, true));
    }

    #[test]
    fn sub_with_borrow_u8_carry_in() {
        // 5 - 3 - 1 = 1, no borrow
        assert_eq!(sub_with_borrow_u8(5, 3, true), (1, false, false));
        // 3 - 3 - 1 = -1 = 0xFF, borrow
        assert_eq!(sub_with_borrow_u8(3, 3, true), (0xFF, true, false));
    }

    #[test]
    fn half_borrow_sub_u8_basic() {
        // 0x10 - 0x01 = 0x0F → half borrow (bit 4 borrowed into bit 3)
        assert!(half_borrow_sub_u8(0x10, 0x01, 0x0F));
        // 0x20 - 0x10 = 0x10 → no half borrow (bit 3 is zero in all three)
        assert!(!half_borrow_sub_u8(0x20, 0x10, 0x10));
        // 0x08 - 0x00 = 0x08 → no half borrow
        assert!(!half_borrow_sub_u8(0x08, 0x00, 0x08));
    }

    // -----------------------------------------------------------------------
    // ARM shift helpers — canonical cases from ARM ARM A5.2.2
    // -----------------------------------------------------------------------

    #[test]
    fn lsl_c_u32_zero_shift_preserves_c() {
        // shift == 0 → C unchanged (None), value returned as-is.
        assert_eq!(lsl_c_u32(0xDEAD_BEEF, 0), (0xDEAD_BEEF, None));
        // shift byte 0x00 (low 8 bits) — upper bits of shift ignored.
        assert_eq!(lsl_c_u32(0xDEAD_BEEF, 0xFF00), (0xDEAD_BEEF, None));
    }

    #[test]
    fn lsl_c_u32_basic_shifts() {
        // shift 1: bit 31 becomes new C, value shifted left by 1.
        assert_eq!(lsl_c_u32(0x8000_0000, 1), (0, Some(true)));
        assert_eq!(lsl_c_u32(0x4000_0000, 1), (0x8000_0000, Some(false)));
        // shift 32: C = bit 0, result = 0.
        assert_eq!(lsl_c_u32(0x0000_0001, 32), (0, Some(true)));
        assert_eq!(lsl_c_u32(0x0000_0000, 32), (0, Some(false)));
        // shift > 32: C = 0, result = 0.
        assert_eq!(lsl_c_u32(0xFFFF_FFFF, 33), (0, Some(false)));
    }

    #[test]
    fn lsr_c_u32_canonical() {
        assert_eq!(lsr_c_u32(0xDEAD_BEEF, 0), (0xDEAD_BEEF, None));
        // shift 1: C = bit 0, result = value >> 1.
        assert_eq!(lsr_c_u32(0x0000_0001, 1), (0, Some(true)));
        assert_eq!(lsr_c_u32(0x0000_0002, 1), (1, Some(false)));
        // shift 32: C = bit 31, result = 0.
        assert_eq!(lsr_c_u32(0x8000_0000, 32), (0, Some(true)));
        assert_eq!(lsr_c_u32(0x7FFF_FFFF, 32), (0, Some(false)));
        // shift > 32: C = 0, result = 0.
        assert_eq!(lsr_c_u32(0xFFFF_FFFF, 33), (0, Some(false)));
    }

    #[test]
    fn asr_c_u32_sign_extend() {
        assert_eq!(asr_c_u32(0xDEAD_BEEF, 0), (0xDEAD_BEEF, None));
        // shift 1 on positive: normal right shift.
        assert_eq!(asr_c_u32(0x0000_0002, 1), (1, Some(false)));
        // shift 1 on negative: sign bit replicated.
        assert_eq!(asr_c_u32(0x8000_0000, 1), (0xC000_0000, Some(false)));
        // shift >= 32 on negative: all-ones, C = sign = 1.
        assert_eq!(asr_c_u32(0x8000_0000, 32), (0xFFFF_FFFF, Some(true)));
        assert_eq!(asr_c_u32(0x8000_0000, 100), (0xFFFF_FFFF, Some(true)));
        // shift >= 32 on positive: zero, C = sign = 0.
        assert_eq!(asr_c_u32(0x7FFF_FFFF, 32), (0, Some(false)));
    }

    #[test]
    fn ror_c_u32_rotation() {
        assert_eq!(ror_c_u32(0xDEAD_BEEF, 0), (0xDEAD_BEEF, None));
        // shift 1: bit 0 becomes bit 31.
        assert_eq!(ror_c_u32(0x0000_0001, 1), (0x8000_0000, Some(true)));
        assert_eq!(ror_c_u32(0x0000_0002, 1), (0x0000_0001, Some(false)));
        // shift & 31 == 0 but shift != 0: value unchanged, C = bit 31.
        assert_eq!(ror_c_u32(0x8000_0000, 32), (0x8000_0000, Some(true)));
        assert_eq!(ror_c_u32(0x4000_0000, 64), (0x4000_0000, Some(false)));
        // shift 8: byte rotation.
        assert_eq!(ror_c_u32(0x1234_5678, 8), (0x7812_3456, Some(false)));
    }

    #[test]
    fn shift_amount_byte_masking() {
        // Only the low 8 bits of `shift_amount` matter (ARM reads R[m]<7:0>).
        // shift_amount 0x100 → low byte == 0 → shift == 0 → C preserved.
        assert_eq!(lsl_c_u32(0xDEAD_BEEF, 0x100), (0xDEAD_BEEF, None));
        assert_eq!(lsr_c_u32(0xDEAD_BEEF, 0x100), (0xDEAD_BEEF, None));
        assert_eq!(asr_c_u32(0xDEAD_BEEF, 0x100), (0xDEAD_BEEF, None));
        assert_eq!(ror_c_u32(0xDEAD_BEEF, 0x100), (0xDEAD_BEEF, None));
    }
}
