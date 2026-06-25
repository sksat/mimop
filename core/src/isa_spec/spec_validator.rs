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

    // ---- 6a. encoding.base must fit in the declared encoding width ----
    //
    // A `width: 2` spec means a 16-bit instruction; setting bits above
    // bit 15 in `base` is a silent typo (the matcher's `pattern = base &
    // mask` happens to mask those bits off, but the spec author clearly
    // meant something specific by writing them, so a wrong value reached
    // a real spec). Catch it here.
    let total_bits = (spec.encoding.width as u32) * 8;
    let width_mask: u32 = if total_bits >= 32 {
        u32::MAX
    } else {
        (1u32 << total_bits) - 1
    };
    if spec.encoding.base & !width_mask != 0 {
        push(
            &mut errors,
            format!(
                "encoding.base = {:#010x} has bits set above the declared width \
                 ({} byte = {} bit); the spec author likely intended a wider \
                 encoding",
                spec.encoding.base, spec.encoding.width, total_bits
            ),
        );
    }

    // ---- 6b. operand names must be unique within a single spec ----
    //
    // A spec with `operands = [Rd, Rd, ...]` looks innocuous, but the
    // runner threads operand *values* by index, not name; reusing a
    // name silently breaks any consumer that looks the operand up by
    // name (e.g., `verify_match_entry_annotations`, `spec_doc`). The
    // typo case where one of the duplicates was supposed to be `Rn` /
    // `Rm` / etc. is what this catches.
    {
        use std::collections::HashMap;
        let mut first_seen: HashMap<&'static str, usize> =
            HashMap::with_capacity(spec.operands.len());
        for (i, op) in spec.operands.iter().enumerate() {
            if let Some(&prev_i) = first_seen.get(op.name) {
                push(
                    &mut errors,
                    format!(
                        "operand name '{}' is duplicated within the spec (first \
                         seen at index {prev_i}, repeated at index {i})",
                        op.name
                    ),
                );
            } else {
                first_seen.insert(op.name, i);
            }
        }
    }

    // (intentionally no MSB-first-ordering enforcement: existing
    // Thumb-32 modified-immediate / AVR split-encoding specs author
    // their bit ranges in mnemonic / encoding-table order rather than
    // strict high-to-low, and forcing a convention here would mass-
    // invalidate ~65 specs across RP2350 + AVR. The runner relies on
    // the spec author's documented MSB-first packing decision per
    // field via the `OperandField` doc comment, not on a structural
    // validator gate.)

    // ---- 6d. environment operands must be Immediate or Flag, not Register ----
    //
    // An "environment" operand is one beyond the encoded count
    // (`operands[i]` for `i >= operand_fields.len()`). The runner
    // generates its value but does not embed it in the instruction
    // word — it's a knob for `setup` (e.g. `init_Rn`, `init_apsr`,
    // `init_basepri`). Modelling such a knob as `Register { max }` is
    // a category mistake: the generated number isn't a register index,
    // it's a raw value to be planted into a pre-state field. The fix
    // is `Immediate { min, max }` or `Flag`.
    for def in spec.operands.iter().skip(n_encoded) {
        match def.kind {
            OperandKind::Register { .. } | OperandKind::RegisterExcluding { .. } => {
                push(
                    &mut errors,
                    format!(
                        "environment operand '{}' has Register/RegisterExcluding \
                         kind; env operands must be Immediate or Flag",
                        def.name
                    ),
                );
            }
            OperandKind::Immediate { .. } | OperandKind::Flag => {}
        }
    }

    // ---- 6c. encoding.base must not set bits inside operand-field positions ----
    //
    // The matcher derives `pattern = base & mask` where `mask` is the inverse
    // of all operand-field bits. If `base` accidentally has bits set in the
    // operand region, those bits are silently dropped (`pattern` ignores them)
    // and the runner's `setup` writes operand values via OR — meaning the
    // intended base bit is effectively *zero* in the emitted encoding, not the
    // value the spec author wrote. That's a silent bug; catch it here.
    let mut operand_mask: u32 = 0;
    for field in spec.encoding.operand_fields {
        for r in field.bits {
            // Build the mask of bits this operand field occupies. A
            // validator must never *panic* on a malformed spec — it reports
            // it — so every shift here is overflow-safe: `r.lsb` is a u8 that
            // a malformed spec can set well past 31, which would make a bare
            // `<< r.lsb` panic (debug) / wrap (release). A field that lies
            // outside the 32-bit word contributes no overlap bits; the
            // dedicated bit-range invariant is what flags the malformation.
            let range_mask: u32 = if r.width >= 32 {
                u32::MAX
            } else {
                let field = (1u32 << r.width) - 1;
                field.checked_shl(r.lsb as u32).unwrap_or(0)
            };
            operand_mask |= range_mask;
        }
    }
    let overlap = spec.encoding.base & operand_mask;
    if overlap != 0 {
        push(
            &mut errors,
            format!(
                "encoding.base = {:#010x} sets bits {:#010x} inside operand-field positions; \
                 those bits will be silently dropped by the matcher (mask = !{:#010x})",
                spec.encoding.base, overlap, operand_mask
            ),
        );
    }

    errors
}

