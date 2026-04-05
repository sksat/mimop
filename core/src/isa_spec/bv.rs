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
}
