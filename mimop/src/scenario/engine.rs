//! Boundary-local wait, monitor, counter, and input state.
#![allow(clippy::result_large_err)]
use crate::can::CanFrame;
use crate::record::input::Action;
use crate::record::time::Timeline;
pub use crate::scenario::frames::{CanPattern, FramePattern};
use crate::scenario::report::{Failure, FailureKind, PendingWait, ScenarioOutcome, SourceSite};
use crate::scenario::rng::{Rng, Streams};
use regex::Regex;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    Frame(Rc<[u8]>),
    Can(u8, CanFrame),
    Rise(u8),
    Fall(u8),
    Level(u8, bool),
    UartByte(u8, u8),
    UartLine(u8, String),
}
impl EventKind {
    pub fn describe(&self) -> String {
        match self {
            Self::Frame(data) => format!("ethernet frame of {} bytes", data.len()),
            Self::Can(n, f) => format!("can{n} frame 0x{:x}", f.id),
            Self::Rise(p) => format!("rise(gpio{p})"),
            Self::Fall(p) => format!("fall(gpio{p})"),
            Self::Level(p, high) => format!("gpio{p} {}", if *high { "high" } else { "low" }),
            Self::UartByte(p, b) => format!("uart{p} byte 0x{b:02x}"),
            Self::UartLine(p, s) => format!("uart{p} line {s:?}"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub tick: u64,
    pub kind: EventKind,
}
#[derive(Clone, Debug)]
pub enum Condition {
    Frame(FramePattern),
    Can(u8, CanPattern),
    Rise(u8),
    Fall(u8),
    Edge(u8),
    Level(u8, bool),
    UartLine(u8, String),
    UartRegex(u8, Regex),
    UartByte(u8, u8),
}
impl Condition {
    pub fn matches(&self, event: &Event) -> bool {
        match (self, &event.kind) {
            (Self::Frame(pattern), EventKind::Frame(data)) => pattern.matches(data),
            (Self::Can(n, pattern), EventKind::Can(m, f)) => n == m && pattern.matches(f),
            (Self::Rise(p), EventKind::Rise(q))
            | (Self::Fall(p), EventKind::Fall(q))
            | (Self::Edge(p), EventKind::Rise(q) | EventKind::Fall(q)) => p == q,
            (Self::UartLine(p, s), EventKind::UartLine(q, t)) => p == q && s == t,
            (Self::UartRegex(p, r), EventKind::UartLine(q, t)) => p == q && r.is_match(t),
            (Self::UartByte(p, b), EventKind::UartByte(q, c)) => p == q && b == c,
            _ => false,
        }
    }
    pub fn describe(&self) -> String {
        match self {
            Self::Rise(p) => format!("rise(gpio{p})"),
            Self::Fall(p) => format!("fall(gpio{p})"),
            Self::Frame(pattern) => pattern.describe(),
            Self::Can(n, pattern) => format!("can{n} {}", pattern.describe()),
            Self::Edge(p) => format!("edge(gpio{p})"),
            Self::Level(p, high) => format!("gpio{p} {}", if *high { "high" } else { "low" }),
            Self::UartLine(p, s) => format!("uart{p} line {s:?}"),
            Self::UartRegex(p, r) => format!("uart{p} line /{}/", r.as_str()),
            Self::UartByte(p, b) => format!("uart{p} byte 0x{b:02x}"),
        }
    }
}
#[derive(Clone, Debug)]
pub enum State {
    Level(u8, bool),
    And(Box<State>, Box<State>),
    Or(Box<State>, Box<State>),
    Not(Box<State>),
}
impl State {
    pub fn describe(&self) -> String {
        match self {
            Self::Level(p, high) => format!("gpio{p} {}", if *high { "high" } else { "low" }),
            Self::And(a, b) => format!("({} and {})", a.describe(), b.describe()),
            Self::Or(a, b) => format!("({} or {})", a.describe(), b.describe()),
            Self::Not(a) => format!("not ({})", a.describe()),
        }
    }
    pub fn test(&self, pads: u128) -> bool {
        match self {
            Self::Level(pin, high) => *pin < 128 && (pads & (1u128 << pin) != 0) == *high,
            Self::And(a, b) => a.test(pads) && b.test(pads),
            Self::Or(a, b) => a.test(pads) || b.test(pads),
            Self::Not(a) => !a.test(pads),
        }
    }
}
#[derive(Clone, Debug)]
pub enum ReadyResult {
    Event(Event),
    Sleep,
    Timeout(Box<Failure>),
}
#[derive(Clone, Debug)]
pub struct Ready {
    pub id: u64,
    pub result: ReadyResult,
}
#[derive(Clone)]
struct Waiter {
    id: u64,
    condition: Option<Condition>,
    deadline: u64,
    virtual_end: Option<u128>,
    unbounded: bool,
    from: Option<u64>,
    registered: u64,
    site: Option<SourceSite>,
    sleep: bool,
}
struct Counter {
    condition: Condition,
    registered: u64,
    value: u64,
    site: Option<SourceSite>,
}
enum MonitorKind {
    Always(State),
    Never(Condition),
    Implies {
        trigger: Condition,
        response: Condition,
        within: u64,
        duration: Option<u128>,
        obligations: Vec<(u64, u64)>,
    },
}
struct Monitor {
    kind: MonitorKind,
    registered: u64,
    active: bool,
    description: Option<String>,
    site: Option<SourceSite>,
}
pub struct Engine {
    clock: Timeline,
    history: Vec<(u64, Timeline)>,
    pub now: u64,
    pub pads: u128,
    pub outcome: ScenarioOutcome,
    waiters: Vec<Waiter>,
    ready: VecDeque<Ready>,
    next_id: u64,
    counters: Vec<Counter>,
    monitors: Vec<Monitor>,
    inputs: Vec<(Action, Option<SourceSite>)>,
    pub streams: Streams,
    zero_resumptions: usize,
    earliest: u64,
    obligation_count: usize,
}

impl Engine {
    pub fn new(seed: u64, tick: u64, hz: u64) -> Self {
        Self::with_clock(seed, tick, Timeline::new(tick, hz))
    }
    pub(crate) fn with_clock(seed: u64, tick: u64, clock: Timeline) -> Self {
        let hz = clock.hz();
        Self {
            clock,
            history: vec![],
            now: tick,
            pads: 0,
            outcome: ScenarioOutcome::new(seed, tick, hz),
            waiters: vec![],
            ready: VecDeque::new(),
            next_id: 0,
            counters: vec![],
            monitors: vec![],
            inputs: vec![],
            streams: Streams::default(),
            zero_resumptions: 0,
            earliest: u64::MAX,
            obligation_count: 0,
        }
    }
    // A wait can be relative to an event in an earlier clock segment.
    fn at(&self, tick: u64) -> u128 {
        let index = self.history.partition_point(|(end, _)| *end <= tick);
        self.history
            .get(index)
            .map_or(&self.clock, |(_, clock)| clock)
            .time_at(tick)
    }
    pub(crate) fn duration(
        &self,
        from: u64,
        d: crate::scenario::rust_api::DurationTicks,
    ) -> (u64, Option<u128>) {
        use crate::scenario::rust_api::DurationTicks::*;
        match d {
            Ticks(n) => (n, None),
            Femtoseconds(fs) => {
                let end = self.at(from).saturating_add(fs.saturating_mul(1000));
                let clock = self
                    .history
                    .iter()
                    .find(|(tick, clock)| clock.time_at(*tick) >= end)
                    .map_or(&self.clock, |(_, c)| c);
                (clock.due_tick(end).saturating_sub(from), Some(end))
            }
        }
    }
    pub(crate) fn set_virtual_end(&mut self, id: u64, end: Option<u128>) {
        if let Some(w) = self.waiters.last_mut().filter(|w| w.id == id) {
            w.virtual_end = end;
        }
    }
    pub(crate) fn monitor_duration(&mut self, id: usize, d: u128) {
        if let MonitorKind::Implies { duration, .. } = &mut self.monitors[id].kind {
            *duration = Some(d);
        }
    }
    pub(crate) fn clock_changed(&mut self, tick: u64, clock: Timeline) {
        self.history
            .push((tick, std::mem::replace(&mut self.clock, clock)));
        for w in &mut self.waiters {
            if let Some(end) = w.virtual_end
                && w.deadline > tick
            {
                w.deadline = self.clock.due_tick(end);
            }
        }
        for m in &mut self.monitors {
            if let MonitorKind::Implies {
                duration: Some(d),
                obligations,
                ..
            } = &mut m.kind
            {
                for (start, end) in obligations {
                    if *end > tick {
                        let old = &self
                            .history
                            .iter()
                            .find(|(until, _)| *until > *start)
                            .unwrap()
                            .1;
                        *end = self.clock.due_tick(old.time_at(*start).saturating_add(*d));
                    }
                }
            }
        }
        self.refresh_deadline();
    }
    fn enqueue(&mut self, ready: Ready) {
        let at = self
            .ready
            .iter()
            .position(|r| r.id > ready.id)
            .unwrap_or(self.ready.len());
        self.ready.insert(at, ready);
    }
    pub fn wait(
        &mut self,
        condition: Condition,
        within: Option<u64>,
        from: Option<u64>,
        site: Option<SourceSite>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let deadline = from
            .unwrap_or(self.now)
            .saturating_add(within.unwrap_or(u64::MAX));
        if deadline < self.now {
            let mut failure = Failure::new(
                FailureKind::WaitTimeout,
                self.now,
                "deadline already elapsed",
            );
            failure.deadline = Some(deadline);
            failure.from = from;
            failure.condition = Some(condition.describe());
            failure.site = site;
            self.enqueue(Ready {
                id,
                result: ReadyResult::Timeout(Box::new(failure)),
            });
        } else if let Condition::Level(pin, level) = condition {
            if pin < 128 && (self.pads & (1u128 << pin) != 0) == level {
                self.enqueue(Ready {
                    id,
                    result: ReadyResult::Event(Event {
                        tick: self.now,
                        kind: EventKind::Level(pin, level),
                    }),
                });
            } else {
                self.waiters.push(Waiter {
                    virtual_end: None,
                    id,
                    condition: Some(Condition::Level(pin, level)),
                    deadline,
                    unbounded: within.is_none(),
                    from,
                    registered: self.now,
                    site,
                    sleep: false,
                });
                self.earliest = self.earliest.min(deadline);
            }
        } else {
            self.waiters.push(Waiter {
                virtual_end: None,
                id,
                condition: Some(condition),
                deadline,
                unbounded: within.is_none(),
                from,
                registered: self.now,
                site,
                sleep: false,
            });
            self.earliest = self.earliest.min(deadline);
        }
        id
    }
    pub fn sleep(&mut self, duration: u64, site: Option<SourceSite>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let target = self.now.saturating_add(duration);
        if duration == 0 {
            self.enqueue(Ready {
                id,
                result: ReadyResult::Sleep,
            });
        } else {
            self.waiters.push(Waiter {
                virtual_end: None,
                id,
                condition: None,
                deadline: target,
                unbounded: false,
                from: None,
                registered: self.now,
                site,
                sleep: true,
            });
            self.earliest = self.earliest.min(target.saturating_sub(1));
        }
        id
    }
    pub fn pop_ready(&mut self) -> Option<Ready> {
        let ready = self.ready.pop_front()?;
        self.zero_resumptions += 1;
        if self.zero_resumptions > 100_000 {
            self.fail(Failure::new(
                FailureKind::ScriptError,
                self.now,
                format!("no progress at tick {}", self.now),
            ));
        }
        Some(ready)
    }
    pub fn has_ready(&self) -> bool {
        !self.ready.is_empty()
    }
    pub fn earliest_interest(&self) -> u64 {
        self.earliest
    }
    pub fn has_pending(&self) -> bool {
        !self.waiters.is_empty() || self.obligation_count != 0
    }
    pub fn pending(&self) -> Vec<PendingWait> {
        self.waiters
            .iter()
            .map(|w| PendingWait {
                description: w
                    .condition
                    .as_ref()
                    .map_or("sleep".into(), Condition::describe),
                site: w.site.clone(),
                deadline: (!w.unbounded).then_some(w.deadline),
            })
            .collect()
    }
    pub fn queue_input(&mut self, action: Action) {
        self.queue_input_at(action, None);
    }
    pub fn queue_input_at(&mut self, action: Action, site: Option<SourceSite>) {
        self.inputs.push((action, site));
    }
    pub fn take_inputs(&mut self) -> Vec<(Action, Option<SourceSite>)> {
        std::mem::take(&mut self.inputs)
    }
    pub fn has_inputs(&self) -> bool {
        !self.inputs.is_empty()
    }
    pub fn rng(&mut self, name: &str) -> Result<Rng, String> {
        self.streams.claim(self.outcome.seed, name)
    }
    pub fn log(&mut self, text: impl Into<String>) {
        self.outcome.log.push((self.now, text.into()));
    }
    pub fn count(&mut self, condition: Condition) -> usize {
        self.count_at(condition, None)
    }
    pub fn count_at(&mut self, condition: Condition, site: Option<SourceSite>) -> usize {
        let id = self.counters.len();
        self.counters.push(Counter {
            condition,
            registered: self.now,
            value: 0,
            site,
        });
        id
    }
    pub fn count_value(&self, id: usize) -> Option<u64> {
        self.counters.get(id).map(|c| c.value)
    }
    pub fn expect_count(&mut self, id: usize, expected: u64) -> Result<(), Failure> {
        let actual = self
            .count_value(id)
            .ok_or_else(|| Failure::new(FailureKind::ScriptError, self.now, "unknown counter"))?;
        if actual == expected {
            Ok(())
        } else {
            let mut f = Failure::new(
                FailureKind::CountMismatch,
                self.now,
                format!("expected {expected} events, observed {actual}"),
            );
            f.site = self.counters[id].site.clone();
            Err(f)
        }
    }
    pub fn always(&mut self, state: State, description: Option<String>) -> usize {
        self.add_monitor(MonitorKind::Always(state), description)
    }
    pub fn never(&mut self, condition: Condition, description: Option<String>) -> usize {
        self.add_monitor(MonitorKind::Never(condition), description)
    }
    pub fn implies(
        &mut self,
        trigger: Condition,
        response: Condition,
        within: u64,
        description: Option<String>,
    ) -> usize {
        self.add_monitor(
            MonitorKind::Implies {
                trigger,
                response,
                within,
                duration: None,
                obligations: vec![],
            },
            description,
        )
    }
    fn add_monitor(&mut self, kind: MonitorKind, description: Option<String>) -> usize {
        let id = self.monitors.len();
        if let MonitorKind::Always(state) = &kind
            && !state.test(self.pads)
        {
            let mut f = Failure::new(
                FailureKind::MonitorViolation,
                self.now,
                format!("always state became false: {}", state.describe()),
            );
            f.condition = Some(state.describe());
            f.monitor = description.clone();
            self.fail(f);
        }
        self.monitors.push(Monitor {
            kind,
            registered: self.now,
            active: true,
            description,
            site: None,
        });
        id
    }
    pub fn set_monitor_site(&mut self, id: usize, site: SourceSite) {
        if let Some(monitor) = self.monitors.get_mut(id) {
            monitor.site = Some(site.clone());
        }
        if let Some(failure) = self.outcome.failure.as_mut()
            && failure.kind == FailureKind::MonitorViolation
            && failure.tick == self.now
            && failure.site.is_none()
        {
            failure.site = Some(site);
        }
    }
    pub fn stop_monitor(&mut self, id: usize) {
        if let Some(m) = self.monitors.get_mut(id) {
            m.active = false;
        }
        self.refresh_deadline();
    }
    pub fn pending_obligations(&self) -> usize {
        self.monitors
            .iter()
            .filter(|m| m.active)
            .map(|m| match &m.kind {
                MonitorKind::Implies { obligations, .. } => obligations.len(),
                _ => 0,
            })
            .sum()
    }
    pub fn fail(&mut self, mut failure: Failure) {
        if self.outcome.failure.is_none() {
            failure.pending = self.pending();
            failure.pads = Some(self.pads);
            self.outcome.failure = Some(failure);
        }
    }
    pub fn observe(&mut self, tick: u64, pads: u128, events: &[Event]) {
        let pads_changed = pads != self.pads;
        self.now = tick;
        self.pads = pads;
        self.zero_resumptions = 0;
        self.outcome.end_tick = tick;
        if events.is_empty() && !pads_changed && tick <= self.earliest {
            return;
        }
        if !events.is_empty() {
            for counter in &mut self.counters {
                if counter.registered < tick {
                    counter.value += events
                        .iter()
                        .filter(|e| counter.condition.matches(e))
                        .count() as u64;
                }
            }
        }
        let mut violation = None;
        for monitor in &mut self.monitors {
            if !monitor.active {
                continue;
            }
            match &mut monitor.kind {
                MonitorKind::Always(state) if pads_changed && !state.test(pads) => {
                    violation = Some((
                        format!("always state became false: {}", state.describe()),
                        state.describe(),
                        None,
                        None,
                        monitor.description.clone(),
                        monitor.site.clone(),
                    ))
                }
                MonitorKind::Never(cond)
                    if monitor.registered < tick && events.iter().any(|e| cond.matches(e)) =>
                {
                    let matched = events.iter().find(|e| cond.matches(e)).unwrap();
                    violation = Some((
                        format!("never event matched: {}", matched.kind.describe()),
                        cond.describe(),
                        None,
                        None,
                        monitor.description.clone(),
                        monitor.site.clone(),
                    ))
                }
                MonitorKind::Implies {
                    trigger,
                    response,
                    within,
                    duration,
                    obligations,
                } => {
                    if monitor.registered < tick {
                        for e in events.iter().filter(|e| trigger.matches(e)) {
                            let deadline = duration.map_or_else(
                                || e.tick.saturating_add(*within),
                                |d| {
                                    self.clock
                                        .due_tick(self.clock.time_at(e.tick).saturating_add(d))
                                },
                            );
                            obligations.push((e.tick, deadline));
                        }
                    }
                    if events.iter().any(|e| response.matches(e)) {
                        obligations.retain(|&(_, d)| d < tick);
                    }
                    if let Some(&(trigger_tick, deadline)) =
                        obligations.iter().find(|&&(_, d)| d < tick)
                    {
                        violation = Some((
                            "implication response deadline elapsed".into(),
                            format!(
                                "{} -> {} within {}",
                                trigger.describe(),
                                response.describe(),
                                crate::scenario::time::format_tick(
                                    *within,
                                    self.outcome.sys_clk_hz
                                )
                            ),
                            Some(trigger_tick),
                            Some(deadline),
                            monitor.description.clone(),
                            monitor.site.clone(),
                        ));
                    }
                }
                _ => {}
            }
            if violation.is_some() {
                break;
            }
        }
        if let Some((message, condition, trigger_tick, deadline, monitor, site)) = violation {
            let mut f = Failure::new(FailureKind::MonitorViolation, tick, message);
            f.condition = Some(condition);
            f.trigger_tick = trigger_tick;
            f.deadline = deadline;
            f.monitor = monitor;
            f.site = site;
            self.fail(f);
        }
        let mut remaining = Vec::new();
        let waiters = std::mem::take(&mut self.waiters);
        for waiter in waiters {
            let result = if waiter.sleep {
                (tick >= waiter.deadline).then_some(ReadyResult::Sleep)
            } else {
                let match_event = waiter.condition.as_ref().and_then(|condition| {
                    if let Condition::Level(pin, level) = condition
                        && *pin < 128
                        && (pads & (1u128 << pin) != 0) == *level
                        && tick <= waiter.deadline
                    {
                        return Some(Event {
                            tick,
                            kind: EventKind::Level(*pin, *level),
                        });
                    }
                    if waiter.registered < tick {
                        events
                            .iter()
                            .find(|e| e.tick <= waiter.deadline && condition.matches(e))
                            .cloned()
                    } else {
                        None
                    }
                });
                if let Some(event) = match_event {
                    Some(ReadyResult::Event(event))
                } else if waiter.deadline < tick {
                    let mut f =
                        Failure::new(FailureKind::WaitTimeout, tick, "wait deadline elapsed");
                    f.condition = waiter.condition.as_ref().map(Condition::describe);
                    f.deadline = Some(waiter.deadline);
                    f.from = waiter.from;
                    f.site = waiter.site.clone();
                    Some(ReadyResult::Timeout(Box::new(f)))
                } else {
                    None
                }
            };
            if let Some(result) = result {
                self.enqueue(Ready {
                    id: waiter.id,
                    result,
                });
            } else {
                remaining.push(waiter);
            }
        }
        self.waiters = remaining;
        self.refresh_deadline();
    }
    fn refresh_deadline(&mut self) {
        self.earliest = self
            .waiters
            .iter()
            .map(|w| {
                if w.sleep {
                    w.deadline.saturating_sub(1)
                } else {
                    w.deadline
                }
            })
            .min()
            .unwrap_or(u64::MAX);
        self.obligation_count = 0;
        for monitor in &self.monitors {
            if monitor.active
                && let MonitorKind::Implies { obligations, .. } = &monitor.kind
            {
                self.obligation_count += obligations.len();
                if let Some((_, deadline)) = obligations.iter().min_by_key(|(_, deadline)| deadline)
                {
                    self.earliest = self.earliest.min(*deadline);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_distinguishes_unbounded_from_max_deadline() {
        let mut engine = Engine::new(0, 0, 125_000_000);
        engine.wait(Condition::Rise(9), None, None, None);
        engine.wait(Condition::Rise(8), Some(u64::MAX), None, None);
        let pending = engine.pending();
        assert_eq!(pending[0].deadline, None);
        assert_eq!(pending[1].deadline, Some(u64::MAX));
    }
    fn engine() -> Engine {
        Engine::new(0, 0, 1_000_000)
    }
    #[test]
    fn inclusive_deadline_and_overshoot() {
        let mut e = engine();
        let id = e.wait(Condition::Rise(2), Some(5), None, None);
        e.observe(
            5,
            4,
            &[Event {
                tick: 5,
                kind: EventKind::Rise(2),
            }],
        );
        assert_eq!(e.pop_ready().unwrap().id, id);
        let mut e = engine();
        e.wait(Condition::Rise(2), Some(5), None, None);
        e.observe(6, 0, &[]);
        assert!(matches!(
            e.pop_ready().unwrap().result,
            ReadyResult::Timeout(_)
        ));
    }
    #[test]
    fn edges_are_later_and_levels_are_immediate() {
        let mut e = engine();
        e.pads = 4;
        let id = e.wait(Condition::Level(2, true), None, None, None);
        assert_eq!(e.pop_ready().unwrap().id, id);
        e.wait(Condition::Rise(2), None, None, None);
        e.observe(
            0,
            4,
            &[Event {
                tick: 0,
                kind: EventKind::Rise(2),
            }],
        );
        assert!(e.pop_ready().is_none());
    }
    #[test]
    fn from_deadline_in_past_times_out_now() {
        let mut e = engine();
        e.now = 10;
        e.wait(Condition::Rise(1), Some(2), Some(3), None);
        assert!(matches!(
            e.pop_ready().unwrap().result,
            ReadyResult::Timeout(_)
        ));
    }
    #[test]
    fn implications_share_response_and_violate_after_deadline() {
        let mut e = engine();
        e.implies(Condition::Rise(1), Condition::Rise(2), 2, None);
        e.observe(
            1,
            2,
            &[Event {
                tick: 1,
                kind: EventKind::Rise(1),
            }],
        );
        e.observe(
            2,
            0,
            &[
                Event {
                    tick: 2,
                    kind: EventKind::Rise(1),
                },
                Event {
                    tick: 2,
                    kind: EventKind::Rise(2),
                },
            ],
        );
        assert!(e.outcome.failure.is_none());
        e.observe(
            3,
            2,
            &[Event {
                tick: 3,
                kind: EventKind::Rise(1),
            }],
        );
        e.observe(6, 0, &[]);
        let failure = e.outcome.failure.unwrap();
        assert_eq!(failure.kind, FailureKind::MonitorViolation);
        assert_eq!(
            failure.condition.as_deref(),
            Some("rise(gpio1) -> rise(gpio2) within 2us")
        );
    }
    #[test]
    fn named_rng_streams() {
        let mut e = engine();
        assert!(e.rng("a").is_ok());
        assert!(e.rng("a").is_err());
    }
    #[test]
    fn ready_waiters_and_inputs_keep_registration_order() {
        let mut e = engine();
        let a = e.wait(Condition::Rise(1), None, None, None);
        let b = e.wait(Condition::Rise(1), None, None, None);
        e.observe(
            1,
            2,
            &[Event {
                tick: 1,
                kind: EventKind::Rise(1),
            }],
        );
        assert_eq!(e.pop_ready().unwrap().id, a);
        e.queue_input(Action::Button {
            name: "a".into(),
            pressed: true,
        });
        assert_eq!(e.pop_ready().unwrap().id, b);
        e.queue_input(Action::Button {
            name: "b".into(),
            pressed: true,
        });
        assert!(
            matches!(&e.take_inputs()[..],[(Action::Button {name:a,..},_), (Action::Button {name:b,..},_)] if a=="a" && b=="b")
        );
    }
    #[test]
    fn always_never_and_counters_use_boundary_observation() {
        let mut e = engine();
        e.pads = 2;
        e.always(State::Level(1, true), None);
        let counter = e.count(Condition::Rise(2));
        e.never(Condition::Fall(3), None);
        e.observe(
            1,
            6,
            &[Event {
                tick: 1,
                kind: EventKind::Rise(2),
            }],
        );
        assert_eq!(e.count_value(counter), Some(1));
        assert!(e.expect_count(counter, 1).is_ok());
        e.observe(
            2,
            6,
            &[Event {
                tick: 2,
                kind: EventKind::Fall(3),
            }],
        );
        let failure = e.outcome.failure.unwrap();
        assert_eq!(failure.kind, FailureKind::MonitorViolation);
        assert_eq!(failure.condition.as_deref(), Some("fall(gpio3)"));
        let mut e = engine();
        let counter = e.count(Condition::Rise(2));
        assert_eq!(
            e.expect_count(counter, 1).unwrap_err().kind,
            FailureKind::CountMismatch
        );
        let mut e = engine();
        e.always(State::Level(1, true), None);
        let failure = e.outcome.failure.unwrap();
        assert_eq!(failure.kind, FailureKind::MonitorViolation);
        assert_eq!(failure.condition.as_deref(), Some("gpio1 high"));
    }
    #[test]
    fn sleep_overshoot_and_zero_time_guard() {
        let mut e = engine();
        let id = e.sleep(5, None);
        e.observe(7, 0, &[]);
        assert_eq!(e.pop_ready().unwrap().id, id);
        let mut e = engine();
        for _ in 0..100_001 {
            e.sleep(0, None);
            e.pop_ready();
        }
        assert_eq!(e.outcome.failure.unwrap().kind, FailureKind::ScriptError);
    }
}
