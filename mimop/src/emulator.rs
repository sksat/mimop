//! Typed board sessions for Rust hosts.
use crate::components::component::{ComponentSpec, attach_components};
use crate::record::{
    input::{Action, Level, PinRef},
    session::Session,
};
use crate::scenario::{
    Progress, Scenario, ScenarioRun,
    report::{Failure, FailureKind},
};
use crate::{InputError, RunReport, Signal, Tick};
use crate::{
    board::{Board, GpioSnapshot, LedStates, LoadResult},
    board_io::{BoardInput, BoardSignals},
    bus_component::BusComponentInfo,
    state::{self, SaveState},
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
    #[error("unknown board: {0:?}")]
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

/// Boards that can be selected by a project and checkpointed through a trait object.
pub trait SessionBoard: Board + BoardInput + SaveState {}
impl<B: Board + BoardInput + SaveState> SessionBoard for B {}

/// Project board selectors and the constructors used on each fresh load.
#[derive(Default, Clone)]
pub struct BoardRegistry {
    boards: std::collections::BTreeMap<String, Factory<dyn SessionBoard>>,
}
impl BoardRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register<B: SessionBoard + 'static>(
        &mut self,
        id: impl Into<String>,
        make: impl Fn() -> B + 'static,
    ) {
        self.register_boxed(id, move || Ok(Box::new(make())));
    }
    pub fn register_boxed(
        &mut self,
        id: impl Into<String>,
        make: impl Fn() -> Result<Box<dyn SessionBoard>, BuildError> + 'static,
    ) {
        self.boards.insert(id.into(), Rc::new(make));
    }
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.boards.keys().map(String::as_str)
    }
    pub fn create(&self, id: &str) -> Result<Emulator<dyn SessionBoard>, BuildError> {
        Emulator::build(
            self.boards
                .get(id)
                .ok_or_else(|| BuildError::UnknownBoard(id.into()))?
                .clone(),
        )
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

/// The input that presses a button component, or else a button of the board.
pub(crate) fn button_action<B: Board + ?Sized>(
    board: &B,
    components: &[ComponentSpec],
    name: &str,
    pressed: bool,
) -> Result<Action, InputError> {
    for spec in components {
        if let ComponentSpec::Button(c) = spec
            && c.name == name
        {
            let pin = &c.pins[0].1;
            return Ok(Action::Gpio {
                pin: PinRef::Number(
                    board
                        .pin_by_name(pin)
                        .ok_or_else(|| InputError::Unsupported(pin.clone()))?,
                ),
                level: if pressed == c.high {
                    Level::High
                } else {
                    Level::Low
                },
            });
        }
    }
    Ok(Action::Button {
        name: name.into(),
        pressed,
    })
}

type Factory<B> = Rc<dyn Fn() -> Result<Box<B>, BuildError>>;
/// A board and its input queue, UART transcript and virtual clock.
pub struct Emulator<B: ?Sized> {
    board: Box<B>,
    make: Factory<B>,
    session: Session<'static>,
    components: Vec<ComponentSpec>,
    targets: crate::components::external::Registry,
    write_failure: WriteFailure,
}

impl<B: Board + BoardInput + 'static> Emulator<B> {
    /// The constructor runs on creation, firmware load and state restoration.
    pub fn new(make: impl Fn() -> B + 'static) -> Result<Self, BuildError> {
        Self::try_new(move || Ok(make()))
    }
    pub fn try_new(make: impl Fn() -> Result<B, BuildError> + 'static) -> Result<Self, BuildError> {
        Self::build(Rc::new(move || make().map(Box::new)))
    }
}
impl<B: Board + BoardInput + ?Sized> Emulator<B> {
    /// Attach after loading firmware. The target's initial clone is used to restore checkpoints.
    pub fn attach_spi_target(
        &mut self,
        target: Box<dyn crate::components::spi_target::SpiTarget>,
    ) -> Result<usize, String>
    where
        B: crate::components::spi_target::SpiHost,
    {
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
    /// Attach after loading firmware. The target's initial clone is used to restore checkpoints.
    pub fn attach_i2c_target(
        &mut self,
        target: Box<dyn crate::components::i2c_target::I2cTarget>,
    ) -> Result<usize, String>
    where
        B: crate::components::i2c_target::I2cHost,
    {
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
    fn build(make: Factory<B>) -> Result<Self, BuildError> {
        Ok(Self {
            board: make()?,
            make,
            session: Session::new(Default::default()),
            components: vec![],
            targets: Default::default(),
            write_failure: Default::default(),
        })
    }
    pub fn board_name(&self) -> &str {
        self.board.board_name()
    }
    pub fn state_id(&self) -> &str {
        self.board.state_id()
    }
    /// Replace the board only after the image and wiring have been accepted.
    pub fn load_firmware(&mut self, data: &[u8]) -> Result<LoadResult, LoadError> {
        let mut target = (self.make)()?;
        let loaded = target.load_firmware(data).map_err(LoadError::Firmware)?;
        target.set_firmware_fingerprint(Some(state::firmware_fingerprint(data)));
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
    pub fn gpio_drive(&self) -> crate::board_io::GpioDrive {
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
        let action = button_action(self.board.as_ref(), &self.components, name, pressed)?;
        self.input(action)
    }
    pub(crate) fn into_parts(self) -> (Box<B>, Session<'static>, Vec<ComponentSpec>) {
        (self.board, self.session, self.components)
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
    ///
    /// ```rust
    /// use mimop::{Emulator, scenario::uart};
    /// use std::time::Duration;
    ///
    /// fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// #    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/library");
    /// #    if !dir.is_dir() || std::process::Command::new("arm-none-eabi-gcc").arg("--version").output().is_err() { return Ok(()); }
    /// #    assert!(std::process::Command::new("sh").arg(dir.join("build.sh")).status()?.success());
    /// #    std::env::set_current_dir(dir)?;
    ///     let mut emu = Emulator::new(mimop_pico::Pico::new)?;
    ///     emu.load_firmware(&std::fs::read("s1.elf")?)?;
    ///     emu.run(|s| async move {
    ///         s.wait(uart(0).line("ready"))
    ///             .within(Duration::from_millis(10))
    ///             .await?;
    ///         s.gpio(2)?.set(true)?;
    ///         s.wait(uart(0).line("pressed"))
    ///             .within(Duration::from_millis(10))
    ///             .await?;
    ///         Ok(())
    ///     })?;
    ///     assert!(emu.led_on().unwrap());
    ///     Ok(())
    /// }
    /// ```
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
impl<B: SaveState + Board + BoardInput + BoardSignals + ?Sized> Emulator<B> {
    pub fn save_state(&self) -> Result<Vec<u8>, StateError> {
        crate::controls::save_controls(&self.components, self.board.save_state()?)
            .map_err(StateError::Controls)
    }
    pub fn restore_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let mut target = (self.make)()?;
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

impl Emulator<dyn SessionBoard> {
    /// Load the board, wiring and firmware. Scenarios are run explicitly.
    pub fn from_project(
        path: impl AsRef<std::path::Path>,
        registry: &BoardRegistry,
    ) -> Result<Self, crate::ProjectError> {
        use crate::ProjectError;
        let project = crate::project::load(path)?;
        let board = project.single_board()?;
        let b = &board.config;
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
        let mut emu = registry.create(&b.kind)?;
        emu.components = board
            .components
            .iter()
            .map(|(_, spec)| spec.clone())
            .collect();
        let data = std::fs::read(&board.firmware).map_err(|source| ProjectError::Read {
            path: board.firmware.clone(),
            source,
        })?;
        emu.load_firmware(&data)?;
        Ok(emu)
    }
}
