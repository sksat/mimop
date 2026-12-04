//! Serializable scenario result.
use serde::{Deserialize, Serialize};
use std::fmt;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailureKind {
    WaitTimeout,
    MonitorViolation,
    CountMismatch,
    ScriptError,
    InputRejected,
    BoardHalted,
    RunLimit,
    Stalled,
    Inconclusive,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSite {
    pub file: String,
    pub line: u32,
    pub column: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingWait {
    pub description: String,
    pub site: Option<SourceSite>,
    pub deadline: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub kind: FailureKind,
    pub tick: u64,
    pub message: String,
    pub site: Option<SourceSite>,
    pub condition: Option<String>,
    pub deadline: Option<u64>,
    pub from: Option<u64>,
    pub trigger_tick: Option<u64>,
    pub monitor: Option<String>,
    pub pending: Vec<PendingWait>,
    pub uart_tail: Vec<Vec<String>>,
    pub pads: Option<u64>,
}
impl Failure {
    pub fn new(kind: FailureKind, tick: u64, message: impl Into<String>) -> Self {
        Self {
            kind,
            tick,
            message: message.into(),
            site: None,
            condition: None,
            deadline: None,
            from: None,
            trigger_tick: None,
            monitor: None,
            pending: vec![],
            uart_tail: vec![],
            pads: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InputRecord {
    pub index: usize,
    pub tick: u64,
    pub action: String,
    pub requested_bytes: Option<Vec<u8>>,
    pub accepted: Vec<(u8, Option<u64>)>,
    pub continuations: Vec<u64>,
    pub drops: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioOutcome {
    pub passed: bool,
    pub seed: u64,
    pub end_tick: u64,
    pub failure: Option<Failure>,
    pub warnings: Vec<String>,
    pub log: Vec<(u64, String)>,
    pub inputs: Vec<InputRecord>,
    #[serde(skip)]
    pub sys_clk_hz: u64,
}
impl ScenarioOutcome {
    pub fn new(seed: u64, tick: u64, hz: u64) -> Self {
        Self {
            passed: false,
            seed,
            end_tick: tick,
            failure: None,
            warnings: vec![],
            log: vec![],
            inputs: vec![],
            sys_clk_hz: hz,
        }
    }
}
impl fmt::Display for ScenarioOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(failure) = &self.failure {
            let time = crate::time::format_tick(failure.tick, self.sys_clk_hz);
            write!(
                f,
                "scenario FAILED at {time} (tick {}): {:?}: {}\n  seed: {}",
                failure.tick, failure.kind, failure.message, self.seed
            )?;
            if let Some(site) = &failure.site {
                write!(f, "\n  at {}:{}:{}", site.file, site.line, site.column)?;
            }
            if let Some(condition) = &failure.condition {
                write!(f, "\n  condition: {condition}")?;
            }
            if let Some(deadline) = failure.deadline {
                write!(
                    f,
                    "\n  deadline: {} (tick {deadline})",
                    crate::time::format_tick(deadline, self.sys_clk_hz)
                )?;
            }
            if let Some(from) = failure.from {
                write!(
                    f,
                    "\n  from: {} (tick {from})",
                    crate::time::format_tick(from, self.sys_clk_hz)
                )?;
            }
            if let Some(trigger) = failure.trigger_tick {
                write!(
                    f,
                    "\n  trigger: {} (tick {trigger})",
                    crate::time::format_tick(trigger, self.sys_clk_hz)
                )?;
            }
            if let Some(monitor) = &failure.monitor {
                write!(f, "\n  monitor: {monitor}")?;
            }
            if let Some(pads) = failure.pads {
                write!(f, "\n  pads: 0x{pads:016x}")?;
            }
            for pending in &failure.pending {
                write!(
                    f,
                    "\n  pending: {} (deadline: {} (tick {}))",
                    pending.description,
                    crate::time::format_tick(pending.deadline, self.sys_clk_hz),
                    pending.deadline
                )?;
            }
            for (port, lines) in failure.uart_tail.iter().enumerate() {
                if !lines.is_empty() {
                    write!(f, "\n  uart{port} tail:")?;
                    for line in lines {
                        write!(f, "\n    {line:?}")?;
                    }
                }
            }
            Ok(())
        } else {
            let time = crate::time::format_tick(self.end_tick, self.sys_clk_hz);
            write!(
                f,
                "scenario passed at {time} (tick {}), seed {}",
                self.end_tick, self.seed
            )
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_display_uses_failure_tick_and_context() {
        let mut outcome = ScenarioOutcome::new(42, 0, 125_000_000);
        outcome.end_tick = 200_000;
        let mut failure = Failure::new(FailureKind::WaitTimeout, 125_000, "wait deadline elapsed");
        failure.deadline = Some(125_000);
        failure.uart_tail = vec![vec!["ready".into(), "part".into()]];
        outcome.failure = Some(failure);
        let display = outcome.to_string();
        assert!(display.contains("at 1ms (tick 125000)"), "{display}");
        assert!(display.contains("deadline: 1ms (tick 125000)"));
        assert!(display.contains("seed: 42"));
        assert!(display.contains("uart0 tail:"));
        assert!(display.contains("\"part\""));
    }
}
