//! Phase S-6 PoC: render a sample of RP2040 Thumb-16 specs through the
//! `essiun_testkit::spec_doc` Markdown generator. Verifies the generator
//! handles real production specs (split bit-ranges, environment operands,
//! macro-generated specs) end-to-end.
//!
//! Each test produces a Markdown snippet and asserts structural
//! invariants (heading present, operand bits surfaced, properties
//! listed). The `--nocapture` runs print the actual Markdown so a human
//! can sanity-check the rendering.

use essiun_rp2040::isa_spec::{ADDS_REG3, B_COND, B_UNCOND, BL, REV, SUBS_REG3, SXTB, UXTH};
use essiun_testkit::spec_doc::{format_spec_family_md, format_spec_md};

#[test]
fn renders_single_spec_with_expected_structure() {
    let md = format_spec_md(&ADDS_REG3);
    eprintln!("--- ADDS_REG3 markdown ---\n{md}");
    assert!(md.contains("### ADDS (Thumb-16, 3-register)"));
    assert!(md.contains("base=`0x1800`"));
    assert!(md.contains("width=2 byte"));
    assert!(md.contains("**Operands**:"));
    assert!(md.contains("**Properties**:"));
}

#[test]
fn renders_family_section_with_count_header() {
    let specs = [&ADDS_REG3, &SUBS_REG3];
    let md = format_spec_family_md("RP2040 Thumb-16 arithmetic (3-register) sample", &specs);
    eprintln!("--- arith_reg family sample markdown ---\n{md}");
    assert!(md.starts_with("## RP2040 Thumb-16 arithmetic (3-register) sample"));
    assert!(md.contains("2 spec(s)."));
    assert!(md.contains("### ADDS"));
    assert!(md.contains("### SUBS"));
}

#[test]
fn covers_a_mixed_family_branch_and_extend_specs() {
    // Sample across families to ensure the generator does not panic on
    // any of the spec shapes used in RP2040 today.
    let specs = [&B_UNCOND, &B_COND, &BL, &SXTB, &UXTH, &REV];
    let md = format_spec_family_md("RP2040 Thumb-16 branch + extend + reverse sample", &specs);
    eprintln!("--- mixed family sample markdown ---\n{md}");
    assert!(md.contains("6 spec(s)."));
    // Every spec must render its `###` heading at least once.
    for s in specs {
        let heading = format!("### {}", s.name);
        assert!(md.contains(&heading), "missing heading: {heading}");
    }
}
