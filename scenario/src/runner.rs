//! Single-step boundary driver.
use crate::dts::BoardTypeInfo;
use crate::engine::{Engine, Event, EventKind};
use crate::report::{Failure, FailureKind, InputRecord, RecentGpioEdge, ScenarioOutcome};
use crate::rust_api::{self, Scenario, Task};
use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_wave::input::Action;
use essiun_wave::session::{SCENARIO_SOURCE, Session, SessionOptions, SessionReport, UART_PORTS};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

#[derive(Clone, Copy, Debug, Default)]
pub struct RunConfig {
    pub seed: u64,
    pub limit_ticks: Option<u64>,
}
pub struct Runner<'a, B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized> {
    board: &'a mut B,
    session: Session<'a>,
    config: RunConfig,
    cursors: [usize; UART_PORTS],
    lines: [Vec<u8>; UART_PORTS],
    uart_lines: [Vec<String>; UART_PORTS],
    pads: u64,
    recorded_entries: usize,
    observed_tx_total: usize,
    events: Vec<Event>,
    completed: Vec<Event>,
    input_sites: Vec<Option<crate::report::SourceSite>>,
    recent_gpio: Vec<RecentGpioEdge>,
    #[cfg(test)]
    force_observe: bool,
}
struct Noop;
pub(crate) trait BoundaryDriver {
    fn quiesce(&mut self, shared: &Rc<RefCell<rust_api::Shared>>);
    fn settled(&self) -> bool;
}
struct RustDriver<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized> {
    main: Option<Task>,
    spawned: Vec<Task>,
    board: std::marker::PhantomData<fn(&B)>,
}
impl<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized> BoundaryDriver
    for RustDriver<B>
{
    fn quiesce(&mut self, shared: &Rc<RefCell<rust_api::Shared>>) {
        Runner::<B>::quiesce(shared, &mut self.main, &mut self.spawned);
    }
    fn settled(&self) -> bool {
        self.main.is_none() && self.spawned.is_empty()
    }
}
impl Wake for Noop {
    fn wake(self: Arc<Self>) {}
}
fn waker() -> Waker {
    Waker::from(Arc::new(Noop))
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
impl<'a, B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized> Runner<'a, B> {
    pub fn new(board: &'a mut B, config: RunConfig) -> Self {
        Self::with_session(
            board,
            Session::new(SessionOptions { step_mode: true }),
            config,
        )
    }
    pub fn with_session(board: &'a mut B, session: Session<'a>, mut config: RunConfig) -> Self {
        config.limit_ticks = Some(
            config
                .limit_ticks
                .unwrap_or_else(|| board.sys_clk_hz().saturating_mul(10)),
        );
        Self {
            board,
            session,
            config,
            cursors: [0; UART_PORTS],
            lines: std::array::from_fn(|_| vec![]),
            uart_lines: std::array::from_fn(|_| vec![]),
            pads: 0,
            recorded_entries: 0,
            observed_tx_total: 0,
            events: Vec::new(),
            completed: Vec::new(),
            input_sites: Vec::new(),
            recent_gpio: Vec::new(),
            #[cfg(test)]
            force_observe: false,
        }
    }
    pub fn session_mut(&mut self) -> &mut Session<'a> {
        &mut self.session
    }
    pub fn board_mut(&mut self) -> &mut B {
        self.board
    }
    pub fn finish(self) -> Result<SessionReport, String> {
        self.session.finish(self.board)
    }
    fn sample(&self) -> u64 {
        self.board.gpio_pad_levels().unwrap_or_else(|| {
            let gpio = self.board.gpio_output_state();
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
        self.events.append(&mut self.completed);
    }
    fn collect_inputs(&mut self, outcome: &mut ScenarioOutcome) -> Option<(String, usize)> {
        let mut first_drop = None;
        for entry in &self.session.applied_log().entries[self.recorded_entries..] {
            if entry.source != SCENARIO_SOURCE {
                continue;
            }
            if entry.index == outcome.inputs.len() {
                let requested_bytes = match &entry.action {
                    Action::Uart { bytes, .. } => Some(bytes.clone()),
                    _ => None,
                };
                outcome.inputs.push(InputRecord {
                    index: entry.index,
                    tick: entry.applied_tick,
                    action: format!("{:?}", entry.action),
                    requested_bytes,
                    accepted: vec![],
                    continuations: vec![],
                    drops: vec![],
                });
            }
            let record = &mut outcome.inputs[entry.index];
            record.accepted.extend_from_slice(&entry.delivered);
            if let Some(next) = &entry.continuation {
                record.continuations.push(next.tick);
            }
            record.drops.extend(entry.warnings.iter().cloned());
            if first_drop.is_none() {
                first_drop = entry.warnings.first().cloned().map(|s| (s, entry.index));
            }
        }
        self.recorded_entries = self.session.applied_log().entries.len();
        first_drop
    }
    fn apply_inputs(&mut self, shared: &Rc<RefCell<rust_api::Shared>>) {
        if shared.borrow().engine.outcome.failure.is_some() {
            return;
        }
        let now = self.board.current_tick().0;
        if !shared.borrow().engine.has_inputs()
            && self.session.next_stop().is_none_or(|due| due > now)
        {
            return;
        }
        if let Err(msg) = self.session.apply_due_now(self.board) {
            let tick = self.board.current_tick().0;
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
            if let Err(msg) = self.session.push_scenario_input(self.board, action) {
                let tick = self.board.current_tick().0;
                let mut failure = Failure::new(FailureKind::InputRejected, tick, msg);
                failure.site = site;
                shared.borrow_mut().engine.fail(failure);
                break;
            }
            self.input_sites.push(site);
        }
        let mut borrow = shared.borrow_mut();
        if let Some((msg, index)) = self.collect_inputs(&mut borrow.engine.outcome) {
            let tick = self.board.current_tick().0;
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
        let waker = waker();
        let mut cx = Context::from_waker(&waker);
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
    pub fn run<F, Fut>(&mut self, script: F) -> ScenarioOutcome
    where
        F: FnOnce(Scenario) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + 'static,
    {
        self.run_with_initial_hook(script, |_, _| Ok(()))
    }
    /// The hook runs after tick-zero script inputs have been applied and before
    /// the first instruction; VCD hosts can dump the resulting initial values.
    pub fn run_with_initial_hook<F, Fut, H>(&mut self, script: F, hook: H) -> ScenarioOutcome
    where
        F: FnOnce(Scenario) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + 'static,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        self.run_driver_with_initial_hook(
            |shared| RustDriver::<B> {
                main: Some(Box::pin(script(Scenario { shared }))),
                spawned: vec![],
                board: std::marker::PhantomData,
            },
            hook,
        )
    }
    pub(crate) fn run_driver_with_initial_hook<D, F, H>(
        &mut self,
        driver: F,
        hook: H,
    ) -> ScenarioOutcome
    where
        D: BoundaryDriver,
        F: FnOnce(Rc<RefCell<rust_api::Shared>>) -> D,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        let tick = self.board.current_tick().0;
        let hz = self.board.sys_clk_hz();
        let caps = self.board.input_capabilities();
        let info = BoardTypeInfo::from_board(self.board.board_name(), self.board);
        let pins = info.pins.into_iter().collect::<BTreeMap<_, _>>();
        let shared = rust_api::shared(
            Engine::new(self.config.seed, tick, hz),
            caps,
            info.gpio_count,
            pins,
        );
        if let Err(msg) = self.session.apply_due_now(self.board) {
            shared
                .borrow_mut()
                .engine
                .fail(Failure::new(FailureKind::InputRejected, tick, msg));
        }
        self.pads = self.sample();
        shared.borrow_mut().engine.pads = self.pads;
        for port in 0..UART_PORTS {
            self.cursors[port] = self.session.uart_tx(port as u8).len();
        }
        self.observed_tx_total = self.session.uart_tx_total();
        let mut driver = driver(shared.clone());
        driver.quiesce(&shared);
        self.apply_inputs(&shared);
        if shared.borrow().engine.outcome.failure.is_none()
            && let Err(msg) = hook(&mut self.session, self.board)
        {
            shared
                .borrow_mut()
                .engine
                .fail(Failure::new(FailureKind::ScriptError, tick, msg));
        }
        let mut earliest = shared.borrow().engine.earliest_interest();
        let mut pending = shared.borrow().engine.has_pending();
        loop {
            if shared.borrow().engine.outcome.failure.is_some() {
                break;
            }
            let settled = driver.settled();
            let scenario_inputs_pending =
                (settled || !pending) && self.session.pending_scenario_inputs() != 0;
            if settled && !scenario_inputs_pending {
                let obligations = shared.borrow().engine.pending_obligations();
                if obligations > 0 {
                    shared.borrow_mut().engine.fail(Failure::new(
                        FailureKind::Inconclusive,
                        self.board.current_tick().0,
                        format!("{obligations} monitor obligation(s) pending"),
                    ));
                } else {
                    let mut state = shared.borrow_mut();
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
            if self.board.is_halted() {
                let reason = self.board.halt_reason().unwrap_or("board halted");
                shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::BoardHalted,
                    self.board.current_tick().0,
                    reason,
                ));
                break;
            }
            if self.board.current_tick().0 >= self.config.limit_ticks.unwrap() {
                shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::RunLimit,
                    self.board.current_tick().0,
                    "run limit reached",
                ));
                break;
            }
            if !pending && !scenario_inputs_pending {
                shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::Stalled,
                    self.board.current_tick().0,
                    "no pending wait or monitor obligation",
                ));
                break;
            }
            match self.session.step_boundary(self.board) {
                Ok(true) => {}
                Ok(false) => {
                    shared.borrow_mut().engine.fail(Failure::new(
                        FailureKind::BoardHalted,
                        self.board.current_tick().0,
                        "board made no progress",
                    ));
                    break;
                }
                Err(msg) => {
                    shared.borrow_mut().engine.fail(Failure::new(
                        FailureKind::InputRejected,
                        self.board.current_tick().0,
                        msg,
                    ));
                    break;
                }
            }
            let tick = self.board.current_tick().0;
            if tick > self.config.limit_ticks.unwrap() {
                shared.borrow_mut().engine.fail(Failure::new(
                    FailureKind::RunLimit,
                    tick,
                    "run limit reached",
                ));
                break;
            }
            let pads = self.sample();
            let total = self.session.uart_tx_total();
            let due = self.session.next_stop().is_some_and(|due| due <= tick);
            if pads == self.pads
                && total == self.observed_tx_total
                && tick <= earliest
                && !due
                && !self.force_observe()
            {
                continue;
            }
            let observed = pads != self.pads || total != self.observed_tx_total;
            if observed {
                self.observe(tick, pads, total);
            } else {
                // A time-only boundary has no events of its own.
                self.events.clear();
            }
            if observed || tick > earliest || self.force_observe() {
                let (ready, inputs) = {
                    let mut state = shared.borrow_mut();
                    state.engine.observe(tick, self.pads, &self.events);
                    (
                        state.engine.has_ready() || !state.spawned.is_empty(),
                        state.engine.has_inputs(),
                    )
                };
                if ready {
                    driver.quiesce(&shared);
                }
                if inputs || ready || due {
                    self.apply_inputs(&shared);
                }
                let state = shared.borrow();
                earliest = state.engine.earliest_interest();
                pending = state.engine.has_pending();
            } else if due {
                self.apply_inputs(&shared);
            }
        }
        let mut outcome = shared.borrow().engine.outcome.clone();
        outcome.end_tick = self.board.current_tick().0;
        outcome
            .warnings
            .extend(self.session.applied_log().warnings.iter().cloned());
        if let Some(f) = outcome.failure.as_mut() {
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
        outcome
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::rust_api::{gpio, ticks};
    fn pico() -> essiun_rp_pico::PicoSystem {
        let mut board = essiun_rp_pico::PicoSystem::new();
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
