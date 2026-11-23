//! Baseline serialization and candidate updates for the instruction count gate.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Toolchain metadata and default tolerance.
pub struct Meta {
    pub valgrind: String,
    pub rustc: String,
    #[serde(default)]
    pub glibc: String,
    #[serde(default)]
    pub cpu: String,
    pub tolerance_pct: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub firmware_toolchains: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// One workload's elapsed ticks, Ir count, and optional tolerance override.
pub struct Entry {
    pub ticks: u64,
    pub ir: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tolerance_pct: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
/// Baseline metadata and workload entries.
pub struct Baseline {
    pub meta: Meta,
    pub workloads: BTreeMap<String, Entry>,
}
impl Baseline {
    /// Keep only entries whose ID contains `only`, for a partial comparison.
    pub fn selected(&self, only: Option<&str>) -> Self {
        let mut selected = self.clone();
        selected
            .workloads
            .retain(|id, _| only.is_none_or(|s| id.contains(s)));
        selected
    }

    /// Build a candidate, merging measured entries when `partial` is true.
    pub fn candidate(
        current: &BTreeMap<String, Entry>,
        version: &str,
        rustc: &str,
        firmware_toolchains: Vec<String>,
        glibc: String,
        cpu: String,
        base: Option<&Self>,
        partial: bool,
    ) -> Self {
        let mut workloads = if partial {
            base.map_or_else(BTreeMap::new, |b| b.workloads.clone())
        } else {
            BTreeMap::new()
        };
        for (id, entry) in current {
            let mut entry = entry.clone();
            entry.tolerance_pct = base
                .and_then(|b| b.workloads.get(id))
                .and_then(|old| old.tolerance_pct);
            workloads.insert(id.clone(), entry);
        }
        Self {
            meta: Meta {
                valgrind: version.into(),
                rustc: rustc.into(),
                glibc,
                cpu,
                tolerance_pct: base.map_or(0.5, |b| b.meta.tolerance_pct),
                firmware_toolchains,
            },
            workloads,
        }
    }