// ---------------------------------------------------------------------------
// Set-level validator: spec name uniqueness across a match set
// ---------------------------------------------------------------------------

/// Set-level validator: report any spec name that appears more than once
/// in the slice. Each duplicate after the first occurrence is reported,
/// keyed to the earliest index where the name was seen.
///
/// Spec names are the human-readable identity used in diagnostics, error
/// messages, and the Markdown catalog ([`crate::isa_spec`] → testkit
/// `spec_doc`). A duplicate name is almost always a copy-paste typo and
/// makes a real failure ambiguous (which spec failed?). The matcher's
/// existing `validate_match_set` catches encoding ambiguity but does not
/// look at names — a Phase S-6 enhancement.
///
/// Returns an empty `Vec` if all names are unique.
pub fn validate_unique_spec_names<S>(specs: &[&InstructionSpec<S>]) -> Vec<ValidationError> {
    use std::collections::HashMap;
    let mut first_seen: HashMap<&'static str, usize> = HashMap::with_capacity(specs.len());
    let mut errors = Vec::new();
    for (i, s) in specs.iter().enumerate() {
        if let Some(&prev_i) = first_seen.get(s.name) {
            errors.push(ValidationError {
                spec_name: s.name,
                message: format!(
                    "duplicate spec name: also at index {prev_i} (this occurrence is at index {i})"
                ),
            });
        } else {
            first_seen.insert(s.name, i);
        }
    }
    errors
}

// ---------------------------------------------------------------------------
// Set-level validator: MatchEntry mask_pattern self-consistency
// ---------------------------------------------------------------------------

