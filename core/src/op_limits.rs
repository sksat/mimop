//! Policy and first-occurrence diagnostics for operating-condition checks.

use std::{fmt, str::FromStr};

mod attention;
pub use attention::BusAttention;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum OpLimitPolicy {
    Strict,
    #[default]
    Warn,
}

impl fmt::Display for OpLimitPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Strict => "strict",
            Self::Warn => "warn",
        })
    }
}

impl FromStr for OpLimitPolicy {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "strict" => Ok(Self::Strict),
            "warn" => Ok(Self::Warn),
            _ => Err(format!(
                "invalid operating-limit policy {value:?}; expected strict or warn"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OpLimitWarning {
    pub kind: String,
    pub first_tick: u64,
    pub pc: u32,
    pub details: String,
}

impl fmt::Display for OpLimitWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "operating condition: {} ({}); first occurrence: tick {}, pc {:#010x}",
            self.kind, self.details, self.first_tick, self.pc
        )
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OpLimitState {
    pub warnings: Vec<OpLimitWarning>,
}

#[derive(Debug, Clone, Default)]
pub struct OpLimitRecorder {
    warnings: Vec<OpLimitWarning>,
}

impl OpLimitRecorder {
    pub fn warnings(&self) -> &[OpLimitWarning] {
        &self.warnings
    }
    pub fn warning_lines(&self) -> Vec<String> {
        self.warnings.iter().map(ToString::to_string).collect()
    }
    pub fn record(&mut self, kind: &str, details: String, tick: u64, pc: u32) {
        if self.warnings.iter().any(|w| w.kind == kind) {
            return;
        }
        self.warnings.push(OpLimitWarning {
            kind: kind.to_owned(),
            first_tick: tick,
            pc,
            details,
        });
    }
    /// Apply `policy` to the violations a bus reported since the last
    /// boundary: strict halts at the first one, warn records each kind
    /// once. Out of line because violations only follow clock writes.
    #[cold]
    #[inline(never)]
    pub fn apply(
        &mut self,
        policy: OpLimitPolicy,
        violations: Vec<(String, String)>,
        tick: u64,
        pc: u32,
        halt: &mut Option<String>,
    ) {
        for (kind, details) in violations {
            match policy {
                OpLimitPolicy::Strict => {
                    if halt.is_none() {
                        *halt = Some(format!(
                            "unsupported: {kind} at PC {pc:#010x} (run with --op-limits warn to continue)"
                        ));
                    }
                }
                OpLimitPolicy::Warn => self.record(&kind, details, tick, pc),
            }
        }
    }
    pub fn to_state(&self) -> OpLimitState {
        OpLimitState {
            warnings: self.warnings.clone(),
        }
    }
    pub fn from_state(state: OpLimitState) -> Self {
        Self {
            warnings: state.warnings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_policy() {
        assert_eq!(OpLimitPolicy::default(), OpLimitPolicy::Warn);
        assert_eq!("strict".parse(), Ok(OpLimitPolicy::Strict));
        assert_eq!("warn".parse(), Ok(OpLimitPolicy::Warn));
        assert!("lenient".parse::<OpLimitPolicy>().is_err());
    }
    #[test]
    fn records_each_kind_once() {
        let mut r = OpLimitRecorder::default();
        r.record("clock", "first".into(), 2, 4);
        r.record("clock", "second".into(), 3, 5);
        assert_eq!(r.warnings()[0].first_tick, 2);
    }
}
