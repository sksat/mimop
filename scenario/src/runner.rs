//! Single-step boundary driver.

use crate::engine::{Engine, Event, EventKind};
use crate::frames::{FrameHistory, frame_head};
use crate::report::{Failure, FailureKind, InputRecord, RecentGpioEdge, ScenarioOutcome};
use crate::rust_api::{self, Scenario, Task};
use mimop_core::board::Board;
use mimop_core::board_io::BoardInput;
use mimop_record::input::{Action, EthernetInput};
use mimop_record::session::{
    CableFrame, SCENARIO_SOURCE, Session, SessionOptions, SessionReport, UART_PORTS,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

#[derive(Clone, Copy, Debug, Default)]
pub struct RunConfig {
    pub seed: u64,
    pub limit_ticks: Option<u64>,
}
pub struct Runner<'a, B: Board + BoardInput + ?Sized> {
    board: &'a mut B,
    session: Option<Session<'a>>,
    config: RunConfig,
    #[cfg(test)]
    force_observe: bool,
}

/// Repeated `resume` calls after `Done` return the same outcome.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Progress {
    Running,
    Done(ScenarioOutcome),
}

#[derive(Default)]
struct CableLog {
    frames: Vec<CableFrame>,
    copied: usize,
}

/// Persistent boundary state; the board is supplied separately on every resume.
pub struct ScenarioRun<'a> {
    session: Session<'a>,
    config: RunConfig,
    cursors: [usize; UART_PORTS],
    lines: [Vec<u8>; UART_PORTS],
    uart_lines: [Vec<String>; UART_PORTS],
    pads: u64,
    recorded_entries: usize,
    input_base: Option<usize>,
    observed_tx_total: usize,
    events: Vec<Event>,
    completed: Vec<Event>,
    input_sites: Vec<Option<crate::report::SourceSite>>,
    frames: FrameHistory,
    cable: Option<CableLog>,
    recent_gpio: Vec<RecentGpioEdge>,
    shared: Rc<RefCell<rust_api::Shared>>,
    driver: Option<Box<dyn BoundaryDriver>>,
    earliest: u64,
    hz: u64,
    pending: bool,
    done: Option<ScenarioOutcome>,
    #[cfg(test)]
    force_observe: bool,
}
/// Pin names shared by runtime lookup and generated declarations.
pub fn pin_aliases<B: Board + BoardInput + ?Sized>(name: &str, board: &B) -> Vec<(String, u8)> {
    let gpio_count = board.gpio_output_state().pin_count;
    let mut pins = Vec::new();
    // The UNO resolves RP-style `GPn`/`gpion` through its flat pin index;
    // declaring them would let an RP scenario type-check against UNO pins.
    let prefixes: &[&str] = if name == "arduino-uno" {
        &["D", "A", "PB", "PC", "PD"]
    } else {
        &["GP", "gpio", "D", "A", "PA", "PB", "PC", "PD"]
    };
    for prefix in prefixes {
        for n in 0..64 {
            let alias = format!("{prefix}{n}");
            if let Some(pin) = board.pin_by_name(&alias)
                && pin < gpio_count
            {
                pins.push((alias, pin));
            }
        }
    }
    if matches!(name, "nrf52840-dk" | "xiao-nrf52840") {
        for alias in (0..gpio_count)
            .map(|n| format!("P{}.{:02}", n / 32, n % 32))
            .chain(["LED1", "LED2", "LED3", "LED4", "RED", "GREEN", "BLUE"].map(String::from))
        {
            if let Some(pin) = board.pin_by_name(&alias) {
                pins.push((alias, pin));
            }
        }
    }
    pins
}
/// Access to the simulation at instruction boundaries for a scripting runtime.
#[derive(Clone)]
pub struct DriverContext(Rc<RefCell<rust_api::Shared>>);

