//! Compare Callgrind Ir per actual elapsed emulated tick against a baseline.

use crate::baseline::{Baseline, Entry};
use crate::workloads::PathStats;
use std::collections::BTreeMap;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Outcome of comparing one workload with its baseline.
pub enum Status {
    Ok,
    Improved,
    Regressed,
    PathGuard,
    FirmwareChanged,
    MissingBaseline,
    NotMeasured,
}
/// Comparison data for one workload.
pub struct Row {
    pub id: String,
    pub old: Option<Entry>,
    pub new: Option<Entry>,
    pub tolerance: f64,
    pub status: Status,
    pub path: Option<PathStats>,
}
/// Growth in percent that no host or firmware toolchain difference explains.
pub const LARGE_REGRESSION_PCT: f64 = 15.0;
impl Row {
    /// Growth over the baseline beyond [`LARGE_REGRESSION_PCT`]. It counts for changed firmware
    /// and hosts too, because a lost fast path costs far more than either.
    pub fn large_regression(&self) -> Option<f64> {
        let per_tick = |e: &Entry| e.ir as f64 / e.ticks as f64;
        let old = self.old.as_ref().map(per_tick)?;
        let percent = (self.new.as_ref().map(per_tick)? / old - 1.0) * 100.0;
        (percent > LARGE_REGRESSION_PCT).then_some(percent)
    }
}
/// Complete comparison and any environment mismatch.
pub struct Report {
    pub rows: Vec<Row>,
    pub environment_error: Option<String>,
    pub environment_warning: Option<String>,
}
impl Report {
    /// Whether the comparison should fail the gate.
    pub fn failed(&self) -> bool {
        self.environment_error.is_some()
            || self.rows.iter().any(|r| {
                matches!(
                    r.status,
                    Status::Regressed
                        | Status::PathGuard
                        | Status::FirmwareChanged
                        | Status::MissingBaseline
                        | Status::NotMeasured
                )
            })
    }
    /// Render a terminal report.
    pub fn plain(&self) -> String {
        let mut s = format!(
            "{:<42} {:>15} {:>15} {:>9} {:>9} {:>18}  status\n",
            "workload", "baseline Ir/tick", "current Ir/tick", "delta %", "tol %", "path"
        );
        for r in &self.rows {
            let old = r.old.as_ref().map(|x| x.ir as f64 / x.ticks as f64);
            let new = r.new.as_ref().map(|x| x.ir as f64 / x.ticks as f64);
            let delta = old.zip(new).map(|(a, b)| (b / a - 1.0) * 100.0);
            s.push_str(&format!(
                "{:<42} {:>15} {:>15} {:>9} {:>9.1} {:>18}  {:?} (ticks: {} -> {})\n",
                r.id,
                old.map_or("—".into(), |v| format!("{v:.2}")),
                new.map_or("—".into(), |v| format!("{v:.2}")),
                if r.status == Status::FirmwareChanged {
                    "—".into()
                } else {
                    delta.map_or("—".into(), |v| format!("{v:+.2}"))
                },
                r.tolerance,
                r.path.as_ref().map_or("—".into(), |p| format!(
                    "{} {:.2}%",
                    p.counter,
                    p.ratio_pct()
                )),
                r.status,
                r.old.as_ref().map_or(0, |x| x.ticks),
                r.new.as_ref().map_or(0, |x| x.ticks)
            ));
            if let Some(reason) = r.path.as_ref().and_then(PathStats::violation) {
                s.push_str(&format!(
                    "  path guard: {reason}; restore the expected emulator path\n"
                ));
            }
        }
        s
    }
    /// Render a GitHub step summary table.
    pub fn markdown(&self) -> String {
        let mut s = "| Workload | Baseline Ir/tick | Current Ir/tick | Delta % | Tolerance | Path | Status | Baseline ticks | Current ticks |\n|---|---:|---:|---:|---:|---|---|---:|---:|\n".to_string();
        for r in &self.rows {
            let a = r.old.as_ref().map(|x| x.ir as f64 / x.ticks as f64);
            let b = r.new.as_ref().map(|x| x.ir as f64 / x.ticks as f64);
            s.push_str(&format!(
                "| {} | {} | {} | {} | {:.1}% | {} | {:?} | {} | {} |\n",
                r.id,
                a.map_or("—".into(), |v| format!("{v:.2}")),
                b.map_or("—".into(), |v| format!("{v:.2}")),
                if r.status == Status::FirmwareChanged {
                    "—".into()
                } else {
                    a.zip(b).map_or("—".into(), |(x, y)| {
                        format!("{:+.2}%", (y / x - 1.0) * 100.0)
                    })
                },
                r.tolerance,
                r.path.as_ref().map_or("—".into(), |p| format!(
                    "{} {:.2}%",
                    p.counter,
                    p.ratio_pct()
                )),
                r.status,
                r.old.as_ref().map_or(0, |x| x.ticks),
                r.new.as_ref().map_or(0, |x| x.ticks)
            ));
        }
        s
    }
}
/// Compare the selected baseline entries with measured results.
pub fn compare(
    base: &Baseline,
    current: &BTreeMap<String, Entry>,
    paths: &BTreeMap<String, PathStats>,
    valgrind: &str,
    rustc: &str,
) -> Report {
    let environment_error = if base.meta.valgrind != valgrind || base.meta.rustc != rustc {
        Some("Valgrind/compiler change invalidates baseline; regenerate from CI icount-report artifact or run gate --update in the matching environment".into())
    } else {
        None
    };
    let environment_warning = None;
    let mut rows = Vec::new();
    for id in base.workloads.keys().chain(current.keys()) {
        if rows.iter().any(|r: &Row| &r.id == id) {
            continue;
        }
        let old = base.workloads.get(id).cloned();
        let new = current.get(id).cloned();
        let tolerance = old
            .as_ref()
            .and_then(|x| x.tolerance_pct)
            .unwrap_or(base.meta.tolerance_pct);
        let path = paths.get(id).cloned();
        let status = match (&old, &new) {
            (None, _) => Status::MissingBaseline,
            (_, None) => Status::NotMeasured,
            (Some(a), Some(b)) => {
                // A baseline entry without a fingerprint cannot prove the
                // firmware is the same, so it fails like a mismatch.
                if a.firmware != b.firmware {
                    Status::FirmwareChanged
                } else {
                    let ratio = (b.ir as f64 / b.ticks as f64) / (a.ir as f64 / a.ticks as f64);
                    if ratio > 1.0 + tolerance / 100.0 {
                        Status::Regressed
                    } else if ratio < 1.0 - tolerance / 100.0 {
                        Status::Improved
                    } else {
                        Status::Ok
                    }
                }
            }
        };
        let status = if path.as_ref().and_then(PathStats::violation).is_some() {
            Status::PathGuard
        } else {
            status
        };
        rows.push(Row {
            id: id.clone(),
            old,
            new,
            tolerance,
            status,
            path,
        });
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    Report {
        rows,
        environment_error,
        environment_warning,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::baseline::Meta;
    #[test]
    fn environment_and_improvement_reporting() {
        let baseline = Baseline {
            meta: Meta {
                valgrind: "valgrind-3.22.0".into(),
                rustc: "rustc 1.90.0".into(),
                tolerance_pct: 3.0,
                firmware_toolchains: Vec::new(),
                glibc: String::new(),
                cpu: String::new(),
            },
            workloads: BTreeMap::from([(
                "rp2040/blink/run_until".into(),
                Entry {
                    ticks: 100,
                    ir: 10_000,
                    tolerance_pct: Some(5.0),
                    firmware: None,
                },
            )]),
        };
        let current = BTreeMap::from([(
            "rp2040/blink/run_until".into(),
            Entry {
                ticks: 200,
                ir: 18_000,
                tolerance_pct: None,
                firmware: None,
            },
        )]);
        let report = compare(
            &baseline,
            &current,
            &BTreeMap::new(),
            "valgrind-3.22.0",
            "rustc 1.90.0",
        );
        assert_eq!(report.rows[0].status, Status::Improved);
        assert!(!report.failed());
        assert!(report.plain().contains("100 -> 200"));
        assert!(report.markdown().contains("Improved"));
        for (valgrind, rustc) in [("changed", "rustc 1.90.0"), ("valgrind-3.22.0", "changed")] {
            let mismatch = compare(&baseline, &current, &BTreeMap::new(), valgrind, rustc);
            assert!(mismatch.failed());
            assert!(mismatch.environment_error.unwrap().contains("regenerate"));
            assert_eq!(mismatch.rows[0].status, Status::Improved);
        }
    }
    #[test]
    fn path_guard_fails_even_when_ir_improves() {
        use crate::workloads::{Path, PathStats};
        let id = "rp2040/loop/run_until".to_string();
        let entry = Entry {
            ticks: 100,
            ir: 1000,
            firmware: Some("same".into()),
            tolerance_pct: None,
        };
        let base = Baseline {
            meta: Meta {
                valgrind: "v".into(),
                rustc: "r".into(),
                glibc: String::new(),
                cpu: String::new(),
                tolerance_pct: 0.5,
                firmware_toolchains: Vec::new(),
            },
            workloads: BTreeMap::from([(id.clone(), entry.clone())]),
        };
        let mut newer = entry;
        newer.ir = 500;
        let paths = BTreeMap::from([(
            id.clone(),
            PathStats {
                path: Path::Batched(90.0),
                counter: "batched_ticks/ticks".into(),
                count: 50,
                ticks: 100,
            },
        )]);
        let report = compare(&base, &BTreeMap::from([(id, newer)]), &paths, "v", "r");
        assert_eq!(report.rows[0].status, Status::PathGuard);
        assert!(report.failed());
        assert!(report.plain().contains("50.00%"));
    }
    #[test]
    fn rules() {
        let mut b = Baseline {
            meta: Meta {
                valgrind: "v".into(),
                rustc: "r".into(),
                tolerance_pct: 3.0,
                firmware_toolchains: Vec::new(),
                glibc: String::new(),
                cpu: String::new(),
            },
            workloads: BTreeMap::from([(
                "x".into(),
                Entry {
                    ticks: 100,
                    ir: 10000,
                    tolerance_pct: None,
                    firmware: None,
                },
            )]),
        };
        for (ir, status) in [
            (10300, Status::Ok),
            (10301, Status::Regressed),
            (9700, Status::Ok),
            (9699, Status::Improved),
        ] {
            let c = BTreeMap::from([(
                "x".into(),
                Entry {
                    ticks: 200,
                    ir: ir * 2,
                    tolerance_pct: None,
                    firmware: None,
                },
            )]);
            assert_eq!(
                compare(&b, &c, &BTreeMap::new(), "v", "r").rows[0].status,
                status
            );
        }
        b.workloads.get_mut("x").unwrap().tolerance_pct = Some(5.0);
        let c = BTreeMap::from([
            (
                "x".into(),
                Entry {
                    ticks: 100,
                    ir: 10400,
                    tolerance_pct: None,
                    firmware: None,
                },
            ),
            (
                "new".into(),
                Entry {
                    ticks: 1,
                    ir: 1,
                    tolerance_pct: None,
                    firmware: None,
                },
            ),
        ]);
        let r = compare(&b, &c, &BTreeMap::new(), "v", "r");
        assert_eq!(r.rows[0].status, Status::MissingBaseline);
        assert_eq!(r.rows[1].status, Status::Ok);
        assert!(r.failed());
        assert!(compare(&b, &BTreeMap::new(), &BTreeMap::new(), "other", "r").failed());
        assert_eq!(
            compare(&b, &BTreeMap::new(), &BTreeMap::new(), "v", "r").rows[0].status,
            Status::NotMeasured
        );
        b.workloads.get_mut("x").unwrap().firmware = Some("0000000000000001".into());
        let changed = BTreeMap::from([(
            "x".into(),
            Entry {
                ticks: 100,
                ir: 10000,
                firmware: Some("0000000000000002".into()),
                tolerance_pct: None,
            },
        )]);
        let report = compare(&b, &changed, &BTreeMap::new(), "v", "r");
        assert_eq!(report.rows[0].status, Status::FirmwareChanged);
        assert_eq!(report.rows[0].large_regression(), None);
        let mut slow = changed.clone();
        slow.get_mut("x").unwrap().ir = 11_501;
        let slow = compare(&b, &slow, &BTreeMap::new(), "other", "r");
        assert!(slow.rows[0].large_regression().is_some_and(|p| p > 15.0));
        assert!(report.failed());
        assert!(report.plain().contains("FirmwareChanged"));
        // A baseline entry without a fingerprint never passes.
        b.workloads.get_mut("x").unwrap().firmware = None;
        assert_eq!(
            compare(&b, &changed, &BTreeMap::new(), "v", "r").rows[0].status,
            Status::FirmwareChanged
        );
    }
}
