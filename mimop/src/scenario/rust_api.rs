//! Thin futures interface over the boundary engine.
#![allow(clippy::result_large_err)]
use crate::board_io::InputCapabilities;
use crate::ethernet::{FRAME_LENGTH, PushError};
use crate::fault::{DmaBusErrorKind, Fault, FaultCapabilities, UartLineError};
use crate::record::input::EthernetInput as EthernetAction;
use crate::record::input::{Action, Level, PinRef};
pub use crate::scenario::engine::{CanPattern, FramePattern};
use crate::scenario::engine::{Condition, Engine, Event, ReadyResult, State};
use crate::scenario::report::{Failure, FailureKind, SourceSite};
use crate::scenario::rng::Rng;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

pub(crate) type Task = Pin<Box<dyn Future<Output = Result<(), Failure>>>>;
pub(crate) struct Shared {
    pub engine: Engine,
    pub pixels: Vec<u8>,
    pub caps: InputCapabilities,
    pub fault_caps: FaultCapabilities,
    pub pin_count: u8,
    pub pins: BTreeMap<String, u8>,
    pub results: BTreeMap<u64, ReadyResult>,
    pub spawned: Vec<Task>,
}
#[derive(Clone)]
pub struct Scenario {
    pub(crate) shared: Rc<RefCell<Shared>>,
}
#[derive(Clone, Copy)]
pub enum DurationTicks {
    Ticks(u64),
    Femtoseconds(u128),
}
impl From<std::time::Duration> for DurationTicks {
    fn from(value: std::time::Duration) -> Self {
        Self::Femtoseconds(value.as_nanos() * 1_000_000)
    }
}
impl DurationTicks {
    fn resolve(self, hz: u64) -> Result<u64, String> {
        match self {
            Self::Ticks(n) => Ok(n),
            Self::Femtoseconds(fs) => crate::scenario::time::fs_to_tick_ceil(fs, hz),
        }
    }
}
pub fn ticks(n: u64) -> DurationTicks {
    DurationTicks::Ticks(n)
}
pub fn ms(n: u64) -> DurationTicks {
    DurationTicks::Femtoseconds(u128::from(n) * 1_000_000_000_000)
}
pub fn us(n: u64) -> DurationTicks {
    DurationTicks::Femtoseconds(u128::from(n) * 1_000_000_000)
}
pub fn ns(n: u64) -> DurationTicks {
    DurationTicks::Femtoseconds(u128::from(n) * 1_000_000)
}
pub fn frame(pattern: FramePattern) -> Condition {
    Condition::Frame(pattern)
}
pub fn gpio(pin: u8) -> GpioCondition {
    GpioCondition(pin)
}
pub fn uart(port: u8) -> UartCondition {
    UartCondition(port)
}
pub struct GpioCondition(pub u8);
impl GpioCondition {
    pub fn rise(self) -> Condition {
        Condition::Rise(self.0)
    }
    pub fn fall(self) -> Condition {
        Condition::Fall(self.0)
    }
    pub fn edge(self) -> Condition {
        Condition::Edge(self.0)
    }
    pub fn level(self, high: bool) -> Condition {
        Condition::Level(self.0, high)
    }
    pub fn is_high(self) -> State {
        State::Level(self.0, true)
    }
    pub fn is_low(self) -> State {
        State::Level(self.0, false)
    }
}
pub struct UartCondition(pub u8);
impl UartCondition {
    pub fn line(self, text: impl Into<String>) -> Condition {
        Condition::UartLine(self.0, text.into())
    }
    pub fn regex(self, pattern: &str) -> Result<Condition, regex::Error> {
        Ok(Condition::UartRegex(self.0, regex::Regex::new(pattern)?))
    }
}
impl Scenario {
    /// Latched RGB at a zero-based chain index.
    pub fn pixel(&self, index: usize) -> Option<[u8; 3]> {
        let start = index.checked_mul(3)?;
        self.shared
            .borrow()
            .pixels
            .get(start..)?
            .get(..3)?
            .try_into()
            .ok()
    }
    pub fn now(&self) -> u64 {
        self.shared.borrow().engine.now
    }
    pub fn log(&self, text: impl Into<String>) {
        self.shared.borrow_mut().engine.log(text);
    }
    #[track_caller]
    pub fn rng(&self, name: &str) -> Result<Rng, Failure> {
        let result = self.shared.borrow_mut().engine.rng(name);
        result.map_err(|s| self.error(s))
    }
    #[track_caller]
    fn error(&self, msg: impl Into<String>) -> Failure {
        let caller = std::panic::Location::caller();
        let mut failure = Failure::new(FailureKind::ScriptError, self.now(), msg);
        failure.site = Some(SourceSite {
            file: caller.file().into(),
            line: caller.line(),
            column: caller.column(),
        });
        failure
    }
    #[track_caller]
    pub fn can(&self, controller: u8) -> Result<CanNode, Failure> {
        if controller >= self.shared.borrow().caps.can {
            return Err(self.error(format!("unsupported CAN controller {controller}")));
        }
        Ok(CanNode(self.clone(), controller))
    }
    #[track_caller]
    pub fn ethernet(&self) -> Result<EthernetInput, Failure> {
        if !self.shared.borrow().caps.ethernet {
            return Err(self.error("unsupported Ethernet"));
        }
        Ok(EthernetInput(self.clone()))
    }
    #[track_caller]
    pub fn gpio(&self, pin: u8) -> Result<GpioInput, Failure> {
        let supported = self.shared.borrow().caps.can_drive(pin);
        if !supported {
            return Err(self.error(format!("unsupported GPIO pin {pin}")));
        }
        Ok(GpioInput {
            scenario: self.clone(),
            pin,
        })
    }
    #[track_caller]
    pub fn gpio_named(&self, name: &str) -> Result<GpioInput, Failure> {
        let pin = self.shared.borrow().pins.get(name).copied();
        match pin {
            Some(pin) => self.gpio(pin),
            None => Err(self.error(format!("unknown or unsupported pin {name}"))),
        }
    }
    #[track_caller]
    pub fn uart(&self, port: u8) -> Result<UartInput, Failure> {
        let supported = port < 8 && self.shared.borrow().caps.paced_uart_ports & (1u8 << port) != 0;
        if !supported {
            return Err(self.error(format!("unsupported UART port {port}")));
        }
        Ok(UartInput {
            scenario: self.clone(),
            port,
        })
    }
    #[track_caller]
    pub fn button(&self, name: &str) -> Result<ButtonInput, Failure> {
        let supported = self.shared.borrow().caps.buttons.iter().any(|s| s == name);
        if !supported {
            return Err(self.error(format!("unsupported button {name}")));
        }
        Ok(ButtonInput {
            scenario: self.clone(),
            name: name.into(),
        })
    }
    #[track_caller]
    pub fn set_temperature(&self, celsius: f64) -> Result<(), Failure> {
        if !celsius.is_finite() {
            return Err(self.error("invalid temperature"));
        }
        self.shared
            .borrow_mut()
            .engine
            .queue_input(Action::Temperature(celsius));
        Ok(())
    }
    #[track_caller]
    pub fn adc(&self, channel: u8) -> Result<AdcInput, Failure> {
        let supported =
            channel < 32 && self.shared.borrow().caps.adc_channels & (1u32 << channel) != 0;
        if !supported {
            return Err(self.error(format!("unsupported ADC channel {channel}")));
        }
        Ok(AdcInput {
            scenario: self.clone(),
            channel,
            divider: 1.0,
        })
    }
    /// A voltage of the board that an ADC channel measures, such as `VSYS`.
    #[track_caller]
    pub fn supply(&self, name: &str) -> Result<AdcInput, Failure> {
        let supply = self.shared.borrow().caps.supply(name).cloned();
        let Some(supply) = supply else {
            return Err(self.error(format!("unsupported supply {name}")));
        };
        Ok(AdcInput {
            scenario: self.clone(),
            channel: supply.channel,
            divider: supply.divider.into(),
        })
    }
    #[track_caller]
    pub fn usb(&self, input: crate::record::input::UsbInput) -> Result<(), Failure> {
        if !self.shared.borrow().caps.usb {
            return Err(self.error("unsupported USB"));
        }
        if matches!(&input,crate::record::input::UsbInput::Transfer(t) if !t.valid()) {
            return Err(self.error("invalid USB transfer"));
        }
        self.shared
            .borrow_mut()
            .engine
            .queue_input(Action::Usb(input));
        Ok(())
    }
    #[track_caller]
    pub fn spi(&self, transfer: crate::board_io::SpiTransfer) -> Result<(), Failure> {
        transfer.validate().map_err(|e| self.error(e.to_string()))?;
        self.shared
            .borrow_mut()
            .engine
            .queue_input(Action::Spi(transfer));
        Ok(())
    }
    #[track_caller]
    pub fn i2c(&self, transfer: crate::board_io::I2cTransfer) -> Result<(), Failure> {
        transfer.validate().map_err(|e| self.error(e.to_string()))?;
        self.shared
            .borrow_mut()
            .engine
            .queue_input(Action::I2c(transfer));
        Ok(())
    }
    #[track_caller]
    pub fn reset(&self) -> Result<(), Failure> {
        if !self.shared.borrow().caps.reset {
            return Err(self.error("unsupported reset"));
        }
        self.shared.borrow_mut().engine.queue_input(Action::Reset);
        Ok(())
    }
    pub fn fault(&self) -> FaultInput {
        FaultInput {
            scenario: self.clone(),
        }
    }
    #[track_caller]
    pub fn wait(&self, condition: Condition) -> WaitBuilder {
        let caller = std::panic::Location::caller();
        let invalid = self.validate_condition(&condition).err();
        WaitBuilder {
            scenario: self.clone(),
            condition,
            invalid,
            within: None,
            from: None,
            site: Some(SourceSite {
                file: caller.file().into(),
                line: caller.line(),
                column: caller.column(),
            }),
        }
    }
    #[track_caller]
    fn validate_condition(&self, condition: &Condition) -> Result<(), Failure> {
        let pin = match condition {
            Condition::Frame(_) if !self.shared.borrow().caps.ethernet => {
                return Err(self.error("unsupported Ethernet"));
            }
            Condition::Can(n, _) if *n >= self.shared.borrow().caps.can => {
                return Err(self.error(format!("unsupported CAN controller {n}")));
            }
            Condition::Rise(pin)
            | Condition::Fall(pin)
            | Condition::Edge(pin)
            | Condition::Level(pin, _) => Some(*pin),
            _ => None,
        };
        if let Some(pin) = pin
            && pin >= self.shared.borrow().pin_count
        {
            return Err(self.error(format!("unsupported GPIO pin {pin}")));
        }
        Ok(())
    }
    #[track_caller]
    fn validate_state(&self, state: &State) -> Result<(), Failure> {
        match state {
            State::Level(pin, _) if *pin >= self.shared.borrow().pin_count => {
                Err(self.error(format!("unsupported GPIO pin {pin}")))
            }
            State::And(a, b) | State::Or(a, b) => {
                self.validate_state(a)?;
                self.validate_state(b)
            }
            State::Not(state) => self.validate_state(state),
            _ => Ok(()),
        }
    }
    #[track_caller]
    pub fn sleep(&self, duration: impl Into<DurationTicks>) -> WaitFuture {
        let caller = std::panic::Location::caller();
        let site = Some(SourceSite {
            file: caller.file().into(),
            line: caller.line(),
            column: caller.column(),
        });
        let mut state = self.shared.borrow_mut();
        let (ticks, end) = state.engine.duration(state.engine.now, duration.into());
        let id = state.engine.sleep(ticks, site);
        state.engine.set_virtual_end(id, end);
        WaitFuture {
            scenario: self.clone(),
            id,
        }
    }
    pub fn spawn<F>(&self, future: F)
    where
        F: Future<Output = Result<(), Failure>> + 'static,
    {
        self.shared.borrow_mut().spawned.push(Box::pin(future));
    }
    #[track_caller]
    pub fn count(&self, condition: Condition) -> Counter {
        if let Err(failure) = self.validate_condition(&condition) {
            self.shared.borrow_mut().engine.fail(failure);
        }
        let caller = std::panic::Location::caller();
        let site = SourceSite {
            file: caller.file().into(),
            line: caller.line(),
            column: caller.column(),
        };
        let id = self
            .shared
            .borrow_mut()
            .engine
            .count_at(condition, Some(site));
        Counter {
            scenario: self.clone(),
            id,
        }
    }
    #[track_caller]
    pub fn monitor(&self) -> MonitorBuilder {
        let caller = std::panic::Location::caller();
        MonitorBuilder {
            scenario: self.clone(),
            description: None,
            site: SourceSite {
                file: caller.file().into(),
                line: caller.line(),
                column: caller.column(),
            },
        }
    }
}
pub struct FaultInput {
    scenario: Scenario,
}
impl FaultInput {
    #[track_caller]
    fn queue(&self, fault: Fault) -> Result<(), Failure> {
        let supported = self.scenario.shared.borrow().fault_caps.supports(&fault);
        if !supported {
            return Err(self
                .scenario
                .error(format!("unsupported fault {}", fault.kind_name())));
        }
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .queue_input(Action::Fault(fault));
        Ok(())
    }
    #[track_caller]
    pub fn sram_xor(&self, addr: u64, xor: u8) -> Result<(), Failure> {
        self.queue(Fault::SramXor { addr, xor })
    }
    #[track_caller]
    pub fn reg_xor(&self, core: u8, reg: impl Into<String>, xor: u32) -> Result<(), Failure> {
        self.queue(Fault::RegXor {
            core,
            reg: reg.into(),
            xor,
        })
    }
    #[track_caller]
    pub fn flash_xor(&self, addr: u64, xor: u8) -> Result<(), Failure> {
        self.queue(Fault::FlashXor { addr, xor })
    }
    #[track_caller]
    pub fn watchdog_reset(&self) -> Result<(), Failure> {
        self.queue(Fault::WatchdogReset)
    }
    #[track_caller]
    pub fn uart_rx_error(
        &self,
        port: u8,
        bytes: impl Into<Vec<u8>>,
        error: UartLineError,
    ) -> Result<(), Failure> {
        self.queue(Fault::UartRx {
            port,
            bytes: bytes.into(),
            error,
        })
    }
    #[track_caller]
    pub fn dma_bus_error(&self, channel: u8, kind: DmaBusErrorKind) -> Result<(), Failure> {
        self.queue(Fault::DmaBusError { channel, kind })
    }
}
pub struct WaitBuilder {
    scenario: Scenario,
    condition: Condition,
    invalid: Option<Failure>,
    within: Option<DurationTicks>,
    from: Option<u64>,
    site: Option<SourceSite>,
}
impl WaitBuilder {
    pub fn within(mut self, duration: impl Into<DurationTicks>) -> Self {
        self.within = Some(duration.into());
        self
    }
    pub fn from(mut self, event: &Event) -> Self {
        self.from = Some(event.tick);
        self
    }
}
impl IntoFuture for WaitBuilder {
    type Output = Result<Event, Failure>;
    type IntoFuture = WaitEventFuture;
    fn into_future(self) -> Self::IntoFuture {
        if let Some(failure) = self.invalid {
            return WaitEventFuture {
                inner: None,
                failure: Some(failure),
            };
        }
        let mut state = self.scenario.shared.borrow_mut();
        let duration = self.within.map(|d| {
            state
                .engine
                .duration(self.from.unwrap_or(state.engine.now), d)
        });
        let id = state
            .engine
            .wait(self.condition, duration.map(|x| x.0), self.from, self.site);
        state.engine.set_virtual_end(id, duration.and_then(|x| x.1));
        drop(state);
        WaitEventFuture {
            inner: Some(WaitFuture {
                scenario: self.scenario,
                id,
            }),
            failure: None,
        }
    }
}
use std::future::IntoFuture;
pub struct WaitFuture {
    scenario: Scenario,
    id: u64,
}
impl Future for WaitFuture {
    type Output = Result<(), Failure>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        match self.scenario.shared.borrow_mut().results.remove(&self.id) {
            Some(ReadyResult::Timeout(f)) => Poll::Ready(Err(*f)),
            Some(_) => Poll::Ready(Ok(())),
            None => Poll::Pending,
        }
    }
}
pub struct WaitEventFuture {
    inner: Option<WaitFuture>,
    failure: Option<Failure>,
}
impl Future for WaitEventFuture {
    type Output = Result<Event, Failure>;
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(failure) = self.failure.take() {
            return Poll::Ready(Err(failure));
        }
        let inner = self
            .inner
            .as_ref()
            .expect("wait future polled after completion");
        let result = inner.scenario.shared.borrow_mut().results.remove(&inner.id);
        match result {
            Some(ReadyResult::Event(e)) => Poll::Ready(Ok(e)),
            Some(ReadyResult::Timeout(f)) => Poll::Ready(Err(*f)),
            Some(ReadyResult::Sleep) => Poll::Ready(Err(Failure::new(
                FailureKind::ScriptError,
                inner.scenario.now(),
                "unexpected sleep result",
            ))),
            None => Poll::Pending,
        }
    }
}
pub struct GpioInput {
    scenario: Scenario,
    pin: u8,
}
impl GpioInput {
    pub fn set(&self, high: bool) -> Result<(), Failure> {
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .queue_input(Action::Gpio {
                pin: PinRef::Number(self.pin),
                level: if high { Level::High } else { Level::Low },
            });
        Ok(())
    }
    pub fn release(&self) -> Result<(), Failure> {
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .queue_input(Action::Gpio {
                pin: PinRef::Number(self.pin),
                level: Level::Release,
            });
        Ok(())
    }
}
/// The other node on the cable of a CAN controller.
pub struct CanNode(Scenario, u8);
impl CanNode {
    #[track_caller]
    fn queue(&self, action: crate::can::Command) -> Result<(), Failure> {
        let caller = std::panic::Location::caller();
        let request = crate::can::CanInput {
            controller: self.1.into(),
            action,
        };
        request.validate().map_err(|e| self.0.error(e))?;
        self.0.shared.borrow_mut().engine.queue_input_at(
            Action::Can(request),
            Some(SourceSite {
                file: caller.file().into(),
                line: caller.line(),
                column: caller.column(),
            }),
        );
        Ok(())
    }
    #[track_caller]
    pub fn acknowledge(&self, on: bool) -> Result<(), Failure> {
        self.queue(crate::can::Command::Ack(on))
    }
    #[track_caller]
    pub fn send(&self, frame: crate::can::CanFrame) -> Result<(), Failure> {
        self.queue(crate::can::Command::Send(frame))
    }
    /// Matches frames that the firmware has sent and another node has acknowledged.
    pub fn frame(&self, pattern: CanPattern) -> Condition {
        Condition::Can(self.1, pattern)
    }
}
pub struct EthernetInput(Scenario);
impl EthernetInput {
    #[track_caller]
    fn queue(&self, action: EthernetAction) -> Result<(), Failure> {
        let caller = std::panic::Location::caller();
        self.0.shared.borrow_mut().engine.queue_input_at(
            Action::Ethernet(action),
            Some(SourceSite {
                file: caller.file().into(),
                line: caller.line(),
                column: caller.column(),
            }),
        );
        Ok(())
    }
    #[track_caller]
    pub fn plug(&self) -> Result<(), Failure> {
        self.queue(EthernetAction::Cable(true))
    }
    #[track_caller]
    pub fn unplug(&self) -> Result<(), Failure> {
        self.queue(EthernetAction::Cable(false))
    }
    #[track_caller]
    pub fn send(&self, bytes: impl AsRef<[u8]>) -> Result<(), Failure> {
        let bytes = bytes.as_ref();
        if !FRAME_LENGTH.contains(&bytes.len()) {
            return Err(self
                .0
                .error(PushError::InvalidLength(bytes.len()).to_string()));
        }
        self.queue(EthernetAction::Frame(bytes.to_vec()))
    }
}

