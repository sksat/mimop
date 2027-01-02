//! End-to-end tests of errata: which chips to run, and a record of what is tested.

use mimop::errata::{ErrataConfig, ErrataRegistry, ErratumInfo, ModelStatus, Override};

/// Whether an end-to-end test observes an erratum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    Tested,
    /// Nothing outside the emulator itself can observe it. The reason.
    NotDetectable(&'static str),
}

/// Every erratum that the registry marks as reproduced needs an entry, and nothing else may
/// have one.
pub fn assert_coverage(registry: &ErrataRegistry, coverage: &[(&str, Coverage)]) {
    let reproduced =
        |info: &&ErratumInfo| matches!(info.model, ModelStatus::Modelled | ModelStatus::Partial(_));
    let expected: Vec<&str> = registry
        .table
        .iter()
        .filter(reproduced)
        .map(|e| e.id)
        .collect();
    let listed: Vec<&str> = coverage.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        listed, expected,
        "errata of the coverage table (left) and those that mimop reproduces (right)"
    );
    for (id, entry) in coverage {
        if let Coverage::NotDetectable(reason) = entry {
            assert!(!reason.is_empty(), "{id} has no reason");
        }
    }
}

/// The chips to compare: each revision as it is, and those with the erratum also without it.
/// The flag tells whether the erratum is present.
pub fn variants(registry: &ErrataRegistry, id: &str) -> Vec<(ErrataConfig, bool)> {
    let info = registry.table.iter().find(|e| e.id == id).unwrap();
    let packages = match info.affects.package {
        Some(_) => registry.packages,
        None => &[registry.default.package][..],
    };
    let mut variants = Vec::new();
    for revision in registry.revisions {
        for package in packages {
            let config = ErrataConfig::new(registry.variant(revision, package).unwrap());
            let present = info.applies_to(config.variant);
            variants.push((config.clone(), present));
            if present {
                variants.push((config.with_override(id, Override::ForceOff), false));
            }
        }
    }
    variants
}
