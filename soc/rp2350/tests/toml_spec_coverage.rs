//! Phase S-4 (c) PoC: integrate the TOML CPU fixtures with the
//! spec-matcher system.
//!
//! Each `[[test]]` in `cpu/cortex-m/tests/fixtures/cpu/*.toml` pins one concrete
//! instruction word as ground truth. The existing `cpu_exec.rs` runs
//! these words through the decoder + executor and verifies the
//! `[test.expected]` state. This new gate adds a complementary
//! invariant: **every fixture instruction word must be accepted by at
//! least one spec in the RP2350 match set**.
//!
//! Why this is useful:
//! - The fixtures were authored before the Layer 1 spec system; many
//!   were ad-hoc additions to plug a decoder hole or pin an emergent
//!   regression. A word that is in a fixture but not in any spec is a
//!   spec-coverage hole that the proptest runner cannot cover.
//! - Conversely, if a future spec change accidentally narrows the
//!   matcher domain past a fixture word, this gate fails immediately
//!   with the exact offending fixture name and word.
//!
//! Limitations (deferred to S-4 (c) follow-ups, not in this PoC):
//! - Does NOT verify that the matching spec's `properties` produce the
//!   `[test.expected]` state. That cross-check is a richer integration
//!   (would require running the spec's `setup` + property eval with
//!   the fixture's `[test.initial]`) and is the natural next step.
//! - Walks Cortex-M Mainline fixtures (no equivalent dir for RP2040 / AVR
//!   yet).

use essiun_core::isa_spec::matcher::{matches_any_prepared, prepare_matcher};
use essiun_rp2350::isa_spec::RP2350_MATCH_ENTRY_FAMILIES;
use essiun_testkit::cpu_fixture::load_cpu_tests;
use std::path::PathBuf;

/// Build a u32 from a 1- or 2-halfword instruction sequence. Returns
/// `None` for unexpected lengths.
fn pack_word(halves: &[u16]) -> Option<u32> {
    match halves {
        [hw1] => Some(*hw1 as u32),
        [hw1, hw2] => Some(((*hw2 as u32) << 16) | (*hw1 as u32)),
        _ => None,
    }
}

#[test]
fn every_toml_fixture_word_is_accepted_by_some_spec() {
    // Flatten the per-family match-entry slices into a single set.
    let entries: Vec<_> = RP2350_MATCH_ENTRY_FAMILIES
        .iter()
        .flat_map(|family| family.iter().copied())
        .collect();
    let prepared = prepare_matcher(&entries);

    let fixtures_dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../cpu/cortex-m/tests/fixtures/cpu");
    let mut total = 0usize;
    let mut uncovered: Vec<(String, String, u32)> = Vec::new();

    let read_dir = std::fs::read_dir(&fixtures_dir).expect("fixtures dir readable");
    for entry in read_dir {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or("?")
            .to_string();
        let content =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {file_name}: {e}"));
        let tests = load_cpu_tests(&content).unwrap_or_else(|e| panic!("parse {file_name}: {e}"));

        for tc in tests.test {
            let Some(word) = pack_word(&tc.instruction) else {
                // 0 or > 2 halfwords: skip; the existing cpu_exec.rs
                // surfaces these as decoder errors.
                continue;
            };
            total += 1;
            if !matches_any_prepared(word, &prepared) {
                uncovered.push((file_name.clone(), tc.name.clone(), word));
            }
        }
    }

    // Reasoned allowlist: every unique uncovered word is paired with
    // the spec-side reason it falls outside the matcher. New rows are
    // a "we just learned a fixture hits a known narrowing" event;
    // removed rows are a "spec set widened, capture the win" event.
    // Either direction is intentional; the test flags drift in EITHER
    // direction so the next reader doesn't accidentally lose context.
    const KNOWN_UNCOVERED_WORDS: &[(u32, &str)] = &[
        (
            0x0000_4478,
            "ADD R0, PC: ADD_REG_HIGH narrows Rd/Rm out of PC=15 by design",
        ),
        (
            0x0000_4578,
            "CMP R0, PC: CMP_REG_HIGH narrows Rm out of PC=15 by design",
        ),
        (
            0x0000_458F,
            "CMP PC, R1: CMP_REG_HIGH narrows Rn out of PC=15 by design",
        ),
        (
            0x0000_4678,
            "MOV R0, PC: MOV_REG_HIGH narrows Rm out of PC=15 by design",
        ),
        (
            0x0000_468F,
            "MOV PC, R1: MOV_REG_HIGH narrows Rd out of PC=15 by design",
        ),
        (
            0x0000_4770,
            "BX LR: BX narrows Rm out of the high-register range by design",
        ),
        (
            0x0004_F20F,
            "ADDW R0, PC, #4 (ADR T3 at unaligned PC): ADDW narrows source Rn out of PC=15",
        ),
        (
            0x0B04_F851,
            "LDR.W [R1], #4 (post-index writeback): LoadStoreImm match-set narrows past this T4 form",
        ),
        (
            0x0F04_F851,
            "LDR.W [R1, #4]! (pre-index writeback): LoadStoreImm match-set narrows past this T4 form",
        ),
        (
            0xF081_FAB1,
            "CLZ R0, R1: HIL-gated reserved-copy mismatch (STRUCTURAL_ALLOWLIST)",
        ),
        (
            0xF0A1_FA91,
            "RBIT R0, R1: HIL-gated reserved-copy mismatch (STRUCTURAL_ALLOWLIST)",
        ),
    ];

    let known_set: std::collections::HashSet<u32> =
        KNOWN_UNCOVERED_WORDS.iter().map(|(w, _)| *w).collect();
    let uncovered_unique: std::collections::HashSet<u32> =
        uncovered.iter().map(|(_, _, w)| *w).collect();

    // Unique-word set comparison.
    let unexpected: Vec<&u32> = uncovered_unique.difference(&known_set).collect();
    let recovered: Vec<&u32> = known_set.difference(&uncovered_unique).collect();

    if !unexpected.is_empty() || !recovered.is_empty() {
        eprintln!(
            "TOML fixture / spec-matcher coverage drift detected ({} unique \
             uncovered word(s), {} total occurrences out of {} fixture words):",
            uncovered_unique.len(),
            uncovered.len(),
            total
        );
        if !unexpected.is_empty() {
            eprintln!(
                "  NEW unexpected uncovered word(s) — investigate spec regression \
                 or document a known narrowing:"
            );
            for w in &unexpected {
                // Locate one fixture entry for this word for diagnosis.
                let example = uncovered.iter().find(|(_, _, x)| x == *w);
                if let Some((file, name, _)) = example {
                    eprintln!("    {w:#010X}  [{file}] {name}");
                } else {
                    eprintln!("    {w:#010X}");
                }
            }
        }
        if !recovered.is_empty() {
            eprintln!(
                "  RECOVERED word(s) — the spec set widened, remove from the \
                 KNOWN_UNCOVERED_WORDS allowlist (this is a coverage win):"
            );
            for w in &recovered {
                let reason = KNOWN_UNCOVERED_WORDS
                    .iter()
                    .find(|(x, _)| x == *w)
                    .map(|(_, r)| *r)
                    .unwrap_or("?");
                eprintln!("    {w:#010X}  {reason}");
            }
        }
        panic!(
            "Update KNOWN_UNCOVERED_WORDS to reflect the new state \
             (or restore the regressed spec)."
        );
    }
}

