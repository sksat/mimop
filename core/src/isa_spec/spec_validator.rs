//! Spec sanity checker: validates that [`super::InstructionSpec`] data is
//! well-formed (field widths, operand indices, name parity) without
//! running proptest.
//!
//! Run at `#[test]` time in each SoC's test crate. Catches mistakes like
//! mismatched `operand_fields.len()` vs `operands.len()` or out-of-range
//! `Register { max }` values before they cause confusing runner failures.

use super::{InstructionSpec, OperandKind};

/// A single spec validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub spec_name: &'static str,
    pub message: String,
}

/// Validate a single spec. Returns a list of validation errors (empty = OK).
///
/// Checked invariants (matching the doc comment on
/// [`super::InstructionSpec`]):
///
/// 1. `encoding.operand_fields.len() <= operands.len()` — the leading
///    `N` operands are the encoded ones; any trailing operands are
///    environment-only.
/// 2. `operands[i].name == encoding.operand_fields[i].name` for every
///    encoded operand. Catches accidental reordering.
/// 3. For each [`super::OperandField`], every `lsb + width <= 8 * encoding.width`
///    and its bit ranges do not overlap each other.
/// 4. Bit ranges across different fields do not overlap each other
///    (a bit is owned by at most one operand).
/// 5. For `OperandKind::Register { max }` on an encoded operand,
///    `max < (1 << total_width)` where `total_width` is the sum of the
///    corresponding field's range widths. For `Immediate { min, max }`,
///    `min <= max`, and (for encoded operands) `max < (1 << total_width)`.
///
/// # Example
///
/// ```ignore
/// let errors = essiun_core::isa_spec::spec_validator::validate(&ADDS_REG3);
/// assert!(errors.is_empty(), "{:?}", errors);
/// ```
pub fn validate<S>(spec: &InstructionSpec<S>) -> Vec<ValidationError> {
    let mut errors = Vec::new();
    let name = spec.name;

    let push = |errors: &mut Vec<ValidationError>, msg: String| {
        errors.push(ValidationError {
            spec_name: name,
            message: msg,
        });
    };

    // ---- 1. encoded operand count <= total operand count ----
    let n_encoded = spec.encoding.operand_fields.len();
    if n_encoded > spec.operands.len() {
        push(
            &mut errors,
            format!(
                "encoding.operand_fields.len()={} exceeds operands.len()={}",
                n_encoded,
                spec.operands.len()
            ),
        );
        // Bail out: remaining checks would index out-of-bounds.
        return errors;
    }

    // ---- 2. name parity for encoded operands ----
    for (i, field) in spec.encoding.operand_fields.iter().enumerate() {
        let def = &spec.operands[i];
        if field.name != def.name {
            push(
                &mut errors,
                format!(
                    "operands[{}].name='{}' does not match encoding.operand_fields[{}].name='{}'",
                    i, def.name, i, field.name
                ),
            );
        }
    }

    // ---- 3 + 4. bit range sanity and no-overlap across all fields ----
    let max_bit = (spec.encoding.width as u32) * 8;
    // Flat list of (field_index, range_index, lsb, width) for cross-field
    // overlap detection.
    let mut all_ranges: Vec<(usize, usize, u8, u8)> = Vec::new();

    for (fi, field) in spec.encoding.operand_fields.iter().enumerate() {
        for (ri, range) in field.bits.iter().enumerate() {
            if range.width == 0 {
                push(
                    &mut errors,
                    format!("field '{}' range {} has zero width", field.name, ri),
                );
                continue;
            }
            let end = range.lsb as u32 + range.width as u32;
            if end > max_bit {
                push(
                    &mut errors,
                    format!(
                        "field '{}' range {} (lsb={}, width={}) exceeds encoding width of {} bits",
                        field.name, ri, range.lsb, range.width, max_bit
                    ),
                );
                continue;
            }
            all_ranges.push((fi, ri, range.lsb, range.width));
        }
    }

    // Cross-range overlap: any two bit ranges whose [lsb, lsb+width) windows
    // intersect must belong to the same operand? No — the spec says every
    // bit is owned by at most one operand, so *any* overlap is an error.
    for a in 0..all_ranges.len() {
        for b in (a + 1)..all_ranges.len() {
            let (fa, ra, la, wa) = all_ranges[a];
            let (fb, rb, lb, wb) = all_ranges[b];
            let a_end = la as u32 + wa as u32;
            let b_end = lb as u32 + wb as u32;
            let overlap = (la as u32) < b_end && (lb as u32) < a_end;
            if overlap {
                let field_a = spec.encoding.operand_fields[fa].name;
                let field_b = spec.encoding.operand_fields[fb].name;
                if fa == fb {
                    push(
                        &mut errors,
                        format!(
                            "field '{}' ranges {} and {} overlap within the same operand",
                            field_a, ra, rb
                        ),
                    );
                } else {
                    push(
                        &mut errors,
                        format!(
                            "fields '{}' and '{}' have overlapping bit ranges",
                            field_a, field_b
                        ),
                    );
                }
            }
        }
    }

    // ---- 5. operand domain widths vs encoded field widths ----
    for (i, field) in spec.encoding.operand_fields.iter().enumerate() {
        let def = &spec.operands[i];
        let total_width: u32 = field.bits.iter().map(|r| r.width as u32).sum();
        if total_width == 0 || total_width > 64 {
            // If total_width is 0, range-check errors above already fired.
            // If it's >64 we can't build a sane mask; skip.
            continue;
        }
        let max_repr: u64 = if total_width == 64 {
            u64::MAX
        } else {
            (1u64 << total_width) - 1
        };
        match def.kind {
            OperandKind::Register { max } => {
                if (max as u64) > max_repr {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' Register{{ max: {} }} exceeds {}-bit field capacity {}",
                            def.name, max, total_width, max_repr
                        ),
                    );
                }
            }
            OperandKind::RegisterExcluding { max, excluded_mask } => {
                // The u32 exclusion mask can only express registers 0..=31;
                // a larger max would make `excluded_mask >> value` overflow
                // (debug panic) in the matcher/generator.
                if max > 31 {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' RegisterExcluding{{ max: {} }} exceeds the \
                             u32 exclusion-mask range (max must be <= 31)",
                            def.name, max
                        ),
                    );
                }
                if (max as u64) > max_repr {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' RegisterExcluding{{ max: {} }} exceeds \
                             {}-bit field capacity {}",
                            def.name, max, total_width, max_repr
                        ),
                    );
                }
                // Exclusion bits above `max` are dead weight (likely a typo).
                let in_range_mask = if max >= 31 {
                    u32::MAX
                } else {
                    (1u32 << (max + 1)) - 1
                };
                if excluded_mask & !in_range_mask != 0 {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' RegisterExcluding excluded_mask {:#x} has bits \
                             above max {}",
                            def.name, excluded_mask, max
                        ),
                    );
                }
                // The domain must not be empty.
                if excluded_mask & in_range_mask == in_range_mask {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' RegisterExcluding excludes every register in \
                             0..={} (empty domain)",
                            def.name, max
                        ),
                    );
                }
            }
            OperandKind::Immediate { min, max } => {
                if min > max {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' Immediate{{ min: {}, max: {} }} has min > max",
                            def.name, min, max
                        ),
                    );
                }
                if max > max_repr {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' Immediate{{ max: {} }} exceeds {}-bit field capacity {}",
                            def.name, max, total_width, max_repr
                        ),
                    );
                }
            }
            OperandKind::Flag => {
                if total_width != 1 {
                    push(
                        &mut errors,
                        format!(
                            "operand '{}' Flag encoded in a {}-bit field (expected 1)",
                            def.name, total_width
                        ),
                    );
                }
            }
        }
    }

    // Environment operands (trailing, not encoded) only need min <= max.
    for def in spec.operands.iter().skip(n_encoded) {
        if let OperandKind::Immediate { min, max } = def.kind
            && min > max
        {
            push(
                &mut errors,
                format!(
                    "environment operand '{}' Immediate{{ min: {}, max: {} }} has min > max",
                    def.name, min, max
                ),
            );
        }
    }

    errors
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::MockBus;
    use crate::isa_spec::{
        BitRange, Encoding, InstructionSpec, OperandDef, OperandField, Property,
    };

    // A minimal well-formed spec over an opaque state type, used as the
    // baseline: each test tweaks one field to trigger one specific error.
    #[derive(Clone, Debug)]
    struct DummyState;

    fn setup_noop(_s: &mut DummyState, _b: &mut MockBus, _o: &[u64]) {}
    fn exec_noop(_s: &mut DummyState, _b: &mut MockBus) {}

    const OK_ENCODING: Encoding = Encoding {
        base: 0x1800,
        width: 2,
        operand_fields: &[
            OperandField {
                name: "Rd",
                bits: &[BitRange { lsb: 0, width: 3 }],
            },
            OperandField {
                name: "Rn",
                bits: &[BitRange { lsb: 3, width: 3 }],
            },
            OperandField {
                name: "Rm",
                bits: &[BitRange { lsb: 6, width: 3 }],
            },
        ],
    };

    const OK_OPERANDS: &[OperandDef] = &[
        OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 7 },
        },
        OperandDef {
            name: "Rn",
            kind: OperandKind::Register { max: 7 },
        },
        OperandDef {
            name: "Rm",
            kind: OperandKind::Register { max: 7 },
        },
        OperandDef {
            name: "init",
            kind: OperandKind::Immediate {
                min: 0,
                max: u32::MAX as u64,
            },
        },
    ];

    const OK_PROPERTIES: &[Property<DummyState>] = &[];

    fn ok_spec() -> InstructionSpec<DummyState> {
        InstructionSpec {
            name: "OK_SPEC",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        }
    }

    #[test]
    fn well_formed_spec_has_no_errors() {
        let errors = validate(&ok_spec());
        assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
    }

    #[test]
    fn encoded_operand_count_exceeds_total_errors() {
        const EXTRA_FIELD_ENCODING: Encoding = Encoding {
            base: 0,
            width: 2,
            operand_fields: &[
                OperandField {
                    name: "A",
                    bits: &[BitRange { lsb: 0, width: 2 }],
                },
                OperandField {
                    name: "B",
                    bits: &[BitRange { lsb: 2, width: 2 }],
                },
            ],
        };
        const ONE_OPERAND: &[OperandDef] = &[OperandDef {
            name: "A",
            kind: OperandKind::Register { max: 3 },
        }];
        let spec = InstructionSpec::<DummyState> {
            name: "TOO_MANY_FIELDS",
            encoding: EXTRA_FIELD_ENCODING,
            operands: ONE_OPERAND,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].message.contains("exceeds operands.len()"),
            "{}",
            errors[0].message
        );
    }

    #[test]
    fn name_parity_mismatch_errors() {
        const BAD_OPERANDS: &[OperandDef] = &[
            OperandDef {
                name: "wrong_name", // mismatches "Rd"
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rn",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rm",
                kind: OperandKind::Register { max: 7 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "NAME_MISMATCH",
            encoding: OK_ENCODING,
            operands: BAD_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("does not match"));
    }

    #[test]
    fn bit_range_exceeds_encoding_width_errors() {
        const BAD_ENCODING: Encoding = Encoding {
            base: 0,
            width: 2, // 16 bits
            operand_fields: &[OperandField {
                name: "A",
                bits: &[BitRange { lsb: 14, width: 4 }], // reaches bit 18 — out of range
            }],
        };
        const A_OPERAND: &[OperandDef] = &[OperandDef {
            name: "A",
            kind: OperandKind::Register { max: 3 },
        }];
        let spec = InstructionSpec::<DummyState> {
            name: "RANGE_OVERFLOW",
            encoding: BAD_ENCODING,
            operands: A_OPERAND,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("exceeds encoding width")),
            "{:?}",
            errors
        );
    }

    #[test]
    fn cross_field_overlap_errors() {
        const OVERLAP_ENCODING: Encoding = Encoding {
            base: 0,
            width: 2,
            operand_fields: &[
                OperandField {
                    name: "A",
                    bits: &[BitRange { lsb: 0, width: 4 }], // bits 0-3
                },
                OperandField {
                    name: "B",
                    bits: &[BitRange { lsb: 3, width: 4 }], // bits 3-6, overlaps bit 3
                },
            ],
        };
        const AB_OPERANDS: &[OperandDef] = &[
            OperandDef {
                name: "A",
                kind: OperandKind::Register { max: 15 },
            },
            OperandDef {
                name: "B",
                kind: OperandKind::Register { max: 15 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "OVERLAP",
            encoding: OVERLAP_ENCODING,
            operands: AB_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("overlapping bit ranges")),
            "{:?}",
            errors
        );
    }

    #[test]
    fn register_max_exceeds_field_capacity_errors() {
        const BAD_OPERANDS: &[OperandDef] = &[
            OperandDef {
                name: "Rd",
                kind: OperandKind::Register { max: 31 }, // needs 5 bits; field is 3 bits
            },
            OperandDef {
                name: "Rn",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rm",
                kind: OperandKind::Register { max: 7 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "REG_TOO_BIG",
            encoding: OK_ENCODING,
            operands: BAD_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("exceeds 3-bit field capacity")),
            "{:?}",
            errors
        );
    }

    #[test]
    fn register_excluding_max_above_mask_range_errors() {
        // max > 31 cannot be expressed in the u32 exclusion mask — the
        // matcher/generator shifts would overflow (code-review-gpt P2).
        const BAD_OPERANDS: &[OperandDef] = &[
            OperandDef {
                name: "Rd",
                kind: OperandKind::RegisterExcluding {
                    max: 32,
                    excluded_mask: 1 << 13,
                },
            },
            OperandDef {
                name: "Rn",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rm",
                kind: OperandKind::Register { max: 7 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "REX_TOO_BIG",
            encoding: OK_ENCODING,
            operands: BAD_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("max must be <= 31")),
            "{:?}",
            errors
        );
    }

    #[test]
    fn immediate_min_gt_max_errors() {
        const BAD_OPERANDS: &[OperandDef] = &[
            OperandDef {
                name: "Rd",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rn",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rm",
                kind: OperandKind::Register { max: 7 },
            },
            // Environment operand with min > max
            OperandDef {
                name: "bad_env",
                kind: OperandKind::Immediate { min: 100, max: 10 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "BAD_ENV",
            encoding: OK_ENCODING,
            operands: BAD_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert!(
            errors.iter().any(|e| e.message.contains("min > max")),
            "{:?}",
            errors
        );
    }

    #[test]
    fn split_operand_field_ok() {
        // AVR ADD r's layout: bit 9 (r[4]) + bits [3:0] (r[3:0]).
        const AVR_ADD_ENCODING: Encoding = Encoding {
            base: 0x0C00,
            width: 2,
            operand_fields: &[
                OperandField {
                    name: "d",
                    bits: &[BitRange { lsb: 4, width: 5 }],
                },
                OperandField {
                    name: "r",
                    bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
                },
            ],
        };
        const AVR_OPERANDS: &[OperandDef] = &[
            OperandDef {
                name: "d",
                kind: OperandKind::Register { max: 31 },
            },
            OperandDef {
                name: "r",
                kind: OperandKind::Register { max: 31 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "AVR_ADD",
            encoding: AVR_ADD_ENCODING,
            operands: AVR_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: OK_PROPERTIES,
        };
        let errors = validate(&spec);
        assert!(errors.is_empty(), "{:?}", errors);
    }
}