/// Phase S-4 (a) follow-up: assert that every `MatchEntry`'s embedded
/// `mask_pattern` agrees bit-for-bit with the one derived from its own
/// `spec.encoding`.
///
/// The `match_entry*` const-fn constructors in `super::matcher` always
/// populate `mask_pattern` via `EncodingMaskPattern::from_encoding`, so
/// in practice this is a tautology — unless someone hand-builds a
/// `MatchEntry { ... }` literal (typical for tests) and supplies a
/// mismatched value, in which case the matcher's prepared form silently
/// diverges from `match_word`'s on-the-fly recompute. That divergence
/// is exactly the class of bug this gate catches.
///
/// Returns one error per inconsistent entry.
pub fn validate_match_entry_mask_pattern_consistency<S>(
    entries: &[super::matcher::MatchEntry<S>],
) -> Vec<ValidationError> {
    let mut errors = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let recomputed = super::matcher::EncodingMaskPattern::from_encoding(&e.spec.encoding);
        let stored = &e.mask_pattern;
        if stored.width != recomputed.width
            || stored.mask != recomputed.mask
            || stored.pattern != recomputed.pattern
        {
            errors.push(ValidationError {
                spec_name: e.spec.name,
                message: format!(
                    "entry[{i}] mask_pattern drift: stored = (width={}, mask={:#010x}, \
                     pattern={:#010x}), recomputed = (width={}, mask={:#010x}, \
                     pattern={:#010x}). MatchEntry literal must use a constructor or \
                     keep the embedded mask_pattern in sync with spec.encoding.",
                    stored.width,
                    stored.mask,
                    stored.pattern,
                    recomputed.width,
                    recomputed.mask,
                    recomputed.pattern
                ),
            });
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
        BitRange, Encoding, InstructionSpec, OperandDef, OperandField, Property, PropertyCheck,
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

    // --- New Phase S-6 invariants ---

    /// `encoding.base` setting a bit inside an operand-field position is a
    /// silent bug (the matcher derives `pattern = base & mask` which clears
    /// those bits). Detect it.
    #[test]
    fn base_overlapping_operand_bits_errors() {
        // ADDS-like encoding with operand bits at [0..3] / [3..6] / [6..9].
        // Set bit 1 (which belongs to Rd) in `base` — silent bug.
        const BAD_ENCODING: Encoding = Encoding {
            base: 0x1800 | (1 << 1),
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
        let spec = InstructionSpec::<DummyState> {
            name: "bad_base",
            encoding: BAD_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("inside operand-field positions")),
            "{:?}",
            errors
        );
    }

    /// Sanity: a clean spec passes the new `base & operand_mask` check.
    #[test]
    fn well_formed_base_does_not_trigger_overlap_check() {
        let spec = InstructionSpec::<DummyState> {
            name: "well_formed",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let errors = validate(&spec);
        assert!(
            !errors
                .iter()
                .any(|e| e.message.contains("inside operand-field positions")),
            "{:?}",
            errors
        );
    }

    /// Regression: a malformed spec whose operand field sits past the
    /// 32-bit word (`lsb >= 32`) must be *reported*, never panic the
    /// validator. Invariant 3+4 flags the out-of-range field, but execution
    /// accumulates and continues to the base-overlap pass, which built
    /// `operand_mask` with a bare `<< r.lsb` — `<< 40` panics in debug.
    /// `checked_shl` keeps the pass report-only so the proper error survives.
    #[test]
    fn out_of_range_operand_lsb_is_reported_not_panicked() {
        const MALFORMED_ENCODING: Encoding = Encoding {
            base: 0x1800,
            width: 2, // 16-bit instruction
            operand_fields: &[OperandField {
                name: "Rd",
                bits: &[BitRange { lsb: 40, width: 3 }], // far past the word
            }],
        };
        let spec = InstructionSpec::<DummyState> {
            name: "malformed_lsb",
            encoding: MALFORMED_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        // Must not panic; must surface the out-of-range field.
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("exceeds encoding width")),
            "out-of-range operand field must be reported, not panic: {errors:?}"
        );
    }

    /// `validate_unique_spec_names` flags duplicates and reports the
    /// earliest index of the offending name.
    #[test]
    fn unique_names_flags_duplicate_with_first_index() {
        let spec = InstructionSpec::<DummyState> {
            name: "ADD",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let other = InstructionSpec::<DummyState> {
            name: "SUB",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        // Order: ADD(0), SUB(1), ADD(2) — duplicate of index 0 at index 2.
        let specs = [&spec, &other, &spec];
        let errors = validate_unique_spec_names(&specs);
        assert_eq!(errors.len(), 1, "{:?}", errors);
        assert_eq!(errors[0].spec_name, "ADD");
        assert!(
            errors[0].message.contains("index 0") && errors[0].message.contains("index 2"),
            "{:?}",
            errors
        );
    }

    /// Sanity: all-unique input produces no errors.
    #[test]
    fn unique_names_accepts_distinct_specs() {
        let spec_a = InstructionSpec::<DummyState> {
            name: "A",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let spec_b = InstructionSpec::<DummyState> {
            name: "B",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let _ = PropertyCheck::<DummyState>::PcAdvanceBytes(2); // silence import
        let _ = Property::<DummyState> {
            name: "no-op",
            check: PropertyCheck::PcAdvanceBytes(2),
        };
        let specs = [&spec_a, &spec_b];
        let errors = validate_unique_spec_names(&specs);
        assert!(errors.is_empty(), "{:?}", errors);
    }

    // -- mask_pattern self-consistency (Phase S-4 (a) follow-up) ----------

    /// Entries constructed via the const-fn constructors are tautologically
    /// consistent — they call `from_encoding` themselves.
    #[test]
    fn mask_pattern_consistent_for_constructed_entry() {
        use super::super::matcher::{MatchEntry, match_entry};
        let spec: &'static InstructionSpec<DummyState> = Box::leak(Box::new(InstructionSpec {
            name: "X",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        }));
        let entries: [MatchEntry<DummyState>; 1] = [match_entry(spec)];
        let errors = validate_match_entry_mask_pattern_consistency(&entries);
        assert!(errors.is_empty(), "{:?}", errors);
    }

    // -- new per-spec invariants (S-4 (a) follow-up) -----------------------

    /// `encoding.base` setting bits above the declared width is flagged.
    #[test]
    fn base_above_declared_width_errors() {
        // width = 2 (16-bit) but base sets bit 16 → caught.
        const BAD_ENCODING: Encoding = Encoding {
            base: 0x0001_1800,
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
        let spec = InstructionSpec::<DummyState> {
            name: "bad_width",
            encoding: BAD_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("above the declared width")),
            "{:?}",
            errors
        );
    }

    /// Duplicate operand names within a single spec are flagged.
    #[test]
    fn duplicate_operand_name_within_spec_errors() {
        // Two operands named "Rd" (the second was meant to be Rn).
        const BAD_OPS: &[OperandDef] = &[
            OperandDef {
                name: "Rd",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rd",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rm",
                kind: OperandKind::Register { max: 7 },
            },
        ];
        // Use an encoding where the second operand_field name also says
        // "Rd" so the name-parity check (invariant 2) does not fire and
        // mask the duplicate-name diagnosis.
        const BAD_ENCODING: Encoding = Encoding {
            base: 0x1800,
            width: 2,
            operand_fields: &[
                OperandField {
                    name: "Rd",
                    bits: &[BitRange { lsb: 0, width: 3 }],
                },
                OperandField {
                    name: "Rd",
                    bits: &[BitRange { lsb: 3, width: 3 }],
                },
                OperandField {
                    name: "Rm",
                    bits: &[BitRange { lsb: 6, width: 3 }],
                },
            ],
        };
        let spec = InstructionSpec::<DummyState> {
            name: "dup_name",
            encoding: BAD_ENCODING,
            operands: BAD_OPS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("duplicated within the spec")),
            "{:?}",
            errors
        );
    }

    /// Env operands (trailing, beyond the encoded count) typed as
    /// Register/RegisterExcluding are category-mistakes: env values
    /// are not register indices.
    #[test]
    fn env_operand_register_kind_errors() {
        // 1 encoded operand (Rd at bits [2:0]) + 1 env operand named
        // "init_Rn" that wrongly says it's a Register.
        const ENCODING: Encoding = Encoding {
            base: 0x1800,
            width: 2,
            operand_fields: &[OperandField {
                name: "Rd",
                bits: &[BitRange { lsb: 0, width: 3 }],
            }],
        };
        const BAD_OPS: &[OperandDef] = &[
            OperandDef {
                name: "Rd",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "init_Rn",
                // Wrong: env operands cannot be Register.
                kind: OperandKind::Register { max: 12 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "env_reg",
            encoding: ENCODING,
            operands: BAD_OPS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        };
        let errors = validate(&spec);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("env operands must be Immediate or Flag")),
            "{:?}",
            errors
        );
    }

    /// A hand-built `MatchEntry` literal that supplies a wrong mask_pattern
    /// must be flagged.
    #[test]
    fn mask_pattern_drift_reported() {
        use super::super::matcher::{EncodingMaskPattern, MatchEntry};
        let spec: &'static InstructionSpec<DummyState> = Box::leak(Box::new(InstructionSpec {
            name: "X",
            encoding: OK_ENCODING,
            operands: OK_OPERANDS,
            setup: setup_noop,
            execute: exec_noop,
            properties: &[],
        }));
        // Wrong mask_pattern: forced to all-ones, which cannot agree with
        // the OK_ENCODING-derived value.
        let bad: [MatchEntry<DummyState>; 1] = [MatchEntry {
            spec,
            guard: None,
            annotations: &[],
            mask_pattern: EncodingMaskPattern {
                width: 99,
                mask: u32::MAX,
                pattern: u32::MAX,
            },
        }];
        let errors = validate_match_entry_mask_pattern_consistency(&bad);
        assert_eq!(errors.len(), 1, "{:?}", errors);
        assert!(errors[0].message.contains("mask_pattern drift"));
    }
}
