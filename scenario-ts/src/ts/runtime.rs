use super::{CompileError, CompiledScript, compile};
use mimop::board::Board;
use mimop::board_io::{BoardInput, BoardSignals};
use mimop::ethernet::{FRAME_LENGTH, PushError};
use mimop::fault::{DmaBusErrorKind, Fault, UartLineError};
use mimop::record::input::{Action, EthernetInput, Level, PinRef};
use mimop::record::session::Session;
use mimop::scenario::engine::{CanPattern, Condition, EventKind, FramePattern, ReadyResult, State};
use mimop::scenario::report::{Failure, FailureKind, ScenarioOutcome, SourceSite};
use mimop::scenario::rng::Rng;
use mimop::scenario::runner::DriverContext;
use mimop::scenario::runner::{BoundaryDriver, Progress, RunConfig, Runner, ScenarioRun};
use rquickjs::function::Func;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::{Context, Ctx, Exception, Function, Object, Persistent, Runtime, Value as JsValue};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[path = "math.rs"]
mod math;

struct RejectModules;
impl Resolver for RejectModules {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        Err(rquickjs::Error::new_resolving_message(
            base,
            name,
            "module loading disabled",
        ))
    }
}
impl Loader for RejectModules {
    fn load<'js>(
        &mut self,
        _: &Ctx<'js>,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<rquickjs::Module<'js, rquickjs::module::Declared>> {
        Err(rquickjs::Error::new_loading_message(
            name,
            "module loading disabled",
        ))
    }
}

