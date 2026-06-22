//! Phase S-6: Markdown / plain-text generator for `InstructionSpec<S>`.
//!
//! Walks the spec tree (name + encoding + operands + properties) and
//! produces a human-readable summary so the spec catalog can be exposed
//! to readers who do not want to read Rust `const` literals.
//!
//! Two entry points:
//!
//! - [`format_spec_md`] formats a single spec.
//! - [`format_spec_family_md`] formats a slice of specs under a heading,
//!   producing the kind of output suitable for snapshotting per-family.
//!
//! The output is stable and ASCII-clean (no locale-dependent formatting),
//! so consumers can snapshot it without per-host drift.
//!
//! # What lives where in the rendered output
//!
//! - **Heading**: `spec.name` (`### {name}`).
//! - **Encoding**: `base` (hex, width matching `width` bytes) and the
//!   instruction width in bytes. Mask is derived implicitly from the
//!   operand-field bit ranges; we surface the operand bit positions in
//!   the operand list rather than printing a redundant mask line.
//! - **Operands**: each entry shows the operand name, encoded bit range
//!   (or "env" for environment operands), and the semantic kind
//!   (`Register { max }`, `Immediate { min, max }`, etc.) rendered in a
//!   reader-friendly form.
//! - **Properties**: bullet list of `Property::name` strings — these are
//!   the human-readable invariants written by the spec author.
//!
//! Property *check* implementations (function pointers, custom
//! closures) are intentionally not rendered: their semantics are
//! captured by the `name` field, and the spec runner is responsible
//! for verifying them.

use core::fmt::Write;

use essiun_core::isa_spec::{BitRange, InstructionSpec, OperandKind};

