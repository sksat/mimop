//! Spec sanity checker: validates that [`super::InstructionSpec`] data is
//! well-formed (field widths, operand indices, name parity) without
//! running proptest.
//!
//! Run at `#[test]` time in each SoC's test crate. Catches mistakes like
//! mismatched `operand_fields.len()` vs `operands.len()` or out-of-range
//! `Register { max }` values before they cause confusing runner failures.
//!
//! # Phase S-0 status
//!
//! Skeleton only: [`validate`] returns an empty error list. Full validation
//! is an S-1 deliverable (before the first real proptest runner starts
//! consuming specs, we need to reject malformed specs eagerly).

use super::InstructionSpec;

/// A single spec validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub spec_name: &'static str,
    pub message: String,
}

/// Validate a single spec. Returns a list of validation errors (empty = OK).
///
/// Phase S-0: stub.
pub fn validate<S>(_spec: &InstructionSpec<S>) -> Vec<ValidationError> {
    // Phase S-0: intentionally a no-op. The S-1 runner PoC will implement:
    //   1. encoding.operand_fields.len() <= operands.len()
    //      (leading N == N encoded, remaining == environment operands)
    //   2. For i in 0..encoding.operand_fields.len():
    //        operands[i].name == encoding.operand_fields[i].name
    //   3. For each OperandField with ranges [(lsb_k, width_k), ...]:
    //        every lsb_k + width_k <= 8 * encoding.width
    //        and ranges do not overlap.
    //   4. For OperandKind::Register { max } (encoded): max < (1 << total_width)
    //      where total_width = sum of the field's range widths.
    //   5. For OperandKind::Immediate { min, max }:
    //        min <= max, and for encoded operands max < (1 << total_width).
    Vec::new()
}