impl DriverContext {
    pub fn engine(&self) -> std::cell::Ref<'_, crate::engine::Engine> {
        std::cell::Ref::map(self.0.borrow(), |s| &s.engine)
    }
    pub fn engine_mut(&self) -> std::cell::RefMut<'_, crate::engine::Engine> {
        std::cell::RefMut::map(self.0.borrow_mut(), |s| &mut s.engine)
    }
    pub fn capabilities(&self) -> mimop_core::board_io::InputCapabilities {
        self.0.borrow().caps.clone()
    }
    pub fn fault_capabilities(&self) -> mimop_core::fault::FaultCapabilities {
        self.0.borrow().fault_caps.clone()
    }
    pub fn pin_count(&self) -> u8 {
        self.0.borrow().pin_count
    }
    pub fn pin(&self, alias: &str) -> Option<u8> {
        self.0.borrow().pins.get(alias).copied()
    }
}

/// Run ready tasks until the next board event is needed.
pub trait BoundaryDriver {
    fn quiesce(&mut self, shared: &DriverContext);
    fn settled(&self) -> bool;
}
struct RustDriver {
    main: Option<Task>,
    spawned: Vec<Task>,
}
impl BoundaryDriver for RustDriver {
    fn quiesce(&mut self, shared: &DriverContext) {
        ScenarioRun::quiesce(&shared.0, &mut self.main, &mut self.spawned);
    }
    fn settled(&self) -> bool {
        self.main.is_none() && self.spawned.is_empty()
    }
}
fn assemble_line(
    lines: &mut [Vec<u8>; UART_PORTS],
    port: usize,
    byte: u8,
    tick: u64,
) -> Option<Event> {
    if byte != b'\n' {
        lines[port].push(byte);
        return None;
    }
    let mut line = std::mem::take(&mut lines[port]);
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Some(Event {
        tick,
        kind: EventKind::UartLine(port as u8, String::from_utf8_lossy(&line).into_owned()),
    })
}
impl<'a, B: Board + BoardInput + ?Sized> Runner<'a, B> {
    pub fn new(board: &'a mut B, config: RunConfig) -> Self {
        Self::with_session(
            board,
            Session::new(SessionOptions { step_mode: true }),
            config,
        )
    }
    pub fn with_session(board: &'a mut B, session: Session<'a>, config: RunConfig) -> Self {
        Self {
            board,
            session: Some(session),
            config,
            #[cfg(test)]
            force_observe: false,
        }
    }
    pub fn session_mut(&mut self) -> &mut Session<'a> {
        self.session.as_mut().expect("session is active")
    }
    pub fn board_mut(&mut self) -> &mut B {
        self.board
    }
    pub fn finish(self) -> Result<SessionReport, String> {
        self.session.expect("session is active").finish(self.board)
    }
    pub fn run<F, Fut>(&mut self, script: F) -> ScenarioOutcome
    where
        F: FnOnce(Scenario) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + 'static,
    {
        self.run_with_initial_hook(script, |_, _| Ok(()))
    }
    /// The hook runs after tick-zero script inputs have been applied and before the first instruction.
    pub fn run_with_initial_hook<F, Fut, H>(&mut self, script: F, hook: H) -> ScenarioOutcome
    where
        F: FnOnce(Scenario) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + 'static,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        self.run_driver_with_initial_hook(
            |shared| RustDriver {
                main: Some(Box::pin(script(Scenario { shared: shared.0 }))),
                spawned: vec![],
            },
            hook,
        )
    }
    pub fn run_driver_with_initial_hook<D, F, H>(&mut self, driver: F, hook: H) -> ScenarioOutcome
    where
        D: BoundaryDriver + 'static,
        F: FnOnce(DriverContext) -> D,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        let mut run = ScenarioRun::start_driver(
            self.board,
            self.session.take().expect("session is active"),
            self.config,
            driver,
            hook,
        );
        #[cfg(test)]
        {
            run.force_observe = self.force_observe;
        }
        let outcome = match run.resume(self.board, u64::MAX) {
            Progress::Done(outcome) => outcome,
            Progress::Running => unreachable!(),
        };
        self.session = Some(run.into_session());
        outcome
    }
}
impl<'a> ScenarioRun<'a> {
    /// Tick at which the run fails, valid until the next clock change.
    fn limit(&self) -> u64 {
        self.config
            .limit_ticks
            .unwrap_or_else(|| self.session.deadline())
    }
    pub fn start<B, F, Fut, H>(
        board: &mut B,
        session: Session<'a>,
        config: RunConfig,
        script: F,
        hook: H,
    ) -> Self
    where
        B: Board + BoardInput + ?Sized,
        F: FnOnce(Scenario) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + 'static,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        Self::start_rust(board, session, config, script, hook)
    }
    pub fn start_rust<B, F, Fut, H>(
        board: &mut B,
        session: Session<'a>,
        config: RunConfig,
        script: F,
        hook: H,
    ) -> Self
    where
        B: Board + BoardInput + ?Sized,
        F: FnOnce(Scenario) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + 'static,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        Self::start_driver(
            board,
            session,
            config,
            |shared| RustDriver {
                main: Some(Box::pin(script(Scenario { shared: shared.0 }))),
                spawned: vec![],
            },
            hook,
        )
    }
    pub fn start_driver<B, D, F, H>(
        board: &mut B,
        mut session: Session<'a>,
        config: RunConfig,
        driver: F,
        hook: H,
    ) -> Self
    where
        B: Board + BoardInput + ?Sized,
        D: BoundaryDriver + 'static,
        F: FnOnce(DriverContext) -> D,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        let tick = board.current_tick().0;
        if config.limit_ticks.is_none() && !session.has_duration() {
            session.set_duration(board, 10_000_000_000_000_000_000);
        }
        session.track_time(board);
        let hz = board.sys_clk_hz();
        let caps = board.input_capabilities();
        let ethernet = caps.ethernet;
        let gpio_count = board.gpio_output_state().pin_count;
        let pins = pin_aliases(board.board_name(), board)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let shared = rust_api::shared(
            Engine::with_clock(config.seed, tick, session.timeline().unwrap().clone()),
            caps,
            board.fault_capabilities(),
            gpio_count,
            pins,
        );
        let mut run = Self {
            recorded_entries: session.applied_log().entries.len(),
            session,
            config,
            cursors: [0; UART_PORTS],
            lines: std::array::from_fn(|_| vec![]),
            uart_lines: std::array::from_fn(|_| vec![]),
            pads: 0,
            input_base: None,
            observed_tx_total: 0,
            events: vec![],
            completed: vec![],
            input_sites: vec![],
            frames: FrameHistory::default(),
            cable: None,
            recent_gpio: vec![],
            shared: shared.clone(),
            driver: None,
            earliest: 0,
            hz,
            pending: false,
            done: None,
            #[cfg(test)]
            force_observe: false,
        };
        if let Err(msg) = run.session.apply_due_now(board).and_then(|()| {
            if ethernet {
                run.session.observe_frames(board)?;
            }
            Ok(())
        }) {
            shared
                .borrow_mut()
                .engine
                .fail(Failure::new(FailureKind::InputRejected, tick, msg));
        }
        run.pads = run.sample(board);
        shared.borrow_mut().engine.pads = run.pads;
        for port in 0..UART_PORTS {
            run.cursors[port] = run.session.uart_tx(port as u8).len();
        }
        run.observed_tx_total = run.session.uart_tx_total();
        let mut driver = driver(DriverContext(shared.clone()));
        driver.quiesce(&DriverContext(shared.clone()));
        run.apply_inputs(board, &shared);
        if shared.borrow().engine.outcome.failure.is_none()
            && let Err(msg) = hook(&mut run.session, board)
        {
            shared
                .borrow_mut()
                .engine
                .fail(Failure::new(FailureKind::ScriptError, tick, msg));
        }
        run.earliest = shared.borrow().engine.earliest_interest();
        run.pending = shared.borrow().engine.has_pending();
        run.driver = Some(Box::new(driver));
        run
    }
    pub fn keep_cable_frames(&mut self) {
        self.cable.get_or_insert_with(CableLog::default);
    }
    pub fn take_cable_frames(&mut self) -> Vec<CableFrame> {
        let Some(log) = &mut self.cable else {
            return vec![];
        };
        // Inputs at the last boundary may never see another observation.
        // Leave them in the session until the script has seen the boundary.
        let pending = self.session.observed_frames();
        log.frames.extend_from_slice(&pending[log.copied..]);
        log.copied = pending.len();
        std::mem::take(&mut log.frames)
    }
    pub fn session(&self) -> &Session<'a> {
        &self.session
    }
    pub fn config(&self) -> RunConfig {
        self.config
    }
    pub fn finish(
        self,
        board: &mut (impl Board + BoardInput + ?Sized),
    ) -> Result<SessionReport, String> {
        self.session.finish(board)
    }
    pub fn into_session(self) -> Session<'a> {
        self.session
    }
    fn sample<B: Board + BoardInput + ?Sized>(&self, board: &B) -> u64 {
        board.gpio_pad_levels().unwrap_or_else(|| {
            let gpio = board.gpio_output_state();
            gpio.output & gpio.output_enable
        })
    }
    #[cfg(test)]
    fn force_observe(&self) -> bool {
        self.force_observe
    }
    #[cfg(not(test))]
    fn force_observe(&self) -> bool {
        false
    }
    fn observe(&mut self, tick: u64, pads: u64, total: usize) {
        let changed = pads ^ self.pads;
        self.events.clear();
        self.observed_tx_total = total;
        for pin in 0..64 {
            if changed & (1u64 << pin) != 0 {
                if self.recent_gpio.len() == 16 {
                    self.recent_gpio.remove(0);
                }
                self.recent_gpio.push(RecentGpioEdge {
                    tick,
                    pin,
                    level: pads & (1u64 << pin) != 0,
                });
                self.events.push(Event {
                    tick,
                    kind: if pads & (1u64 << pin) != 0 {
                        EventKind::Rise(pin)
                    } else {
                        EventKind::Fall(pin)
                    },
                });
            }
        }
        self.pads = pads;
        self.completed.clear();
        for port in 0..UART_PORTS {
            let bytes = self.session.uart_tx(port as u8);
            for &byte in &bytes[self.cursors[port]..] {
                self.events.push(Event {
                    tick,
                    kind: EventKind::UartByte(port as u8, byte),
                });
                if let Some(line) = assemble_line(&mut self.lines, port, byte, tick) {
                    if let EventKind::UartLine(_, text) = &line.kind {
                        self.uart_lines[port].push(text.clone());
                        if self.uart_lines[port].len() > 8 {
                            self.uart_lines[port].remove(0);
                        }
                    }
                    self.completed.push(line);
                }
            }
            self.cursors[port] = bytes.len();
        }
        let frames = self.session.take_observed_frames();
        if let Some(log) = &mut self.cable {
            log.frames.extend_from_slice(&frames[log.copied..]);
            log.copied = 0;
        }
        self.frames
            .finish_boundary(tick, &mut self.events, &mut self.completed, frames);
    }
    fn collect_inputs(&mut self, outcome: &mut ScenarioOutcome) -> Option<(String, usize)> {
        let mut first_drop = None;
        for entry in &self.session.applied_log().entries[self.recorded_entries..] {
            if entry.source != SCENARIO_SOURCE {
                continue;
            }
            // Session input IDs also count host inputs and earlier runs.
            let Some(index) = self
                .input_base
                .and_then(|base| entry.index.checked_sub(base))
            else {
                continue;
            };
            if index == outcome.inputs.len() {
                let (action, requested_bytes) = match &entry.action {
                    Action::Ethernet(EthernetInput::Frame(data)) => (
                        format!(
                            "Ethernet(Frame({} bytes, head={}))",
                            data.len(),
                            frame_head(data)
                        ),
                        None,
                    ),
                    Action::Uart { bytes, .. } => {
                        (format!("{:?}", entry.action), Some(bytes.clone()))
                    }
                    _ => (format!("{:?}", entry.action), None),
                };
                outcome.inputs.push(InputRecord {
                    index,
                    tick: entry.applied_tick,
                    action,
                    requested_bytes,
                    accepted: vec![],
                    continuations: vec![],
                    drops: vec![],
                });
            }
            let record = &mut outcome.inputs[index];
            record.accepted.extend_from_slice(&entry.delivered);
            if let Some(next) = &entry.continuation {
                record.continuations.push(next.tick);
            }
            record.drops.extend(entry.warnings.iter().cloned());
            if first_drop.is_none() {
                first_drop = entry.warnings.first().cloned().map(|s| (s, index));
            }
        }
        self.recorded_entries = self.session.applied_log().entries.len();
        first_drop
    }
    fn apply_inputs<B: Board + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
        shared: &Rc<RefCell<rust_api::Shared>>,
    ) {
        if shared.borrow().engine.outcome.failure.is_some() {
            return;
        }
        let now = board.current_tick().0;
        if !shared.borrow().engine.has_inputs()
            && self.session.next_stop().is_none_or(|due| due > now)
        {
            return;
        }
        if let Err(msg) = self.session.apply_due_now(board) {
            let tick = board.current_tick().0;
            shared
                .borrow_mut()
                .engine
                .fail(Failure::new(FailureKind::InputRejected, tick, msg));
            return;
        }
        let actions = shared.borrow_mut().engine.take_inputs();
        for (action, site) in actions {
            if let Action::Button { name, .. } = &action
                && name.eq_ignore_ascii_case("bootsel")
            {
                shared
                    .borrow_mut()
                    .engine
                    .outcome
                    .warnings
                    .push("bootsel has no SoC-visible effect".into());
            }
            match self.session.push_scenario_input(board, action) {
                Ok(index) => {
                    self.input_base.get_or_insert(index);
                }
                Err(msg) => {
                    let tick = board.current_tick().0;
                    let mut failure = Failure::new(FailureKind::InputRejected, tick, msg);
                    failure.site = site;
                    shared.borrow_mut().engine.fail(failure);
                    break;
                }
            }
            self.input_sites.push(site);
        }
        let mut borrow = shared.borrow_mut();
        if let Some((msg, index)) = self.collect_inputs(&mut borrow.engine.outcome) {
            let tick = board.current_tick().0;
            let mut failure = Failure::new(FailureKind::InputRejected, tick, msg);
            failure.site = self.input_sites.get(index).cloned().flatten();
            borrow.engine.fail(failure);
        }
    }
    fn poll_tasks(
        shared: &Rc<RefCell<rust_api::Shared>>,
        main: &mut Option<Task>,
        spawned: &mut Vec<Task>,
    ) -> bool {
        let mut cx = Context::from_waker(Waker::noop());
        let mut progress = false;
        if let Some(task) = main.as_mut()
            && let Poll::Ready(result) = task.as_mut().poll(&mut cx)
        {
            progress = true;
            *main = None;
            if let Err(f) = result {
                shared.borrow_mut().engine.fail(f);
            }
        }
        if !shared.borrow().spawned.is_empty() {
            progress = true;
        }
        spawned.append(&mut shared.borrow_mut().spawned);
        let mut i = 0;
        while i < spawned.len() {
            if let Poll::Ready(result) = spawned[i].as_mut().poll(&mut cx) {
                progress = true;
                drop(spawned.remove(i));
                if let Err(f) = result {
                    shared.borrow_mut().engine.fail(f);
                }
            } else {
                i += 1;
            }
        }
        if !shared.borrow().spawned.is_empty() {
            progress = true;
        }
        spawned.append(&mut shared.borrow_mut().spawned);
        progress
    }
    fn quiesce(
        shared: &Rc<RefCell<rust_api::Shared>>,
        main: &mut Option<Task>,
        spawned: &mut Vec<Task>,
    ) {
        loop {
            if shared.borrow().engine.outcome.failure.is_some() {
                break;
            }
            let progress = Self::poll_tasks(shared, main, spawned);
            let ready = { shared.borrow_mut().engine.pop_ready() };
            if let Some(ready) = ready {
                shared.borrow_mut().results.insert(ready.id, ready.result);
                continue;
            }
            if !progress {
                break;
            }
        }
    }
    /// Runs complete boundary iterations until termination or the entry tick budget is reached.
    pub fn resume<B: Board + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
        max_ticks: u64,
    ) -> Progress {
        if let Some(outcome) = &self.done {
            return Progress::Done(outcome.clone());
        }
        let budget_end = board.current_tick().0.saturating_add(max_ticks);
        loop {
            if self.shared.borrow().engine.outcome.failure.is_some() {
                break;
            }
            if self.session.interrupted() {
                self.shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::RunLimit,
                    board.current_tick().0,
                    "interrupted",
                ));
                break;
            }
            let settled = self.driver.as_ref().expect("driver initialized").settled();
            let scenario_inputs_pending =
                (settled || !self.pending) && self.session.pending_scenario_inputs() != 0;
            if settled && !scenario_inputs_pending {
                let obligations = self.shared.borrow().engine.pending_obligations();
                if obligations > 0 {
                    self.shared.borrow_mut().engine.fail(Failure::new(
                        FailureKind::Inconclusive,
                        board.current_tick().0,
                        format!("{obligations} monitor obligation(s) pending"),
                    ));
                } else {
                    let mut state = self.shared.borrow_mut();
                    for wait in state.engine.pending() {
                        state
                            .engine
                            .outcome
                            .warnings
                            .push(format!("abandoned wait: {}", wait.description));
                    }
                    state.engine.outcome.passed = true;
                }
                break;
            }
            if board.is_halted() {
                let reason = board.halt_reason().unwrap_or("board halted");
                self.shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::BoardHalted,
                    board.current_tick().0,
                    reason,
                ));
                break;
            }
            if board.current_tick().0 >= self.limit() {
                self.shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::RunLimit,
                    board.current_tick().0,
                    "run limit reached",
                ));
                break;
            }
            if !self.pending && !scenario_inputs_pending {
                self.shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::Stalled,
                    board.current_tick().0,
                    "no pending wait or monitor obligation",
                ));
                break;
            }
            if max_ticks != u64::MAX && board.current_tick().0 >= budget_end {
                return Progress::Running;
            }
            match self.session.step_boundary(board) {
                Ok(true) => {}
                Ok(false) => {
                    self.shared.borrow_mut().engine.fail(Failure::new(
                        if board.is_halted() {
                            FailureKind::BoardHalted
                        } else {
                            FailureKind::Stalled
                        },
                        board.current_tick().0,
                        board.halt_reason().unwrap_or("board made no progress"),
                    ));
                    break;
                }
                Err(msg) => {
                    self.shared.borrow_mut().engine.fail(Failure::new(
                        FailureKind::InputRejected,
                        board.current_tick().0,
                        msg,
                    ));
                    break;
                }
            }
            let tick = board.current_tick().0;
            // The step may have changed the clock, and with it the tick of the deadline.
            if tick > self.limit() {
                self.shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::RunLimit,
                    tick,
                    "run limit reached",
                ));
                break;
            }
            let clock = self.session.timeline().unwrap();
            if self.hz != clock.hz() {
                self.hz = clock.hz();
                let mut state = self.shared.borrow_mut();
                state.engine.clock_changed(tick, clock.clone());
                self.earliest = state.engine.earliest_interest();
            }
            let pads = self.sample(board);
            let total = self.session.uart_tx_total();
            let due = self.session.next_stop().is_some_and(|due| due <= tick);
            let observed = pads != self.pads
                || total != self.observed_tx_total
                || self.session.has_observed_frames();
            if !observed && tick <= self.earliest && !due && !self.force_observe() {
                continue;
            }
            if observed {
                self.observe(tick, pads, total);
            } else {
                // A time-only boundary has no events of its own.
                self.events.clear();
            }
            if observed || tick > self.earliest || self.force_observe() {
                let (ready, inputs) = {
                    let mut state = self.shared.borrow_mut();
                    state.engine.observe(tick, self.pads, &self.events);
                    (
                        state.engine.has_ready() || !state.spawned.is_empty(),
                        state.engine.has_inputs(),
                    )
                };
                if ready {
                    self.driver
                        .as_mut()
                        .expect("driver initialized")
                        .quiesce(&DriverContext(self.shared.clone()));
                }
                if inputs || ready || due {
                    {
                        let shared = self.shared.clone();
                        self.apply_inputs(board, &shared);
                    }
                }
                let state = self.shared.borrow();
                self.earliest = state.engine.earliest_interest();
                self.pending = state.engine.has_pending();
            } else if due {
                {
                    let shared = self.shared.clone();
                    self.apply_inputs(board, &shared);
                }
            }
        }
        let mut outcome = self.shared.borrow().engine.outcome.clone();
        outcome.end_tick = board.current_tick().0;
        outcome
            .warnings
            .extend(self.session.applied_log().warnings.iter().cloned());
        outcome
            .warnings
            .extend(self.session.take_lost_frame_warning(board));
        if let Some(f) = outcome.failure.as_mut() {
            f.recent_frames = self.frames.recent();
            f.recent_gpio = self.recent_gpio.clone();
            f.uart_tail = self
                .uart_lines
                .iter()
                .enumerate()
                .map(|(port, history)| {
                    let mut tail = history.clone();
                    if !self.lines[port].is_empty() {
                        tail.push(String::from_utf8_lossy(&self.lines[port]).into_owned());
                    }
                    tail
                })
                .collect();
        }
        self.done = Some(outcome.clone());
        Progress::Done(outcome)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::rust_api::{gpio, ticks};
    fn pico() -> mimop_pico::Pico {
        let mut board = mimop_pico::Pico::new();
        let pc = 0x2000_0000u32;
        let code = [
            0x4804u16, 0x2104, 0x6842, 0x420a, 0xd0fc, 0x4903, 0x6241, 0x6141, 0xe7f8, 0x46c0,
        ];
        for (i, word) in code.iter().enumerate() {
            board
                .soc_mut()
                .bus
                .sram_mut()
                .load(pc + (i as u32) * 2, &word.to_le_bytes());
        }
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc + 20, &0xd000_0000u32.to_le_bytes());
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc + 24, &(1u32 << 25).to_le_bytes());
        board.soc_mut().core0.cpu.pc = pc;
        board
    }
    #[test]
    fn interrupted_run() {
        let mut board = pico();
        let mut runner = Runner::new(&mut board, RunConfig::default());
        runner.session_mut().set_interrupt(std::sync::Arc::new(
            std::sync::atomic::AtomicBool::new(true),
        ));
        let failure = runner
            .run(|s| async move {
                s.sleep(ticks(100)).await?;
                Ok(())
            })
            .failure
            .unwrap();
        assert_eq!(failure.kind, FailureKind::RunLimit);
        assert_eq!(failure.message, "interrupted");
        assert_eq!(failure.tick, 0);
        runner.finish().unwrap();
    }
    #[test]
    fn quiet_skip_matches_forced_observation() {
        let execute = |force_observe| {
            let mut board = pico();
            let mut runner = Runner::new(
                &mut board,
                RunConfig {
                    seed: 1,
                    limit_ticks: Some(1000),
                },
            );
            runner.force_observe = force_observe;
            runner.run(|s| async move {
                let rises = s.count(gpio(25).rise());
                s.monitor()
                    .implies(gpio(25).rise(), gpio(25).fall(), ticks(20));
                s.gpio(2)?.set(true)?;
                s.wait(gpio(25).rise()).within(ticks(100)).await?;
                s.wait(gpio(25).level(true)).await?;
                s.sleep(ticks(10)).await?;
                rises.expect(1)?;
                Ok(())
            })
        };
        let skipped = execute(false);
        let forced = execute(true);
        assert_eq!(skipped.passed, forced.passed);
        assert_eq!(skipped.failure, forced.failure);
        assert_eq!(skipped.end_tick, forced.end_tick);
        assert_eq!(skipped.log, forced.log);
        assert_eq!(skipped.inputs, forced.inputs);
    }
    #[test]
    fn lines_include_pre_registration_partial_and_strip_one_cr() {
        let mut lines = std::array::from_fn(|_| vec![]);
        for &b in b"pre" {
            assert!(assemble_line(&mut lines, 0, b, 1).is_none());
        }
        for &b in b"fix\r" {
            assert!(assemble_line(&mut lines, 0, b, 2).is_none());
        }
        assert_eq!(
            assemble_line(&mut lines, 0, b'\n', 2),
            Some(Event {
                tick: 2,
                kind: EventKind::UartLine(0, "prefix".into())
            })
        );
        assert_eq!(
            assemble_line(&mut lines, 0, b'\n', 3),
            Some(Event {
                tick: 3,
                kind: EventKind::UartLine(0, String::new())
            })
        );
    }
}