/// Format the bit ranges of one `OperandField` as `[hi:lo]` slices,
/// joined with `,` (MSB-first).
fn format_bit_ranges(bits: &[BitRange]) -> String {
    if bits.is_empty() {
        return "<no bits>".to_string();
    }
    bits.iter()
        .map(|b| {
            if b.width == 1 {
                format!("[{}]", b.lsb)
            } else {
                format!("[{}:{}]", b.lsb + b.width - 1, b.lsb)
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Format an `OperandKind` for human reading.
///
/// `Register { max: 12 }` -> `Register r0..=r12`
/// `RegisterExcluding { max: 14, excluded_mask: 0x2000 }`
///                                            -> `Register r0..=r14 excluding {r13}`
/// `Immediate { min: 0, max: 31 }` -> `Immediate 0..=31`
/// `Flag` -> `Flag (0 or 1)`
fn format_operand_kind(kind: &OperandKind) -> String {
    match kind {
        OperandKind::Register { max } => format!("Register r0..=r{max}"),
        OperandKind::RegisterExcluding { max, excluded_mask } => {
            let mut excluded: Vec<String> = Vec::new();
            for i in 0..=*max {
                if (excluded_mask >> i) & 1 == 1 {
                    excluded.push(format!("r{i}"));
                }
            }
            if excluded.is_empty() {
                format!("Register r0..=r{max}")
            } else {
                format!("Register r0..=r{max} excluding {{{}}}", excluded.join(","))
            }
        }
        OperandKind::Immediate { min, max } => {
            // Print decimal for small ranges, hex for large.
            if *max <= 32 {
                format!("Immediate {min}..={max}")
            } else {
                format!("Immediate 0x{min:X}..=0x{max:X}")
            }
        }
        OperandKind::Flag => "Flag (0 or 1)".to_string(),
    }
}

/// Format a single spec as Markdown.
///
/// Output shape:
///
/// ```text
/// ### {name}
///
/// - **Encoding**: width={N} byte, base=`0x...`
/// - **Operands**:
///   - `Rd` (bits [2:0]): Register r0..=r7
///   - `Rn` (env): Register r0..=r7
/// - **Properties**:
///   - Rd == ...
///   - N flag matches result bit 31
/// ```
pub fn format_spec_md<S: 'static>(spec: &InstructionSpec<S>) -> String {
    let mut out = String::new();
    let hex_width = (spec.encoding.width as usize) * 2;

    writeln!(&mut out, "### {}", spec.name).unwrap();
    writeln!(&mut out).unwrap();
    writeln!(
        &mut out,
        "- **Encoding**: width={} byte, base=`0x{:0width$X}`",
        spec.encoding.width,
        spec.encoding.base,
        width = hex_width,
    )
    .unwrap();

    if !spec.operands.is_empty() {
        writeln!(&mut out, "- **Operands**:").unwrap();
        let encoded_count = spec.encoding.operand_fields.len();
        for (i, op) in spec.operands.iter().enumerate() {
            let bits_info = if i < encoded_count {
                format!(
                    " (bits {})",
                    format_bit_ranges(spec.encoding.operand_fields[i].bits)
                )
            } else {
                " (env)".to_string()
            };
            writeln!(
                &mut out,
                "  - `{}`{}: {}",
                op.name,
                bits_info,
                format_operand_kind(&op.kind),
            )
            .unwrap();
        }
    }

    if !spec.properties.is_empty() {
        writeln!(&mut out, "- **Properties**:").unwrap();
        for p in spec.properties {
            writeln!(&mut out, "  - {}", p.name).unwrap();
        }
    }

    writeln!(&mut out).unwrap();
    out
}

/// Format a slice of specs as one Markdown section under `family_heading`.
///
/// Used for per-family snapshot tests: one snapshot file per family,
/// regenerated when specs change. The heading uses level 2 (`##`) so
/// individual specs (level 3, `###`) nest under it naturally.
pub fn format_spec_family_md<S: 'static>(
    family_heading: &str,
    specs: &[&InstructionSpec<S>],
) -> String {
    let mut out = String::new();
    writeln!(&mut out, "## {family_heading}").unwrap();
    writeln!(&mut out).unwrap();
    writeln!(&mut out, "{} spec(s).", specs.len()).unwrap();
    writeln!(&mut out).unwrap();
    for spec in specs {
        out.push_str(&format_spec_md(spec));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::bus::MockBus;
    use essiun_core::isa_spec::{Encoding, OperandDef, OperandField, Property, PropertyCheck};

    // Tiny dummy spec exercising every renderable feature:
    // - encoded operand with a single bit range
    // - encoded operand with a split bit range
    // - environment operand (Register)
    // - environment operand (Immediate, large)
    // - one property

    type S = u32;

    fn dummy_setup(_: &mut S, _: &mut MockBus, _: &[u64]) {}
    fn dummy_execute(_: &mut S, _: &mut MockBus) {}
    fn dummy_check(_: &S, _: &S, _: &[u64]) -> Result<(), essiun_core::isa_spec::PropFailure> {
        Ok(())
    }

    const TEST_FIELDS: &[OperandField] = &[
        OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 4, width: 1 }, BitRange { lsb: 9, width: 3 }],
        },
    ];

    const TEST_OPERANDS: &[OperandDef] = &[
        OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 7 },
        },
        OperandDef {
            name: "Rm",
            kind: OperandKind::RegisterExcluding {
                max: 14,
                excluded_mask: 1 << 13,
            },
        },
        OperandDef {
            name: "init_imm",
            kind: OperandKind::Immediate {
                min: 0,
                max: 0xFFFF,
            },
        },
        OperandDef {
            name: "carry_in",
            kind: OperandKind::Flag,
        },
    ];

    const TEST_PROPERTIES: &[Property<S>] = &[
        Property {
            name: "Rd == pre.Rd + pre.Rm + carry_in",
            check: PropertyCheck::Custom(dummy_check),
        },
        Property {
            name: "PC advances by 2",
            check: PropertyCheck::PcAdvanceBytes(2),
        },
    ];

    pub const TEST_SPEC: InstructionSpec<S> = InstructionSpec {
        name: "ADC (test fixture)",
        encoding: Encoding {
            base: 0x4140,
            width: 2,
            operand_fields: TEST_FIELDS,
        },
        operands: TEST_OPERANDS,
        setup: dummy_setup,
        execute: dummy_execute,
        properties: TEST_PROPERTIES,
    };

    #[test]
    fn renders_all_renderable_features() {
        let md = format_spec_md(&TEST_SPEC);
        // Heading
        assert!(md.contains("### ADC (test fixture)"));
        // Encoding line (width=2 byte ⇒ 4 hex digits in base)
        assert!(md.contains("base=`0x4140`"));
        assert!(md.contains("width=2 byte"));
        // Encoded operand with single-range bits
        assert!(md.contains("`Rd` (bits [2:0]): Register r0..=r7"));
        // Encoded operand with split range, MSB-first join
        assert!(md.contains("`Rm` (bits [4],[11:9]):"));
        assert!(md.contains("excluding {r13}"));
        // Environment operand (Immediate, hex because > 32)
        assert!(md.contains("`init_imm` (env): Immediate 0x0..=0xFFFF"));
        // Environment operand (Flag)
        assert!(md.contains("`carry_in` (env): Flag (0 or 1)"));
        // Properties
        assert!(md.contains("- **Properties**:"));
        assert!(md.contains("Rd == pre.Rd + pre.Rm + carry_in"));
        assert!(md.contains("PC advances by 2"));
    }

    #[test]
    fn family_wrapper_counts_and_nests() {
        let md = format_spec_family_md("Test family", &[&TEST_SPEC, &TEST_SPEC]);
        assert!(md.starts_with("## Test family"));
        assert!(md.contains("2 spec(s)."));
        // The inner ### heading is rendered twice.
        assert_eq!(md.matches("### ADC (test fixture)").count(), 2);
    }
}