type Callback = (Persistent<Function<'static>>, Persistent<Function<'static>>);
struct Host {
    shared: DriverContext,
    callbacks: BTreeMap<u64, Callback>,
    rng: Vec<Rng>,
    source: CompiledScript,
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("missing {key}"))
}
fn str_field<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    field(v, key)?
        .as_str()
        .ok_or_else(|| format!("invalid {key}"))
}
fn number(v: &Value, key: &str) -> Result<u64, String> {
    field(v, key)?
        .as_u64()
        .ok_or_else(|| format!("invalid {key}"))
}
fn small(v: &Value, key: &str) -> Result<u8, String> {
    u8::try_from(number(v, key)?).map_err(|_| format!("invalid {key}"))
}
fn source_site(source: &CompiledScript, stack: &str) -> Option<SourceSite> {
    for frame in stack.lines() {
        let Some((_, rest)) = frame.split_once("scenario.js:") else {
            continue;
        };
        let mut pieces = rest.split(':');
        let line = pieces.next()?.parse::<u32>().ok()?;
        let mut col = pieces.next()?.trim_end_matches(')').parse::<u32>().ok()?;
        if line == source.rewrite_line && col > source.rewrite_column + source.rewrite_delta {
            col -= source.rewrite_delta;
        }
        let tokens = source.lookup.get(line.saturating_sub(1) as usize)?;
        let pos = tokens.partition_point(|token| token.get_dst_col() <= col.saturating_sub(1));
        let token = tokens.get(pos.checked_sub(1)?)?;
        return Some(SourceSite {
            file: source.file_name.clone(),
            line: token.get_src_line() + 1,
            column: token.get_src_col() + 1,
        });
    }
    None
}
fn site(host: &Host, v: &Value) -> Option<SourceSite> {
    v.get("site")
        .and_then(Value::as_str)
        .and_then(|s| source_site(&host.source, s))
}
fn pin(host: &Host, v: &Value) -> Result<u8, String> {
    if let Some(n) = v.as_u64() {
        return u8::try_from(n).map_err(|_| "invalid GPIO pin".into());
    }
    let alias = v.as_str().ok_or("invalid GPIO pin")?;
    host.shared
        .pin(alias)
        .ok_or_else(|| format!("unknown pin {alias}"))
}
fn watched_pin(host: &Host, v: &Value) -> Result<u8, String> {
    let pin = pin(host, v)?;
    if pin >= host.shared.pin_count() {
        return Err(format!("unsupported GPIO pin {pin}"));
    }
    Ok(pin)
}
fn cond(host: &Host, v: &Value) -> Result<Condition, String> {
    match str_field(v, "kind")? {
        "frame" => {
            if !host.shared.capabilities().ethernet {
                return Err("unsupported Ethernet".into());
            }
            let runs = Vec::deserialize(field(v, "runs")?).map_err(|e| e.to_string())?;
            Ok(Condition::Frame(FramePattern(runs)))
        }
        "can" => {
            let n = small(v, "controller")?;
            if n >= host.shared.capabilities().can {
                return Err(format!("unsupported CAN controller {n}"));
            }
            let pattern = CanPattern::deserialize(field(v, "match")?).map_err(|e| e.to_string())?;
            Ok(Condition::Can(n, pattern))
        }
        "rise" => Ok(Condition::Rise(watched_pin(host, field(v, "pin")?)?)),
        "fall" => Ok(Condition::Fall(watched_pin(host, field(v, "pin")?)?)),
        "edge" => Ok(Condition::Edge(watched_pin(host, field(v, "pin")?)?)),
        "level" => Ok(Condition::Level(
            watched_pin(host, field(v, "pin")?)?,
            field(v, "high")?.as_bool().ok_or("invalid level")?,
        )),
        "line" => {
            let port = small(v, "port")?;
            if port >= 8 || host.shared.capabilities().paced_uart_ports & (1u8 << port) == 0 {
                return Err(format!("unsupported UART port {port}"));
            }
            let pattern = field(v, "pattern")?;
            if let Some(text) = pattern.as_str() {
                return Ok(Condition::UartLine(port, text.into()));
            }
            let flags = str_field(pattern, "flags")?;
            if !flags.chars().all(|c| "imsu".contains(c)) {
                return Err("unsupported regex flag".into());
            }
            let enabled: String = flags.chars().filter(|&c| c != 'u').collect();
            let source = str_field(pattern, "source")?;
            let pattern = if enabled.is_empty() {
                source.into()
            } else {
                format!("(?{enabled}){source}")
            };
            Ok(Condition::UartRegex(
                port,
                regex::Regex::new(&pattern).map_err(|e| e.to_string())?,
            ))
        }
        other => Err(format!("unsupported condition {other}")),
    }
}
fn state(host: &Host, v: &Value) -> Result<State, String> {
    match str_field(v, "kind")? {
        "level" => Ok(State::Level(
            watched_pin(host, field(v, "pin")?)?,
            field(v, "high")?.as_bool().ok_or("invalid level")?,
        )),
        "not" => Ok(State::Not(Box::new(state(host, field(v, "state")?)?))),
        "all" | "any" => {
            let all = str_field(v, "kind")? == "all";
            let values = field(v, "states")?.as_array().ok_or("invalid states")?;
            let mut states = values.iter().map(|v| state(host, v));
            let first = states.next().ok_or("empty states")??;
            states.try_fold(first, |a, b| {
                Ok(if all {
                    State::And(Box::new(a), Box::new(b?))
                } else {
                    State::Or(Box::new(a), Box::new(b?))
                })
            })
        }
        _ => Err("invalid state".into()),
    }
}
impl Host {
    fn call(&mut self, op: &str, v: &Value) -> Result<Value, String> {
        match op {
            "pixel" => {
                let index = field(v, "index")?
                    .as_u64()
                    .filter(|n| *n < 1024)
                    .ok_or("invalid pixel index")?;
                Ok(json!(self.shared.pixel(index as usize)))
            }
            "now" => {
                let e = &self.shared.engine();
                Ok(
                    json!({"tick":e.now.to_string(),"at":mimop::scenario::time::format_tick(e.now,e.outcome.sys_clk_hz)}),
                )
            }
            "log" => {
                self.shared.engine_mut().log(str_field(v, "text")?);
                Ok(Value::Null)
            }
            "wait" => {
                let c = cond(self, field(v, "cond")?)?;
                let hz = self.shared.engine().outcome.sys_clk_hz;
                let within = v
                    .get("within")
                    .map(|value| {
                        value
                            .as_str()
                            .ok_or("invalid within".to_string())
                            .and_then(|s| mimop::scenario::time::duration_ticks(s, hz))
                    })
                    .transpose()?;
                let from = v
                    .get("from")
                    .map(|value| {
                        value
                            .as_str()
                            .ok_or("invalid from".to_string())
                            .and_then(|s| s.parse::<u64>().map_err(|e| e.to_string()))
                    })
                    .transpose()?;
                let location = site(self, v);
                Ok(json!(
                    self.shared.engine_mut().wait(c, within, from, location)
                ))
            }
            "sleep" => {
                let hz = self.shared.engine().outcome.sys_clk_hz;
                let ticks = mimop::scenario::time::duration_ticks(str_field(v, "duration")?, hz)?;
                let location = site(self, v);
                Ok(json!(self.shared.engine_mut().sleep(ticks, location)))
            }
            "count" => {
                let c = cond(self, field(v, "cond")?)?;
                let location = site(self, v);
                Ok(json!(self.shared.engine_mut().count_at(c, location)))
            }
            "count_value" => Ok(json!(
                self.shared
                    .engine()
                    .count_value(number(v, "id")? as usize)
                    .ok_or("invalid counter")?
            )),
            "expect" => {
                let id = number(v, "id")? as usize;
                let expected = number(v, "n")?;
                let result = { self.shared.engine_mut().expect_count(id, expected) };
                if let Err(mut f) = result {
                    if f.site.is_none() {
                        f.site = site(self, v);
                    }
                    return Ok(json!({"__error":f}));
                }
                Ok(Value::Null)
            }
            "monitor" => {
                let description = v
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let id = match str_field(v, "kind")? {
                    "always" => {
                        let s = state(self, field(v, "state")?)?;
                        self.shared.engine_mut().always(s, description)
                    }
                    "never" => {
                        let c = cond(self, field(v, "event")?)?;
                        self.shared.engine_mut().never(c, description)
                    }
                    "implies" => {
                        let t = cond(self, field(v, "trigger")?)?;
                        let r = cond(self, field(v, "response")?)?;
                        let hz = self.shared.engine().outcome.sys_clk_hz;
                        let ticks =
                            mimop::scenario::time::duration_ticks(str_field(v, "within")?, hz)?;
                        self.shared.engine_mut().implies(t, r, ticks, description)
                    }
                    _ => return Err("invalid monitor".into()),
                };
                if let Some(s) = site(self, v) {
                    self.shared.engine_mut().set_monitor_site(id, s);
                }
                Ok(json!(id))
            }
            "stop" => {
                self.shared
                    .engine_mut()
                    .stop_monitor(number(v, "id")? as usize);
                Ok(Value::Null)
            }
            "rng" => {
                let rng = self.shared.engine_mut().rng(str_field(v, "name")?)?;
                let id = self.rng.len();
                self.rng.push(rng);
                Ok(json!(id))
            }
            "rng_next" => Ok(json!(
                self.rng
                    .get_mut(number(v, "id")? as usize)
                    .ok_or("invalid RNG")?
                    .next_u64()
                    .to_string()
            )),
            "input" => {
                self.input(v)?;
                Ok(Value::Null)
            }
            _ => Err(format!("unknown operation {op}")),
        }
    }
    fn input(&mut self, v: &Value) -> Result<(), String> {
        let caps = self.shared.capabilities();
        let fault_caps = self.shared.fault_capabilities();
        let action = match str_field(v, "kind")? {
            "usb" => {
                use mimop::record::input::UsbInput;
                if !caps.usb {
                    return Err("unsupported USB".into());
                }
                let action =
                    UsbInput::deserialize(field(v, "action")?).map_err(|e| e.to_string())?;
                if matches!(&action,UsbInput::Transfer(t) if !t.valid()) {
                    return Err("invalid USB transfer".into());
                }
                Action::Usb(action)
            }
            "can" => {
                let x = mimop::can::CanInput::deserialize(field(v, "request")?)
                    .map_err(|e| e.to_string())?;
                if x.controller >= usize::from(caps.can) {
                    return Err(format!("unsupported CAN controller {}", x.controller));
                }
                x.validate()?;
                Action::Can(x)
            }
            "spi" => {
                let x = mimop::board_io::SpiTransfer::deserialize(field(v, "transfer")?)
                    .map_err(|e| e.to_string())?;
                x.validate().map_err(|e| e.to_string())?;
                Action::Spi(x)
            }
            "i2c" => {
                let x = mimop::board_io::I2cTransfer::deserialize(field(v, "transfer")?)
                    .map_err(|e| e.to_string())?;
                x.validate().map_err(|e| e.to_string())?;
                Action::I2c(x)
            }
            "plug" | "unplug" | "frame" if !caps.ethernet => {
                return Err("unsupported Ethernet".into());
            }
            kind @ ("plug" | "unplug") => Action::Ethernet(EthernetInput::Cable(kind == "plug")),
            "frame" => {
                let bytes: Vec<u8> =
                    Vec::deserialize(field(v, "bytes")?).map_err(|e| e.to_string())?;
                if !FRAME_LENGTH.contains(&bytes.len()) {
                    return Err(PushError::InvalidLength(bytes.len()).to_string());
                }
                Action::Ethernet(EthernetInput::Frame(bytes))
            }
            "fault" => {
                let fault = match str_field(v, "fault")? {
                    "sram-xor" => Fault::SramXor {
                        addr: number(v, "addr")?,
                        xor: small(v, "xor")?,
                    },
                    "reg-xor" => Fault::RegXor {
                        core: small(v, "core")?,
                        reg: str_field(v, "reg")?.to_owned(),
                        xor: u32::try_from(number(v, "xor")?).map_err(|_| "invalid xor")?,
                    },
                    "flash-xor" => Fault::FlashXor {
                        addr: number(v, "addr")?,
                        xor: small(v, "xor")?,
                    },
                    "watchdog-reset" => Fault::WatchdogReset,
                    "uart-rx-error" => {
                        let error = match str_field(v, "error")? {
                            "framing" => UartLineError::Framing,
                            "parity" => UartLineError::Parity,
                            "break" => UartLineError::Break,
                            "noise" => UartLineError::Noise,
                            _ => return Err("invalid UART line error".into()),
                        };
                        let bytes = if let Some(text) = v.get("text").and_then(Value::as_str) {
                            text.as_bytes().to_vec()
                        } else {
                            field(v, "bytes")?
                                .as_array()
                                .ok_or("invalid bytes")?
                                .iter()
                                .map(|x| {
                                    x.as_u64()
                                        .and_then(|n| u8::try_from(n).ok())
                                        .ok_or("invalid byte")
                                })
                                .collect::<Result<Vec<_>, _>>()?
                        };
                        Fault::UartRx {
                            port: small(v, "port")?,
                            bytes,
                            error,
                        }
                    }
                    "dma-bus-error" => Fault::DmaBusError {
                        channel: small(v, "channel")?,
                        kind: match str_field(v, "access")? {
                            "read" => DmaBusErrorKind::Read,
                            "write" => DmaBusErrorKind::Write,
                            _ => return Err("invalid DMA access".into()),
                        },
                    },
                    _ => return Err("invalid fault".into()),
                };
                if !fault_caps.supports(&fault) {
                    return Err(format!("unsupported fault {}", fault.kind_name()));
                }
                Action::Fault(fault)
            }
            "reset" => {
                if !caps.reset {
                    return Err("unsupported reset".into());
                }
                Action::Reset
            }
            "gpio" => {
                let p = pin(self, field(v, "pin")?)?;
                if !caps.can_drive(p) {
                    return Err(format!("unsupported GPIO pin {p}"));
                }
                Action::Gpio {
                    pin: PinRef::Number(p),
                    level: if v.get("release").and_then(Value::as_bool) == Some(true) {
                        Level::Release
                    } else if v.get("high").and_then(Value::as_bool) == Some(true) {
                        Level::High
                    } else {
                        Level::Low
                    },
                }
            }
            "button" => {
                let name = str_field(v, "name")?;
                if !caps.buttons.iter().any(|s| s == name) {
                    return Err(format!("unsupported button {name}"));
                }
                Action::Button {
                    name: name.into(),
                    pressed: field(v, "pressed")?.as_bool().ok_or("invalid pressed")?,
                }
            }
            "temperature" => {
                Action::Temperature(field(v, "celsius")?.as_f64().ok_or("invalid temperature")?)
            }
            "adc" => {
                let (channel, divider) = match field(v, "channel")?.as_str() {
                    Some(name) => {
                        let s = caps
                            .supply(name)
                            .ok_or_else(|| format!("unsupported supply {name}"))?;
                        (s.channel, s.divider)
                    }
                    None => (small(v, "channel")?, 1),
                };
                let volts = field(v, "volts")?.as_f64().ok_or("invalid voltage")?;
                if channel >= 32
                    || caps.adc_channels & (1u32 << channel) == 0
                    || !volts.is_finite()
                    || volts < 0.0
                    || volts > u32::MAX as f64 / 1000.0
                {
                    return Err("invalid ADC input".into());
                }
                Action::Adc {
                    channel,
                    volts: volts / f64::from(divider),
                }
            }
            "uart" => {
                let port = small(v, "port")?;
                if port >= 8 || caps.paced_uart_ports & (1u8 << port) == 0 {
                    return Err(format!("unsupported UART port {port}"));
                }
                let bytes = if let Some(text) = v.get("text").and_then(Value::as_str) {
                    text.as_bytes().to_vec()
                } else {
                    field(v, "bytes")?
                        .as_array()
                        .ok_or("invalid bytes")?
                        .iter()
                        .map(|x| {
                            x.as_u64()
                                .and_then(|n| u8::try_from(n).ok())
                                .ok_or("invalid byte")
                        })
                        .collect::<Result<Vec<_>, _>>()?
                };
                let baud = v
                    .get("baud")
                    .map(|value| {
                        value
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or("invalid baud")
                    })
                    .transpose()?;
                if baud == Some(0) {
                    return Err("invalid baud".into());
                }
                Action::Uart { port, bytes, baud }
            }
            _ => return Err("invalid input".into()),
        };
        let location = site(self, v);
        self.shared.engine_mut().queue_input_at(action, location);
        Ok(())
    }
}
type Rejections = Rc<RefCell<Vec<(Persistent<JsValue<'static>>, String, String)>>>;
struct JsDriver {
    runtime: Option<Runtime>,
    context: Option<Context>,
    host: Rc<RefCell<Host>>,
    rejections: Rejections,
    settled: bool,
    interrupt_count: Rc<RefCell<usize>>,
}
impl JsDriver {
    fn new(shared: DriverContext, source: CompiledScript) -> Self {
        let host = Rc::new(RefCell::new(Host {
            shared: shared.clone(),
            callbacks: BTreeMap::new(),
            rng: vec![],
            source,
        }));
        let mut driver = Self {
            runtime: None,
            context: None,
            host,
            rejections: Rc::new(RefCell::new(vec![])),
            settled: false,
            interrupt_count: Rc::new(RefCell::new(0)),
        };
        if let Err(message) = driver.init() {
            let tick = shared.engine().now;
            let mut failure = Failure::new(FailureKind::ScriptError, tick, &message);
            failure.site = source_site(&driver.host.borrow().source, &message);
            shared.engine_mut().fail(failure);
            driver.settled = true;
        }
        driver
    }
    fn init(&mut self) -> Result<(), String> {
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        runtime.set_memory_limit(256 * 1024 * 1024);
        // QuickJS disables its limit if it exceeds the wasm shadow-stack top.
        // In Node, 64 KiB stops recursive JS at 236 calls; the old 1 MiB
        // setting hit the host stack instead. This leaves a wide margin for
        // the roughly 1 MiB native stack shared with wasm call frames.
        #[cfg(target_arch = "wasm32")]
        runtime.set_max_stack_size(64 * 1024);
        #[cfg(not(target_arch = "wasm32"))]
        runtime.set_max_stack_size(1024 * 1024);
        runtime.set_loader(RejectModules, RejectModules);
        let rejections = self.rejections.clone();
        runtime.set_host_promise_rejection_tracker(Some(Box::new(
            move |ctx, promise, reason, handled| {
                let mut entries = rejections.borrow_mut();
                if handled {
                    entries.retain(|(saved, _, _)| {
                        saved.clone().restore(&ctx).is_ok_and(|v| v != promise)
                    });
                } else {
                    let message = reason
                        .as_object()
                        .and_then(|o| o.get::<_, String>("message").ok())
                        .unwrap_or_else(|| format!("{reason:?}"));
                    let stack = reason
                        .as_object()
                        .and_then(|o| o.get::<_, String>("stack").ok())
                        .unwrap_or_default();
                    entries.push((Persistent::save(&ctx, promise), message, stack));
                }
            },
        )));
        let callbacks = self.interrupt_count.clone();
        // The guard bounds one zero-time burst of JavaScript.
        runtime.set_interrupt_handler(Some(Box::new(move || {
            let mut n = callbacks.borrow_mut();
            *n += 1;
            *n > 100_000
        })));
        let context = Context::full(&runtime).map_err(|e| e.to_string())?;
        let host = self.host.clone();
        let result = context.with(|ctx| Self::start_script(ctx, &host));
        let message = result.map_err(|e| {
            if *self.interrupt_count.borrow() > 100_000 {
                let tick = self.host.borrow().shared.engine().now;
                return format!("script did not yield within the runaway budget at tick {tick}");
            }
            context.with(|ctx| {
                let value = ctx.catch();
                let detail = value
                    .as_object()
                    .and_then(|o| {
                        o.get::<_, String>("stack")
                            .ok()
                            .or_else(|| o.get::<_, String>("message").ok())
                    })
                    .unwrap_or_else(|| format!("{value:?}"));
                format!("{e}: {detail}")
            })
        });
        self.runtime = Some(runtime);
        self.context = Some(context);
        message
    }
    fn start_script<'js>(ctx: Ctx<'js>, host: &Rc<RefCell<Host>>) -> rquickjs::Result<()> {
        let globals = ctx.globals();
        let object = Object::new(ctx.clone())?;
        let caller = host.clone();
        object.set(
            "call",
            Func::new(
                move |ctx: Ctx<'_>, op: String, text: String| -> rquickjs::Result<String> {
                    let value: Value = serde_json::from_str(&text)
                        .map_err(|e| Exception::throw_message(&ctx, &e.to_string()))?;
                    let result = caller
                        .borrow_mut()
                        .call(&op, &value)
                        .map_err(|e| Exception::throw_message(&ctx, &e))?;
                    Ok(result.to_string())
                },
            ),
        )?;
        let store = host.clone();
        object.set(
            "store",
            Func::new(
                move |id: u64,
                      resolve: Persistent<Function<'static>>,
                      reject: Persistent<Function<'static>>| {
                    store.borrow_mut().callbacks.insert(id, (resolve, reject));
                },
            ),
        )?;
        object.set("ethernet", host.borrow().shared.capabilities().ethernet)?;
        globals.set("__host", object)?;
        math::install(&ctx)?;
        ctx.eval::<(), _>("delete globalThis.Date; Math.random = () => { throw new Error('Math.random disabled'); }; delete globalThis.setTimeout; delete globalThis.setInterval; delete globalThis.performance; delete globalThis.WeakRef; delete globalThis.FinalizationRegistry;")?;
        ctx.eval::<(), _>(include_str!("net.js"))?;
        ctx.eval::<(), _>(include_str!("prelude.js"))?;
        let mut options = rquickjs::context::EvalOptions::default();
        options.filename = Some("scenario.js".into());
        ctx.eval_with_options::<(), _>(host.borrow().source.js.clone(), options)?;
        ctx.eval::<(), _>("__scenario_start()")?;
        Ok(())
    }
    fn drive(&mut self, shared: &DriverContext) {
        let Some(context) = self.context.clone() else {
            return;
        };
        *self.interrupt_count.borrow_mut() = 0;
        let result = context.with(|ctx| self.drive_context(ctx, shared));
        if let Err(e) = result {
            let tick = shared.engine().now;
            let runaway = *self.interrupt_count.borrow() > 100_000;
            let (message, stack) = context.with(|ctx| {
                let value = ctx.catch();
                let object = value.as_object();
                let message = object
                    .and_then(|o| o.get::<_, String>("message").ok())
                    .unwrap_or_else(|| e.to_string());
                let stack = object
                    .and_then(|o| o.get::<_, String>("stack").ok())
                    .unwrap_or_default();
                (message, stack)
            });
            let message = if runaway {
                format!("script did not yield within the runaway budget at tick {tick}")
            } else {
                message
            };
            let mut failure = Failure::new(FailureKind::ScriptError, tick, message);
            failure.site = source_site(&self.host.borrow().source, &stack);
            shared.engine_mut().fail(failure);
        }
    }
    fn drain_jobs(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
        ctx.drain_jobs().map_err(|error| {
            let value = error.into_value(ctx).unwrap_or_else(|_| ctx.catch());
            ctx.throw(value)
        })
    }
    fn event_json(event: mimop::scenario::engine::Event, hz: u64) -> Value {
        let (kind, pin, level, port, line) = match event.kind {
            EventKind::Rise(pin) => ("rise", Some(pin), Some(true), None, None),
            EventKind::Fall(pin) => ("fall", Some(pin), Some(false), None, None),
            EventKind::Level(pin, high) => ("level", Some(pin), Some(high), None, None),
            EventKind::UartLine(port, line) => ("line", None, None, Some(port), Some(line)),
            EventKind::Frame(data) => {
                return json!({
                    "tick": event.tick.to_string(),
                    "at": mimop::scenario::time::format_tick(event.tick, hz),
                    "kind": "frame",
                    "data": data.as_ref(),
                });
            }
            EventKind::Can(controller, f) => {
                return json!({
                    "tick": event.tick.to_string(),
                    "at": mimop::scenario::time::format_tick(event.tick, hz),
                    "kind": "can",
                    "controller": controller,
                    "id": f.id,
                    "extended": f.extended,
                    "remote": f.remote,
                    "fd": f.fd,
                    "brs": f.brs,
                    "esi": f.esi,
                    "dlc": f.dlc,
                    "data": f.data,
                });
            }
            EventKind::UartByte(port, _) => ("byte", None, None, Some(port), None),
        };
        json!({
            "tick": event.tick.to_string(),
            "at": mimop::scenario::time::format_tick(event.tick, hz),
            "kind": kind,
            "pin": pin,
            "level": level,
            "port": port,
            "line": line,
        })
    }
    fn drive_context<'js>(
        &mut self,
        ctx: Ctx<'js>,
        shared: &DriverContext,
    ) -> rquickjs::Result<()> {
        if shared.engine().outcome.failure.is_none() {
            Self::drain_jobs(&ctx)?;
        }
        loop {
            if shared.engine().outcome.failure.is_some() {
                break;
            }
            let ready = { shared.engine_mut().pop_ready() };
            let Some(ready) = ready else { break };
            let callback = self.host.borrow_mut().callbacks.remove(&ready.id);
            if let Some((resolve, reject)) = callback {
                match ready.result {
                    ReadyResult::Event(event) => {
                        let hz = shared.engine().outcome.sys_clk_hz;
                        let value = Self::event_json(event, hz);
                        let parse: Function = ctx.globals().get("__scenario_parse_event")?;
                        let object: JsValue = parse.call((value.to_string(),))?;
                        resolve.restore(&ctx)?.call::<_, ()>((object,))?;
                    }
                    ReadyResult::Sleep => {
                        resolve.restore(&ctx)?.call::<_, ()>(())?;
                    }
                    ReadyResult::Timeout(failure) => {
                        reject.restore(&ctx)?.call::<_, ()>((
                            serde_json::to_string(&failure).unwrap_or_default(),
                        ))?;
                    }
                }
            }
            Self::drain_jobs(&ctx)?;
            if shared.engine().outcome.failure.is_some() {
                break;
            }
        }
        self.read_status(&ctx, shared)
    }
    fn read_status(&mut self, ctx: &Ctx<'_>, shared: &DriverContext) -> rquickjs::Result<()> {
        let text: String = ctx.eval("__scenario_status()")?;
        let status: Value = serde_json::from_str(&text).unwrap_or_default();
        self.settled = status.get("main").and_then(Value::as_bool) == Some(true)
            && status.get("tasks").and_then(Value::as_u64) == Some(0);
        if let Some(failure) = status.get("failure").filter(|value| !value.is_null()) {
            let original = failure
                .get("detail")
                .and_then(|value| serde_json::from_value::<Failure>(value.clone()).ok());
            let failure = original.unwrap_or_else(|| {
                let mut result = Failure::new(
                    FailureKind::ScriptError,
                    shared.engine().now,
                    failure
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("script error"),
                );
                result.site = failure
                    .get("stack")
                    .and_then(Value::as_str)
                    .and_then(|stack| source_site(&self.host.borrow().source, stack));
                result
            });
            shared.engine_mut().fail(failure);
        }
        if let Some((_, message, stack)) = self.rejections.borrow().first() {
            let mut failure = Failure::new(
                FailureKind::ScriptError,
                shared.engine().now,
                format!("unhandled rejection: {message}"),
            );
            failure.site = source_site(&self.host.borrow().source, stack);
            shared.engine_mut().fail(failure);
        }
        Ok(())
    }
}
impl BoundaryDriver for JsDriver {
    fn quiesce(&mut self, shared: &DriverContext) {
        self.drive(shared);
    }
    fn settled(&self) -> bool {
        self.settled
    }
}
impl Drop for JsDriver {
    fn drop(&mut self) {
        self.host.borrow_mut().callbacks.clear();
        self.rejections.borrow_mut().clear();
        self.context.take();
        self.runtime.take();
    }
}