    /// Partial updates may retain entries only when all recorded host fields match.
    /// An unknown recorded glibc or CPU cannot establish that the host is unchanged.
    pub fn check_partial_update(
        &self,
        valgrind: &str,
        rustc: &str,
        glibc: &str,
        cpu: &str,
        firmware_toolchains: &[String],
    ) -> Result<(), String> {
        let mut differences = Vec::new();
        if self.meta.valgrind != valgrind {
            differences.push(format!("valgrind: {} -> {valgrind}", self.meta.valgrind));
        }
        if self.meta.rustc != rustc {
            differences.push(format!("rustc: {} -> {rustc}", self.meta.rustc));
        }
        if self.meta.glibc.is_empty() || self.meta.glibc != glibc {
            differences.push(format!("glibc: {} -> {glibc}", self.meta.glibc));
        }
        if self.meta.cpu.is_empty() || self.meta.cpu != cpu {
            differences.push(format!("cpu: {} -> {cpu}", self.meta.cpu));
        }
        if self.meta.firmware_toolchains != firmware_toolchains {
            differences.push(format!(
                "firmware_toolchains: {:?} -> {firmware_toolchains:?}",
                self.meta.firmware_toolchains
            ));
        }
        if differences.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "partial --update --only cannot mix environments ({}); a full --update (no --only) is required",
                differences.join(", ")
            ))
        }
    }

    /// Serialize a stable, human-readable TOML baseline.
    pub fn to_toml(&self) -> Result<String, String> {
        Ok(format!(
            "# Callgrind Ir per emulated tick. Default tolerance: 0.5%; dense AVR IRQs: 2% for host glibc memcpy IFUNC variation. See CONTRIBUTING.md.\n{}",
            toml::to_string_pretty(self).map_err(|e| e.to_string())?
        ))
    }

    /// Parse a baseline from TOML.
    pub fn from_toml(s: &str) -> Result<Self, String> {
        toml::from_str(s).map_err(|e| e.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Baseline {
        Baseline {
            meta: Meta {
                valgrind: "old-v".into(),
                rustc: "old-r".into(),
                tolerance_pct: 4.0,
                firmware_toolchains: Vec::new(),
                glibc: String::new(),
                cpu: String::new(),
            },
            workloads: BTreeMap::from([
                (
                    "rp2040/a/run_until".into(),
                    Entry {
                        ticks: 10,
                        ir: 100,
                        tolerance_pct: Some(7.0),
                        firmware: None,
                    },
                ),
                (
                    "rp2350/b/step_one".into(),
                    Entry {
                        ticks: 20,
                        ir: 200,
                        tolerance_pct: Some(8.0),
                        firmware: None,
                    },
                ),
                (
                    "removed".into(),
                    Entry {
                        ticks: 30,
                        ir: 300,
                        tolerance_pct: None,
                        firmware: None,
                    },
                ),
            ]),
        }
    }

    fn known_host() -> Baseline {
        let mut base = sample();
        base.meta.glibc = "glibc-2.39".into();
        base.meta.cpu = "CPU A".into();
        base.meta.firmware_toolchains = vec!["arm-gcc 1".into(), "avr-gcc 2".into()];
        base
    }

    #[test]
    fn selected_comparison_excludes_unselected_baseline_entries() {
        let base = sample();
        let selected = base.selected(Some("rp2040"));
        assert_eq!(selected.workloads.len(), 1);
        assert!(selected.workloads.contains_key("rp2040/a/run_until"));
        assert_eq!(selected.meta, base.meta);
        let current = BTreeMap::from([(
            "rp2040/a/run_until".into(),
            Entry {
                ticks: 10,
                ir: 100,
                tolerance_pct: None,
                firmware: None,
            },
        )]);
        let report = crate::gate::compare(&selected, &current, &BTreeMap::new(), "old-v", "old-r");
        assert_eq!(report.rows.len(), 1);
        assert!(!report.failed());
    }

    #[test]
    fn partial_update_merges_and_full_update_replaces() {
        let base = known_host();
        assert!(
            base.check_partial_update(
                "old-v",
                "old-r",
                "glibc-2.39",
                "CPU A",
                &base.meta.firmware_toolchains,
            )
            .is_ok()
        );
        assert!(
            base.check_partial_update(
                "new-v",
                "old-r",
                "glibc-2.39",
                "CPU A",
                &base.meta.firmware_toolchains
            )
            .unwrap_err()
            .contains("valgrind: old-v -> new-v")
        );
        assert!(
            base.check_partial_update(
                "old-v",
                "new-r",
                "glibc-2.39",
                "CPU A",
                &base.meta.firmware_toolchains
            )
            .unwrap_err()
            .contains("rustc: old-r -> new-r")
        );
        let measured = BTreeMap::from([(
            "rp2040/a/run_until".into(),
            Entry {
                ticks: 50,
                ir: 500,
                tolerance_pct: None,
                firmware: None,
            },
        )]);
        let partial = Baseline::candidate(
            &measured,
            "new-v",
            "new-r",
            Vec::new(),
            String::new(),
            String::new(),
            Some(&base),
            true,
        );
        assert_eq!(partial.workloads.len(), 3);
        assert_eq!(
            partial.workloads["rp2350/b/step_one"],
            base.workloads["rp2350/b/step_one"]
        );
        assert_eq!(
            partial.workloads["rp2040/a/run_until"].tolerance_pct,
            Some(7.0)
        );
        assert_eq!(partial.meta.tolerance_pct, 4.0);
        assert_eq!(partial.meta.valgrind, "new-v");
        let full = Baseline::candidate(
            &measured,
            "new-v",
            "new-r",
            Vec::new(),
            String::new(),
            String::new(),
            Some(&base),
            false,
        );
        assert_eq!(full.workloads.len(), 1);
        assert_eq!(
            full.workloads["rp2040/a/run_until"].tolerance_pct,
            Some(7.0)
        );
        assert_eq!(full.meta.tolerance_pct, 4.0);
    }

    #[test]
    fn partial_update_rejects_different_glibc() {
        let base = known_host();
        let error = base
            .check_partial_update(
                "old-v",
                "old-r",
                "glibc-2.40",
                "CPU A",
                &base.meta.firmware_toolchains,
            )
            .unwrap_err();
        assert!(error.contains("glibc: glibc-2.39 -> glibc-2.40"));
        assert!(error.contains("full --update (no --only)"));
    }

    #[test]
    fn partial_update_rejects_different_cpu() {
        let base = known_host();
        let error = base
            .check_partial_update(
                "old-v",
                "old-r",
                "glibc-2.39",
                "CPU B",
                &base.meta.firmware_toolchains,
            )
            .unwrap_err();
        assert!(error.contains("cpu: CPU A -> CPU B"));
        assert!(error.contains("full --update (no --only)"));
    }

    #[test]
    fn partial_update_rejects_different_firmware_toolchains() {
        let base = known_host();
        let error = base
            .check_partial_update(
                "old-v",
                "old-r",
                "glibc-2.39",
                "CPU A",
                &["arm-gcc 3".into()],
            )
            .unwrap_err();
        assert!(error.contains("firmware_toolchains:"));
        assert!(error.contains("arm-gcc 1"));
        assert!(error.contains("arm-gcc 3"));
        assert!(error.contains("full --update (no --only)"));
    }

    #[test]
    fn partial_update_rejects_unknown_recorded_glibc_or_cpu() {
        let mut base = known_host();
        base.meta.glibc.clear();
        let error = base
            .check_partial_update(
                "old-v",
                "old-r",
                "glibc-2.39",
                "CPU A",
                &base.meta.firmware_toolchains,
            )
            .unwrap_err();
        assert!(error.contains("glibc:"));
        assert!(error.contains("full --update (no --only)"));

        let mut base = known_host();
        base.meta.cpu.clear();
        let error = base
            .check_partial_update(
                "old-v",
                "old-r",
                "glibc-2.39",
                "CPU A",
                &base.meta.firmware_toolchains,
            )
            .unwrap_err();
        assert!(error.contains("cpu:"));
        assert!(error.contains("full --update (no --only)"));
    }
    #[test]
    fn stable_round_trip() {
        let b = Baseline {
            meta: Meta {
                valgrind: "v".into(),
                rustc: "r".into(),
                tolerance_pct: 3.0,
                firmware_toolchains: Vec::new(),
                glibc: String::new(),
                cpu: String::new(),
            },
            workloads: BTreeMap::from([
                (
                    "z".into(),
                    Entry {
                        ticks: 1,
                        ir: 2,
                        tolerance_pct: None,
                        firmware: None,
                    },
                ),
                (
                    "a".into(),
                    Entry {
                        ticks: 2,
                        ir: 3,
                        tolerance_pct: Some(5.0),
                        firmware: None,
                    },
                ),
            ]),
        };
        let text = b.to_toml().unwrap();
        assert!(text.find("workloads.a").unwrap() < text.find("workloads.z").unwrap());
        assert_eq!(b, Baseline::from_toml(&text).unwrap());
        assert_eq!(text, b.to_toml().unwrap());
    }
}