pub struct UartInput {
    scenario: Scenario,
    port: u8,
}
impl UartInput {
    #[track_caller]
    pub fn send(&self, bytes: impl AsRef<[u8]>, baud: Option<u32>) -> Result<(), Failure> {
        if baud == Some(0) {
            return Err(self.scenario.error("baud must be nonzero"));
        }
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .queue_input(Action::Uart {
                port: self.port,
                bytes: bytes.as_ref().to_vec(),
                baud,
            });
        Ok(())
    }
}
pub struct ButtonInput {
    scenario: Scenario,
    name: String,
}
impl ButtonInput {
    pub fn set(&self, pressed: bool) -> Result<(), Failure> {
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .queue_input(Action::Button {
                name: self.name.clone(),
                pressed,
            });
        Ok(())
    }
    pub fn press(&self) -> Result<(), Failure> {
        self.set(true)
    }
    pub fn release(&self) -> Result<(), Failure> {
        self.set(false)
    }
}
pub struct AdcInput {
    scenario: Scenario,
    channel: u8,
    divider: f64,
}
impl AdcInput {
    #[track_caller]
    pub fn set_volts(&self, volts: f64) -> Result<(), Failure> {
        if !volts.is_finite() || volts < 0.0 || volts > u32::MAX as f64 / 1000.0 {
            return Err(self.scenario.error("ADC voltage out of range"));
        }
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .queue_input(Action::Adc {
                channel: self.channel,
                volts: volts / self.divider,
            });
        Ok(())
    }
    #[track_caller]
    pub fn set_millivolts(&self, mv: f64) -> Result<(), Failure> {
        self.set_volts(mv / 1000.0)
    }
}
pub struct Counter {
    scenario: Scenario,
    id: usize,
}
impl Counter {
    pub fn value(&self) -> u64 {
        self.scenario
            .shared
            .borrow()
            .engine
            .count_value(self.id)
            .unwrap_or(0)
    }
    #[track_caller]
    pub fn expect(&self, n: u64) -> Result<(), Failure> {
        let caller = std::panic::Location::caller();
        let site = SourceSite {
            file: caller.file().into(),
            line: caller.line(),
            column: caller.column(),
        };
        let mut state = self.scenario.shared.borrow_mut();
        let mut result = state.engine.expect_count(self.id, n);
        if let Err(failure) = result.as_mut() {
            if failure.site.is_none() {
                failure.site = Some(site.clone());
            }
            if let Some(recorded) = state.engine.outcome.failure.as_mut()
                && recorded.site.is_none()
            {
                recorded.site = Some(site);
            }
        }
        result
    }
}
pub struct MonitorBuilder {
    scenario: Scenario,
    description: Option<String>,
    site: SourceSite,
}
impl MonitorBuilder {
    pub fn described(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }
    pub fn always(self, state: State) -> MonitorHandle {
        if let Err(mut failure) = self.scenario.validate_state(&state) {
            failure.site = Some(self.site.clone());
            self.scenario.shared.borrow_mut().engine.fail(failure);
        }
        let id = self
            .scenario
            .shared
            .borrow_mut()
            .engine
            .always(state, self.description);
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .set_monitor_site(id, self.site);
        MonitorHandle {
            scenario: self.scenario,
            id,
        }
    }
    pub fn never(self, event: Condition) -> MonitorHandle {
        if let Err(mut failure) = self.scenario.validate_condition(&event) {
            failure.site = Some(self.site.clone());
            self.scenario.shared.borrow_mut().engine.fail(failure);
        }
        let id = self
            .scenario
            .shared
            .borrow_mut()
            .engine
            .never(event, self.description);
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .set_monitor_site(id, self.site);
        MonitorHandle {
            scenario: self.scenario,
            id,
        }
    }
    pub fn implies(
        self,
        trigger: Condition,
        response: Condition,
        within: impl Into<DurationTicks>,
    ) -> MonitorHandle {
        for condition in [&trigger, &response] {
            if let Err(mut failure) = self.scenario.validate_condition(condition) {
                failure.site = Some(self.site.clone());
                self.scenario.shared.borrow_mut().engine.fail(failure);
            }
        }
        let within = within.into();
        let duration = within
            .resolve(self.scenario.shared.borrow().engine.outcome.sys_clk_hz)
            .unwrap_or(u64::MAX);
        let id = self.scenario.shared.borrow_mut().engine.implies(
            trigger,
            response,
            duration,
            self.description,
        );
        if let DurationTicks::Femtoseconds(fs) = within {
            self.scenario
                .shared
                .borrow_mut()
                .engine
                .monitor_duration(id, fs.saturating_mul(1000));
        }
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .set_monitor_site(id, self.site);
        MonitorHandle {
            scenario: self.scenario,
            id,
        }
    }
}
pub struct MonitorHandle {
    scenario: Scenario,
    id: usize,
}
impl MonitorHandle {
    pub fn stop(&self) {
        self.scenario
            .shared
            .borrow_mut()
            .engine
            .stop_monitor(self.id);
    }
}
pub(crate) fn shared(
    engine: Engine,
    caps: InputCapabilities,
    fault_caps: FaultCapabilities,
    pin_count: u8,
    pins: BTreeMap<String, u8>,
) -> Rc<RefCell<Shared>> {
    Rc::new(RefCell::new(Shared {
        engine,
        caps,
        fault_caps,
        pin_count,
        pins,
        results: BTreeMap::new(),
        pixels: vec![],
        spawned: vec![],
    }))
}
pub fn run<B, F, Fut>(
    board: &mut B,
    config: crate::scenario::runner::RunConfig,
    script: F,
) -> crate::scenario::report::ScenarioOutcome
where
    B: crate::board::Board + crate::board_io::BoardInput + crate::board_io::BoardSignals + ?Sized,
    F: FnOnce(Scenario) -> Fut,
    Fut: Future<Output = Result<(), Failure>> + 'static,
{
    crate::scenario::runner::Runner::new(board, config).run(script)
}
