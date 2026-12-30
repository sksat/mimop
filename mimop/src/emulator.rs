//! Typed board sessions for Rust hosts.
use crate::{InputError, RunReport, Signal, Tick, web_json};
use mimop_components::component::{ComponentSpec, attach_components};
use mimop_core::{
    board::{BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult},
    board_io::{BoardInput, BoardSignals},
    bus_component::BusComponentInfo,
    state::{self, SaveState, firmware_fingerprint},
};
use mimop_record::{
    input::{Action, Level, PinRef},
    session::Session,
};
use mimop_scenario::{
    Progress, Scenario, ScenarioRun,
    report::{Failure, FailureKind},
};
use std::{
    cell::Cell,
    future::Future,
    io::{self, Write},
    rc::Rc,
    time::Duration,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BuildError {
    #[error(
        "unknown board: \"{0}\". supported boards: \"nrf52840-dk\", \"xiao-nrf52840\", \"xiao-ch32x035\", \"pico\", \"pico2\", \"xiao-rp2040\", \"xiao-rp2350\", \"arduino-uno\", \"nucleo-f411re\", \"nucleo-f446re\", \"nucleo-g071rb\", \"nucleo-l476rg\", \"nucleo-h743zi2\", \"nucleo-h753zi\", \"blue-pill\""
    )]
    UnknownBoard(String),
    #[error("board construction failed: {0}")]
    Factory(#[source] Box<dyn std::error::Error>),
    #[error("{0}")]
    Configuration(String),
}
#[derive(Debug, Error)]
pub enum LoadError {
    #[error(transparent)]
    Build(#[from] BuildError),
    #[error("firmware: {0}")]
    Firmware(String),
    #[error("component: {0}")]
    Component(String),
}
#[derive(Debug, Error)]
pub enum StateError {
    #[error(transparent)]
    Build(#[from] BuildError),
    #[error("board state: {0}")]
    Board(#[from] state::StateError),
    #[error("saved controls: {0}")]
    Controls(String),
}
#[derive(Debug, Error)]
pub enum RecordError {
    #[error("VCD output: {0}")]
    Io(#[from] io::Error),
    #[error("invalid signal: {0:?}")]
    Signal(Signal),
    #[error("recording: {0}")]
    Session(String),
}
#[derive(Debug, Error)]
pub enum RunError {
    #[error("board halted at {tick:?}: {reason}")]
    Halted { tick: Tick, reason: String },
    #[error("no progress at {0:?}")]
    NoProgress(Tick),
    #[error("run limit reached at {0:?}")]
    Limit(Tick),
    #[error("waiting for {condition}, deadline {deadline:?}, current tick {tick:?}")]
    Timeout {
        condition: String,
        deadline: Tick,
        tick: Tick,
        #[source]
        failure: Box<Failure>,
    },
    #[error("scenario: {0}")]
    Scenario(#[source] Box<Failure>),
    #[error("recording: {0}")]
    Record(#[from] RecordError),
    #[error("input: {0}")]
    Input(#[from] InputError),
}
impl From<Failure> for RunError {
    fn from(f: Failure) -> Self {
        let tick = Tick(f.tick);
        match f.kind {
            FailureKind::WaitTimeout => Self::Timeout {
                condition: f.condition.clone().unwrap_or_default(),
                deadline: Tick(f.deadline.unwrap_or(f.tick)),
                tick,
                failure: Box::new(f),
            },
            FailureKind::BoardHalted => Self::Halted {
                tick,
                reason: f.message,
            },
            FailureKind::Stalled => Self::NoProgress(tick),
            FailureKind::RunLimit => Self::Limit(tick),
            _ => Self::Scenario(Box::new(f)),
        }
    }
}

/// Built-in boards support state snapshots and firmware provenance.
#[doc(hidden)]
pub trait BuiltinBoard:
    BoardSystem
    + BoardControl
    + BoardInput
    + BoardSignals
    + SaveState
    + web_json::WebFirmwareFingerprint
{
    fn fingerprint(&mut self, bytes: &[u8]);
}
impl<
    T: BoardSystem
        + BoardControl
        + BoardInput
        + BoardSignals
        + SaveState
        + web_json::WebFirmwareFingerprint,
> BuiltinBoard for T
{
    fn fingerprint(&mut self, bytes: &[u8]) {
        self.set_web_fingerprint(Some(firmware_fingerprint(bytes)))
    }
}

// The recording engine also serves text-only CLI diagnostics. Keep the
// original I/O error for Rust callers, including errors during final flush.
type WriteFailure = Rc<Cell<Option<io::Error>>>;
struct Output<W>(W, WriteFailure);
impl<W: Write> Write for Output<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes).map_err(|e| self.remember(e))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush().map_err(|e| self.remember(e))
    }
}
impl<W> Output<W> {
    fn remember(&self, e: io::Error) -> io::Error {
        let diagnostic = io::Error::new(e.kind(), e.to_string());
        if e.kind() != io::ErrorKind::Interrupted {
            self.1.set(Some(e));
        }
        diagnostic
    }
}

type Factory<B> = Box<dyn Fn(&str) -> Result<Box<B>, BuildError>>;
/// A board and its input queue, UART transcript and virtual clock.
pub struct Emulator<B: ?Sized = dyn BuiltinBoard> {
    name: String,
    board: Box<B>,
    make: Factory<B>,
    fingerprint: fn(&mut B, &[u8]),
    session: Session<'static>,
    components: Vec<ComponentSpec>,
    targets: mimop_components::external::Registry,
    write_failure: WriteFailure,
}

impl Emulator {
    #[cfg(feature = "cli")]
    pub(crate) fn registered(
        name: &str,
        make: impl Fn() -> Box<dyn BuiltinBoard> + 'static,
    ) -> Result<Self, BuildError> {
        Self::build(
            name.into(),
            Box::new(move |_| Ok(make())),
            BuiltinBoard::fingerprint,
        )
    }
    pub fn attach_spi_target(
        &mut self,
        target: Box<dyn mimop_components::spi_target::SpiTarget>,
    ) -> Result<usize, String> {
        let mut registry = self.targets.clone();
        let id = target.id().to_owned();
        let prototype = target.clone();
        registry
            .register_spi(&id, move || prototype.clone())
            .map_err(|e| e.to_string())?;
        let index = self.board.attach_spi(target)?;
        self.targets = registry;
        Ok(index)
    }
    pub fn attach_i2c_target(
        &mut self,
        target: Box<dyn mimop_components::i2c_target::I2cTarget>,
    ) -> Result<usize, String> {
        let mut registry = self.targets.clone();
        let id = target.id().to_owned();
        let prototype = target.clone();
        registry
            .register_i2c(&id, move || prototype.clone())
            .map_err(|e| e.to_string())?;
        let index = self.board.attach_i2c(target)?;
        self.targets = registry;
        Ok(index)
    }
    /// Select a built-in board by its command-line name.
    pub fn new(name: &str) -> Result<Self, BuildError> {
        Self::build(
            name.into(),
            Box::new(web_json::builtin),
            BuiltinBoard::fingerprint,
        )
    }

    /// The factory runs on creation, firmware load and state restoration.
    pub fn with_board_factory<B, F>(
        name: impl Into<String>,
        make: F,
    ) -> Result<Emulator<B>, BuildError>
    where
        B: BoardSystem + BoardControl + BoardInput + BoardSignals + 'static,
        F: Fn() -> Result<B, BuildError> + 'static,
    {
        Emulator::build(
            name.into(),
            Box::new(move |_| make().map(Box::new)),
            |_, _| {},
        )
    }
}

impl<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized> Emulator<B> {
    fn build(
        name: String,
        make: Factory<B>,
        fingerprint: fn(&mut B, &[u8]),
    ) -> Result<Self, BuildError> {
        Ok(Self {
            board: make(&name)?,
            name,
            make,
            fingerprint,
            session: Session::new(Default::default()),
            components: vec![],
            targets: Default::default(),
            write_failure: Default::default(),
        })
    }
    pub fn board_name(&self) -> &str {
        &self.name
    }
    /// Replace the board only after the image and wiring have been accepted.
    pub fn load_firmware(&mut self, data: &[u8]) -> Result<LoadResult, LoadError> {
        let mut target = (self.make)(&self.name)?;
        let loaded = target.load_firmware(data).map_err(LoadError::Firmware)?;
        (self.fingerprint)(&mut target, data);
        attach_components(target.as_mut(), &self.components).map_err(LoadError::Component)?;
        self.board = target;
        self.targets = Default::default();
        self.session = Session::new(Default::default());
        Ok(loaded)
    }
    pub fn current_tick(&self) -> Tick {
        self.board.current_tick()
    }
    pub fn gpio_output_state(&self) -> GpioSnapshot {
        self.board.gpio_output_state()
    }
    pub fn gpio_drive(&self) -> mimop_core::board_io::GpioDrive {
        self.board.external_gpio_drive()
    }
    pub fn gpio_pad_levels(&self) -> Option<u64> {
        self.board.gpio_pad_levels()
    }
    pub fn led_states(&self) -> LedStates {
        self.board.led_states()
    }
    pub fn led_on(&self) -> Option<bool> {
        match self.led_states() {
            LedStates::Single { on } => Some(on),
            _ => None,
        }
    }
    pub fn bus_components(&self) -> Vec<BusComponentInfo> {
        self.board.bus_components()
    }
    pub fn components(&self) -> &[ComponentSpec] {
        &self.components
    }
    pub fn uart_tx(&self, port: u8) -> &[u8] {
        self.session.uart_tx(port)
    }
    pub fn take_uart_tx(&mut self, port: u8) -> Vec<u8> {
        self.session.take_uart_tx(port)
    }
    pub fn input(&mut self, action: Action) -> Result<(), InputError> {
        self.session.input(self.board.as_mut(), action).map(|_| ())
    }
    pub fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        self.input(Action::Gpio {
            pin: PinRef::Number(pin),
            level: match level {
                Some(true) => Level::High,
                Some(false) => Level::Low,
                None => Level::Release,
            },
        })
    }
    pub fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), InputError> {
        for spec in &self.components {
            if let ComponentSpec::Button(c) = spec
                && c.name == name
            {
                let pin = self
                    .board
                    .pin_by_name(&c.pins[0].1)
                    .ok_or_else(|| InputError::Unsupported(c.pins[0].1.clone()))?;
                return self.drive_gpio(pin, Some(pressed == c.high));
            }
        }
        self.input(Action::Button {
            name: name.into(),
            pressed,
        })
    }
    /// Record the next run, including synthetic UART edges at its end.
    pub fn record_vcd(
        &mut self,
        writer: impl Write + 'static,
        signals: &[Signal],
    ) -> Result<(), RecordError> {
        for &signal in signals {
            let invalid = match signal {
                Signal::Pad(p) | Signal::Out(p) | Signal::Oe(p) | Signal::In(p) => {
                    p >= self.gpio_output_state().pin_count
                }
                Signal::UartTx(p) | Signal::UartRx(p) => p >= 8,
            };
            if invalid {
                return Err(RecordError::Signal(signal));
            }
        }
        self.session
            .start_recording(
                self.board.as_mut(),
                Output(writer, self.write_failure.clone()),
                signals.to_vec(),
            )
            .map_err(|message| self.record_error(message))
    }
    /// Run for elapsed virtual time, rounding up to an instruction boundary.
    pub fn run_for(&mut self, duration: Duration) -> Result<(), RunError> {
        self.session
            .set_duration(self.board.as_ref(), duration.as_nanos() * 1_000_000_000);
        self.run_until(Tick(u64::MAX))
    }
    pub fn run_until(&mut self, limit: Tick) -> Result<(), RunError> {
        let result = self.session.advance(self.board.as_mut(), limit.0);
        self.end_run()?;
        let progressed = result.map_err(RecordError::Session)?;
        let tick = self.current_tick();
        if self.board.is_halted() {
            return Err(RunError::Halted {
                tick,
                reason: self.board.halt_reason().unwrap_or("halted").into(),
            });
        }
        if !progressed {
            return Err(RunError::NoProgress(tick));
        }
        Ok(())
    }
    fn record_error(&self, message: String) -> RecordError {
        self.write_failure
            .take()
            .map_or(RecordError::Session(message), RecordError::Io)
    }
    fn end_run(&mut self) -> Result<(), RecordError> {
        self.session.clear_duration();
        let failure = self.write_failure.take();
        let result = self.session.finish_recording(self.board.as_ref());
        if let Some(e) = failure.or_else(|| self.write_failure.take()) {
            return Err(RecordError::Io(e));
        }
        result.map_err(RecordError::Session)
    }
    /// Run an async Rust scenario on the current board and session.
    pub fn run<F, Fut>(&mut self, script: F) -> Result<RunReport, RunError>
    where
        F: FnOnce(Scenario) -> Fut,
        Fut: Future<Output = Result<(), Failure>> + 'static,
    {
        let session = std::mem::replace(&mut self.session, Session::new(Default::default()));
        let mut run = ScenarioRun::start_rust(
            self.board.as_mut(),
            session,
            Default::default(),
            script,
            |_, _| Ok(()),
        );
        let Progress::Done(mut report) = run.resume(self.board.as_mut(), u64::MAX) else {
            unreachable!()
        };
        self.session = run.into_session();
        self.end_run()?;
        if let Some(f) = report.failure.take() {
            return Err(f.into());
        }
        Ok(report)
    }
}
impl<B: SaveState + BoardSystem + BoardInput + BoardSignals + ?Sized> Emulator<B> {
    pub fn save_state(&self) -> Result<Vec<u8>, StateError> {
        crate::controls::save_controls(&self.components, self.board.save_state()?)
            .map_err(StateError::Controls)
    }
    pub fn restore_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let mut target = (self.make)(&self.name)?;
        let (layout, bytes) =
            crate::controls::split_controls(data).map_err(StateError::Controls)?;
        self.targets.restore(target.as_mut(), bytes)?;
        self.components = crate::controls::restore_controls(target.as_mut(), layout)
            .map_err(StateError::Controls)?;
        self.board = target;
        self.session = Session::new(Default::default());
        Ok(())
    }
}

impl Emulator {
    /// Load the board, wiring and firmware. Scenarios are run explicitly.
    pub fn from_project(path: impl AsRef<std::path::Path>) -> Result<Self, crate::ProjectError> {
        use crate::ProjectError;
        let project = crate::project::load(path)?;
        let b = project.board;
        for (unsupported, key) in [
            (b.load_addr.is_some(), "load_addr"),
            (b.revision.is_some(), "revision"),
            (!b.errata.is_empty(), "errata"),
            (b.boot.as_deref().is_some_and(|v| v != "direct"), "boot"),
            (b.mmio.as_deref().is_some_and(|v| v != "strict"), "mmio"),
        ] {
            if unsupported {
                return Err(ProjectError::Unsupported(key));
            }
        }
        let mut emu = Self::new(&b.kind)?;
        emu.components = project
            .components
            .into_iter()
            .map(|(_, spec)| spec)
            .collect();
        let data = std::fs::read(&project.firmware).map_err(|source| ProjectError::Read {
            path: project.firmware,
            source,
        })?;
        emu.load_firmware(&data)?;
        Ok(emu)
    }
}
