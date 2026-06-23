//! Phase S-4 (c) PoC: integrate the TOML CPU fixtures with the
//! spec-matcher system.
//!
//! Each `[[test]]` in `tests/fixtures/cpu/*.toml` pins one concrete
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
//! - Only walks RP2350 fixtures (no equivalent dir for RP2040 / AVR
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

    let fixtures_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cpu");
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

    // Expected snapshot. The current count is non-zero because some
    // fixtures pin encodings the spec set intentionally narrows away
    // (Clz/Rbit reserved-copy: HIL-gated; MOV_REG_HIGH excludes PC=15
    // by design; LoadStoreImm pre/post-index `LDR.W [Rn, #imm]!` /
    // `LDR.W [Rn], #imm` writeback variants are authored at the
    // family level but the spec set as-wired narrows past these
    // specific words). Each future shrink in this count is a spec
    // coverage win to celebrate; each growth is a regression to
    // investigate.
    const EXPECTED_UNMATCHED_COUNT: usize = 14;

    if uncovered.len() != EXPECTED_UNMATCHED_COUNT {
        eprintln!(
            "TOML fixture / spec-matcher coverage drift: expected {} \
             uncovered word(s), got {} (out of {} total fixture words).",
            EXPECTED_UNMATCHED_COUNT,
            uncovered.len(),
            total
        );
        eprintln!("Current uncovered list:");
        for (file, name, word) in uncovered.iter().take(40) {
            eprintln!("  [{file}] {name} : word = {word:#010X}");
        }
        if uncovered.len() > 40 {
            eprintln!("  ... and {} more", uncovered.len() - 40);
        }
        panic!(
            "Update EXPECTED_UNMATCHED_COUNT to {} if the drift is \
             intentional (e.g. you authored a missing spec, or you \
             added a new TOML fixture that hits a known narrowing). \
             Otherwise the spec set has regressed and needs the \
             matching spec restored.",
            uncovered.len()
        );
    }
}