/// Companion gate for `cpu/cortex-m/tests/fixtures/cpu_spec_pending/`: fixtures for
/// Thumb-32 instruction families that the decoder implements but that
/// have **no isa_spec entry yet** (the "decode-only, spec pending"
/// STRUCTURAL_ALLOWLIST slices of the Thumb-32 sweep gate, R-4 integer
/// ISA completion). They are kept out of `cpu/cortex-m/tests/fixtures/cpu/` so the
/// gate above stays a pure spec-coverage check, and this test keeps them
/// honest in both directions:
///
/// * every word must decode (not `Undefined`) — they pin real decoder
///   behaviour, run by `cpu_exec.rs`;
/// * no word may be accepted by a spec — once a spec lands for a family,
///   this fails and the fixture must be promoted to `cpu/cortex-m/tests/fixtures/cpu/`
///   (where the main gate then checks it).
#[test]
fn spec_pending_fixture_words_decode_and_have_no_spec_yet() {
    use essiun_rp2350::cpu::decode::{DecodedInsn, decode};

    let entries: Vec<_> = RP2350_MATCH_ENTRY_FAMILIES
        .iter()
        .flat_map(|family| family.iter().copied())
        .collect();
    let prepared = prepare_matcher(&entries);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../cpu/cortex-m/tests/fixtures/cpu_spec_pending");

    let mut total = 0usize;
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("spec-pending fixtures dir readable") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        let content = std::fs::read_to_string(&path).expect("read fixture");
        let tests = load_cpu_tests(&content).unwrap_or_else(|e| panic!("parse {file}: {e}"));
        for tc in tests.test {
            let Some(word) = pack_word(&tc.instruction) else {
                continue;
            };
            total += 1;
            let hw2 = tc.instruction.get(1).copied();
            if matches!(
                decode(tc.instruction[0], hw2),
                Ok(DecodedInsn::Undefined { .. }) | Err(_)
            ) {
                problems.push(format!(
                    "[{file}] {}: {word:#010X} decodes as Undefined",
                    tc.name
                ));
            }
            if matches_any_prepared(word, &prepared) {
                problems.push(format!(
                    "[{file}] {}: {word:#010X} is now covered by a spec — promote the \
                     fixture to cpu/cortex-m/tests/fixtures/cpu/",
                    tc.name
                ));
            }
        }
    }
    assert!(total > 0, "no spec-pending fixtures found");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