pub struct TsRun<'a>(ScenarioRun<'a>);
impl<'a> TsRun<'a> {
    pub fn start<B, H>(
        board: &mut B,
        session: Session<'a>,
        config: RunConfig,
        compiled: CompiledScript,
        hook: H,
    ) -> Self
    where
        B: Board + BoardInput + BoardSignals + ?Sized,
        H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
    {
        Self(ScenarioRun::start_driver(
            board,
            session,
            config,
            |shared| JsDriver::new(shared, compiled),
            hook,
        ))
    }
    pub fn resume<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        max_ticks: u64,
    ) -> Progress {
        self.0.resume(board, max_ticks)
    }
    pub fn keep_cable_frames(&mut self) {
        self.0.keep_cable_frames();
    }
    pub fn take_cable_frames(&mut self) -> Vec<mimop::record::session::CableFrame> {
        self.0.take_cable_frames()
    }
    pub fn session(&self) -> &Session<'a> {
        self.0.session()
    }
    pub fn config(&self) -> RunConfig {
        self.0.config()
    }
    pub fn finish<B: Board + BoardInput + BoardSignals + ?Sized>(
        self,
        board: &mut B,
    ) -> Result<mimop::record::session::SessionReport, String> {
        self.0.finish(board)
    }
}

pub fn run_ts<B: Board + BoardInput + BoardSignals + ?Sized>(
    board: &mut B,
    config: RunConfig,
    source: &str,
    file_name: &str,
) -> Result<ScenarioOutcome, CompileError> {
    let compiled = compile(source, file_name)?;
    Ok(run_compiled_with_runner(
        &mut Runner::new(board, config),
        compiled,
        |_, _| Ok(()),
    ))
}
pub fn run_ts_with_runner<'a, B, H>(
    runner: &mut Runner<'a, B>,
    source: &str,
    file_name: &str,
    hook: H,
) -> Result<ScenarioOutcome, CompileError>
where
    B: Board + BoardInput + BoardSignals + ?Sized,
    H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
{
    let compiled = compile(source, file_name)?;
    Ok(run_compiled_with_runner(runner, compiled, hook))
}
pub fn run_compiled_with_runner<'a, B, H>(
    runner: &mut Runner<'a, B>,
    compiled: CompiledScript,
    hook: H,
) -> ScenarioOutcome
where
    B: Board + BoardInput + BoardSignals + ?Sized,
    H: FnOnce(&mut Session<'a>, &mut B) -> Result<(), String>,
{
    runner.run_driver_with_initial_hook(|shared| JsDriver::new(shared, compiled), hook)
}
