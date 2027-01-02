use crate::fault::{DmaBusErrorKind, Fault, UartLineError};
use crate::record::time::parse_time_fs;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq)]
pub struct InputEvent {
    pub at: At,
    pub action: Action,
}
#[cfg(test)]
mod dma_fault_tests {
    use super::*;

    #[test]
    fn dma_bus_error_record_replay_round_trip() {
        for (access, kind) in [
            ("read", DmaBusErrorKind::Read),
            ("write", DmaBusErrorKind::Write),
        ] {
            let input = format!(
                "version=1\n[[event]]\ntick=7\nfault='dma-bus-error'\nchannel=3\naccess='{access}'\n"
            );
            let parsed = InputScript::from_toml(&input).unwrap();
            assert_eq!(
                parsed.events[0].action,
                Action::Fault(Fault::DmaBusError { channel: 3, kind })
            );
            assert_eq!(
                InputScript::from_toml(&parsed.to_toml().unwrap()).unwrap(),
                parsed
            );
        }
        assert!(
            InputScript::from_toml(
                "version=1\n[[event]]\ntick=7\nfault='dma-bus-error'\nchannel=3\naccess='fetch'\n"
            )
            .is_err()
        );
    }
}
#[cfg(test)]
mod new_fault_tests {
    use super::*;
    #[test]
    fn reg_and_flash_round_trip() {
        for (source, fault) in [
            (
                "version=1\n[[event]]\ntick=3\nfault='reg-xor'\nreg='sp'\nxor=4\n",
                Fault::RegXor {
                    core: 0,
                    reg: "sp".into(),
                    xor: 4,
                },
            ),
            (
                "version=1\n[[event]]\ntick=3\nfault='flash-xor'\naddr=268435456\nxor=1\n",
                Fault::FlashXor {
                    addr: 0x1000_0000,
                    xor: 1,
                },
            ),
        ] {
            let parsed = InputScript::from_toml(source).unwrap();
            assert_eq!(parsed.events[0].action, Action::Fault(fault));
            assert_eq!(
                InputScript::from_toml(&parsed.to_toml().unwrap()).unwrap(),
                parsed
            );
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum At {
    Tick(u64),
    Fs(u128),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinRef {
    Number(u8),
    Name(String),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    High,
    Low,
    Release,
}
#[derive(Debug, Clone, PartialEq)]
pub enum EthernetInput {
    Cable(bool),
    Frame(Vec<u8>),
}
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbInput {
    Peer { spec: String, bytes: Vec<u8> },
    Event(crate::usb::BusEvent),
    Transfer(crate::usb::Transfer),
    Expect(Vec<u8>),
    Cable(bool),
    Serial(Vec<u8>),
    Dtr(bool),
}
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Can(crate::can::CanInput),
    Usb(UsbInput),
    Spi(crate::board_io::SpiTransfer),
    I2c(crate::board_io::I2cTransfer),
    Ethernet(EthernetInput),
    Gpio {
        pin: PinRef,
        level: Level,
    },
    Button {
        name: String,
        pressed: bool,
    },
    Uart {
        port: u8,
        bytes: Vec<u8>,
        /// An explicit baud persists for later UART events on this port until changed.
        baud: Option<u32>,
    },
    Temperature(f64),
    Adc {
        channel: u8,
        volts: f64,
    },
    /// A voltage of the board that an ADC channel measures, such as VSYS.
    Supply {
        name: String,
        volts: f64,
    },
    Reset,
    Fault(Fault),
}
#[derive(Debug, Clone, PartialEq)]
pub struct InputScript {
    pub version: u32,
    pub events: Vec<InputEvent>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum RawPin {
    Number(u8),
    Name(String),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum RawLevel {
    Word(String),
    Number(u8),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    t: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tick: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gpio: Option<RawPin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level: Option<RawLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    button: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pressed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ethernet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    can: Option<crate::can::CanInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usb: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transfer: Option<crate::usb::Transfer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<crate::usb::BusEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dtr: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uart: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    baud: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spi: Option<crate::board_io::SpiTransfer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    i2c: Option<crate::board_io::I2cTransfer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    adc: Option<RawPin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reset: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fault: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    access: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    core: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    addr: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    xor: Option<u32>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScript {
    version: u32,
    #[serde(rename = "event", default)]
    events: Vec<RawEvent>,
}
impl InputScript {
    pub fn from_jsonl(s: &str) -> Result<Self, String> {
        let events = s
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        Self::from_raw(RawScript { version: 1, events })
    }
    pub fn to_jsonl(&self) -> Result<String, String> {
        let mut lines = String::new();
        for e in self.to_raw()?.events {
            lines.push_str(&serde_json::to_string(&e).map_err(|e| e.to_string())?);
            lines.push('\n');
        }
        Ok(lines)
    }
    pub fn from_toml(s: &str) -> Result<Self, String> {
        let raw: RawScript = toml::from_str(s).map_err(|e| e.to_string())?;
        Self::from_raw(raw)
    }
    pub fn from_json(s: &str) -> Result<Self, String> {
        let raw: RawScript = serde_json::from_str(s).map_err(|e| e.to_string())?;
        Self::from_raw(raw)
    }
    fn from_raw(raw: RawScript) -> Result<Self, String> {
        if raw.version != 1 {
            return Err("input script version must be 1".into());
        }
        let mut events = Vec::new();
        for (i, r) in raw.events.into_iter().enumerate() {
            let parse = || -> Result<InputEvent, String> {
                let at = match (r.tick, r.t) {
                    (Some(n), None) => At::Tick(n),
                    (None, Some(t)) => At::Fs(parse_time_fs(&t)?),
                    _ => return Err("exactly one of tick or t is required".into()),
                };
                let count = usize::from(r.gpio.is_some())
                    + usize::from(r.can.is_some())
                    + usize::from(r.usb.is_some())
                    + usize::from(r.ethernet.is_some())
                    + usize::from(r.button.is_some())
                    + usize::from(r.uart.is_some() && r.fault.is_none())
                    + usize::from(r.spi.is_some())
                    + usize::from(r.i2c.is_some())
                    + usize::from(r.adc.is_some())
                    + usize::from(r.temperature.is_some())
                    + usize::from(r.reset.is_some())
                    + usize::from(r.fault.is_some());
                if count != 1 {
                    return Err("exactly one action is required".into());
                }
                let fault_fields = r.addr.is_some()
                    || r.xor.is_some()
                    || r.core.is_some()
                    || r.reg.is_some()
                    || r.error.is_some()
                    || r.channel.is_some()
                    || r.access.is_some();
                if r.fault.is_none() && fault_fields {
                    return Err("unexpected fault fields".into());
                }
                if r.event.is_some() && r.usb.as_deref() != Some("event") {
                    return Err("unexpected USB event".into());
                }
                if r.transfer.is_some() && r.usb.as_deref() != Some("transfer") {
                    return Err("unexpected USB transfer".into());
                }
                if r.dtr.is_some() && r.usb.is_none() {
                    return Err("unexpected dtr".into());
                }
                let action = if let Some(kind) = r.usb {
                    if r.level.is_some()
                        || r.pressed.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("unexpected fields for usb".into());
                    }
                    Action::Usb(match (kind.as_str(),r.bytes,r.text,r.dtr){
 ("peer",b,Some(spec),None) if !spec.is_empty()&&spec.len()<=256&&b.as_ref().is_none_or(|v|v.len()<=4194304)=>UsbInput::Peer{spec,bytes:b.unwrap_or_default()},
 ("event",None,None,None)=>UsbInput::Event(r.event.ok_or("missing USB event")?),
 ("transfer",None,None,None)=>UsbInput::Transfer(r.transfer.filter(|t|t.valid()).ok_or("invalid USB transfer")?),
 ("expect",Some(b),None,None)=>UsbInput::Expect(b),
 ("plug",None,None,None)=>UsbInput::Cable(true),
 ("unplug",None,None,None)=>UsbInput::Cable(false),
 ("serial",Some(b),None,None) if !b.is_empty()=>UsbInput::Serial(b),
 ("serial",None,Some(t),None) if !t.is_empty()=>UsbInput::Serial(t.into_bytes()),
 ("dtr",None,None,Some(v))=>UsbInput::Dtr(v),
 _=>return Err("expected usb peer, plug, unplug, event, transfer, expect, serial with bytes or text, or dtr with a boolean".into())
 })
                } else if let Some(x) = r.can {
                    if r.level.is_some()
                        || r.pressed.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("unexpected fields for can".into());
                    }
                    x.validate()?;
                    Action::Can(x)
                } else if let Some(x) = r.spi {
                    if r.level.is_some()
                        || r.pressed.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("unexpected fields for spi".into());
                    }
                    x.validate().map_err(|e| e.to_string())?;
                    Action::Spi(x)
                } else if let Some(x) = r.i2c {
                    if r.level.is_some()
                        || r.pressed.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("unexpected fields for i2c".into());
                    }
                    x.validate().map_err(|e| e.to_string())?;
                    Action::I2c(x)
                } else if let Some(kind) = r.ethernet {
                    if r.level.is_some()
                        || r.pressed.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                        || r.text.is_some()
                    {
                        return Err("unexpected fields for ethernet".into());
                    }
                    Action::Ethernet(match (kind.as_str(), r.bytes) {
                        ("plug", None) => EthernetInput::Cable(true),
                        ("unplug", None) => EthernetInput::Cable(false),
                        ("frame", Some(data)) => {
                            use crate::ethernet::FRAME_LENGTH;
                            if !FRAME_LENGTH.contains(&data.len()) {
                                return Err(format!("expected {FRAME_LENGTH:?} Ethernet bytes"));
                            }
                            EthernetInput::Frame(data)
                        }
                        _ => {
                            return Err("expected ethernet plug, unplug or frame with bytes".into());
                        }
                    })
                } else if let Some(kind) = r.fault {
                    if r.level.is_some()
                        || r.pressed.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("unexpected fields for fault".into());
                    }
                    match kind.as_str() {
                        "reg-xor"
                            if r.addr.is_none()
                                && r.uart.is_none()
                                && r.channel.is_none()
                                && r.access.is_none()
                                && r.error.is_none()
                                && r.text.is_none()
                                && r.bytes.is_none() =>
                        {
                            Action::Fault(Fault::RegXor {
                                core: r.core.unwrap_or(0),
                                reg: r.reg.ok_or("reg-xor requires reg")?,
                                xor: r
                                    .xor
                                    .filter(|n| *n != 0)
                                    .ok_or("reg-xor requires nonzero xor")?,
                            })
                        }
                        "flash-xor"
                            if r.core.is_none()
                                && r.reg.is_none()
                                && r.uart.is_none()
                                && r.channel.is_none()
                                && r.access.is_none()
                                && r.error.is_none()
                                && r.text.is_none()
                                && r.bytes.is_none() =>
                        {
                            Action::Fault(Fault::FlashXor {
                                addr: r.addr.ok_or("flash-xor requires addr")?,
                                xor: r
                                    .xor
                                    .and_then(|n| u8::try_from(n).ok())
                                    .filter(|n| *n != 0)
                                    .ok_or("flash-xor requires nonzero xor")?,
                            })
                        }
                        "sram-xor"
                            if r.core.is_none()
                                && r.reg.is_none()
                                && r.uart.is_none()
                                && r.channel.is_none()
                                && r.access.is_none()
                                && r.error.is_none()
                                && r.text.is_none()
                                && r.bytes.is_none() =>
                        {
                            Action::Fault(Fault::SramXor {
                                addr: r.addr.ok_or("sram-xor requires addr")?,
                                xor: r
                                    .xor
                                    .and_then(|n| u8::try_from(n).ok())
                                    .filter(|n| *n != 0)
                                    .ok_or("sram-xor requires nonzero xor")?,
                            })
                        }
                        "watchdog-reset"
                            if !fault_fields
                                && r.uart.is_none()
                                && r.text.is_none()
                                && r.bytes.is_none() =>
                        {
                            Action::Fault(Fault::WatchdogReset)
                        }
                        "uart-rx-error"
                            if r.core.is_none()
                                && r.reg.is_none()
                                && r.addr.is_none()
                                && r.xor.is_none()
                                && r.channel.is_none()
                                && r.access.is_none() =>
                        {
                            let error = match r.error.as_deref() {
                                Some("framing") => UartLineError::Framing,
                                Some("parity") => UartLineError::Parity,
                                Some("break") => UartLineError::Break,
                                Some("noise") => UartLineError::Noise,
                                _ => return Err("uart-rx-error requires valid error".into()),
                            };
                            let port = r.uart.ok_or("uart-rx-error requires uart")?;
                            let bytes =
                                if error == UartLineError::Break {
                                    if r.text.is_some() || r.bytes.is_some() {
                                        return Err("break forbids text and bytes".into());
                                    }
                                    Vec::new()
                                } else {
                                    match (r.text, r.bytes) {
                                        (Some(s), None) => s.into_bytes(),
                                        (None, Some(v)) => v,
                                        _ => return Err(
                                            "uart-rx-error requires exactly one of text or bytes"
                                                .into(),
                                        ),
                                    }
                                };
                            Action::Fault(Fault::UartRx { port, bytes, error })
                        }
                        "dma-bus-error"
                            if r.core.is_none()
                                && r.reg.is_none()
                                && r.addr.is_none()
                                && r.xor.is_none()
                                && r.error.is_none()
                                && r.uart.is_none()
                                && r.text.is_none()
                                && r.bytes.is_none() =>
                        {
                            let channel = r.channel.ok_or("dma-bus-error requires channel")?;
                            let kind = match r.access.as_deref() {
                                Some("read") => DmaBusErrorKind::Read,
                                Some("write") => DmaBusErrorKind::Write,
                                _ => {
                                    return Err(
                                        "dma-bus-error requires access read or write".into()
                                    );
                                }
                            };
                            Action::Fault(Fault::DmaBusError { channel, kind })
                        }
                        _ => return Err(format!("unknown fault {kind}")),
                    }
                } else if let Some(pin) = r.gpio {
                    let level = match r.level.ok_or("gpio requires level")? {
                        RawLevel::Word(s) => match s.as_str() {
                            "high" => Level::High,
                            "low" => Level::Low,
                            "release" => Level::Release,
                            _ => return Err("invalid GPIO level".into()),
                        },
                        RawLevel::Number(1) => Level::High,
                        RawLevel::Number(0) => Level::Low,
                        _ => return Err("invalid GPIO level".into()),
                    };
                    if r.pressed.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("unexpected fields for gpio".into());
                    }
                    Action::Gpio {
                        pin: match pin {
                            RawPin::Number(n) => PinRef::Number(n),
                            RawPin::Name(s) => PinRef::Name(s),
                        },
                        level,
                    }
                } else if let Some(name) = r.button {
                    if r.level.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("unexpected fields for button".into());
                    }
                    Action::Button {
                        name,
                        pressed: r.pressed.unwrap_or(true),
                    }
                } else if let Some(port) = r.uart {
                    if r.level.is_some() || r.pressed.is_some() || r.volts.is_some() {
                        return Err("unexpected fields for uart".into());
                    }
                    let bytes = match (r.text, r.bytes) {
                        (Some(s), None) => s.into_bytes(),
                        (None, Some(v)) => v,
                        _ => return Err("uart requires exactly one of text or bytes".into()),
                    };
                    if r.baud == Some(0) {
                        return Err("baud must be nonzero".into());
                    }
                    Action::Uart {
                        port,
                        bytes,
                        baud: r.baud,
                    }
                } else if let Some(c) = r.temperature {
                    if !c.is_finite()
                        || r.volts.is_some()
                        || r.level.is_some()
                        || r.pressed.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                    {
                        return Err("invalid temperature event".into());
                    }
                    Action::Temperature(c)
                } else if let Some(channel) = r.adc {
                    if r.level.is_some()
                        || r.pressed.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                    {
                        return Err("unexpected fields for adc".into());
                    }
                    let volts = r.volts.ok_or("adc requires volts")?;
                    if !volts.is_finite() {
                        return Err("volts must be finite".into());
                    }
                    match channel {
                        RawPin::Number(channel) => Action::Adc { channel, volts },
                        RawPin::Name(name) => Action::Supply { name, volts },
                    }
                } else {
                    if r.reset != Some(true)
                        || r.level.is_some()
                        || r.pressed.is_some()
                        || r.text.is_some()
                        || r.bytes.is_some()
                        || r.baud.is_some()
                        || r.volts.is_some()
                    {
                        return Err("reset must be true and have no other fields".into());
                    }
                    Action::Reset
                };
                Ok(InputEvent { at, action })
            };
            events.push(parse().map_err(|e| format!("event {}: {e}", i + 1))?)
        }
        Ok(Self { version: 1, events })
    }
    fn to_raw(&self) -> Result<RawScript, String> {
        if self.version != 1 {
            return Err("input script version must be 1".into());
        }
        let events = self
            .events
            .iter()
            .map(|ev| {
                let mut r = RawEvent {
                    tick: None,
                    t: None,
                    gpio: None,
                    level: None,
                    button: None,
                    pressed: None,
                    ethernet: None,
                    can: None,
                    usb: None,
                    transfer: None,
                    event: None,
                    dtr: None,
                    uart: None,
                    text: None,
                    bytes: None,
                    baud: None,
                    spi: None,
                    i2c: None,
                    adc: None,
                    temperature: None,
                    volts: None,
                    reset: None,
                    fault: None,
                    error: None,
                    channel: None,
                    access: None,
                    core: None,
                    reg: None,
                    addr: None,
                    xor: None,
                };
                match ev.at {
                    At::Tick(n) => r.tick = Some(n),
                    At::Fs(n) => r.t = Some(format!("{n}fs")),
                }
                match &ev.action {
                    Action::Usb(input) => {
                        r.usb = Some(
                            match input {
                                UsbInput::Peer { spec, bytes } => {
                                    r.text = Some(spec.clone());
                                    if !bytes.is_empty() {
                                        r.bytes = Some(bytes.clone())
                                    }
                                    "peer"
                                }
                                UsbInput::Event(e) => {
                                    r.event = Some(*e);
                                    "event"
                                }
                                UsbInput::Transfer(t) => {
                                    r.transfer = Some(t.clone());
                                    "transfer"
                                }
                                UsbInput::Expect(b) => {
                                    r.bytes = Some(b.clone());
                                    "expect"
                                }
                                UsbInput::Cable(true) => "plug",
                                UsbInput::Cable(false) => "unplug",
                                UsbInput::Dtr(v) => {
                                    r.dtr = Some(*v);
                                    "dtr"
                                }
                                UsbInput::Serial(b) => {
                                    r.bytes = Some(b.clone());
                                    "serial"
                                }
                            }
                            .into(),
                        )
                    }
                    Action::Ethernet(input) => {
                        r.ethernet = Some(
                            match input {
                                EthernetInput::Cable(true) => "plug",
                                EthernetInput::Cable(false) => "unplug",
                                EthernetInput::Frame(data) => {
                                    r.bytes = Some(data.clone());
                                    "frame"
                                }
                            }
                            .into(),
                        )
                    }
                    Action::Gpio { pin, level } => {
                        r.gpio = Some(match pin {
                            PinRef::Number(n) => RawPin::Number(*n),
                            PinRef::Name(s) => RawPin::Name(s.clone()),
                        });
                        r.level = Some(RawLevel::Word(
                            match level {
                                Level::High => "high",
                                Level::Low => "low",
                                Level::Release => "release",
                            }
                            .into(),
                        ))
                    }
                    Action::Button { name, pressed } => {
                        r.button = Some(name.clone());
                        r.pressed = Some(*pressed)
                    }
                    Action::Uart { port, bytes, baud } => {
                        r.uart = Some(*port);
                        r.baud = *baud;
                        if let Ok(s) = std::str::from_utf8(bytes) {
                            if s.chars()
                                .all(|c| !c.is_control() || c == '\n' || c == '\r' || c == '\t')
                            {
                                r.text = Some(s.into())
                            } else {
                                r.bytes = Some(bytes.clone())
                            }
                        } else {
                            r.bytes = Some(bytes.clone())
                        }
                    }
                    Action::Temperature(c) => r.temperature = Some(*c),
                    Action::Adc { channel, volts } => {
                        r.adc = Some(RawPin::Number(*channel));
                        r.volts = Some(*volts)
                    }
                    Action::Supply { name, volts } => {
                        r.adc = Some(RawPin::Name(name.clone()));
                        r.volts = Some(*volts)
                    }
                    Action::Can(x) => r.can = Some(x.clone()),
                    Action::Spi(x) => r.spi = Some(x.clone()),
                    Action::I2c(x) => r.i2c = Some(x.clone()),
                    Action::Reset => r.reset = Some(true),
                    Action::Fault(fault) => match fault {
                        Fault::RegXor { core, reg, xor } => {
                            if *xor == 0 {
                                return Err("reg-xor requires nonzero xor".into());
                            }
                            r.fault = Some(fault.kind_name().into());
                            r.core = Some(*core);
                            r.reg = Some(reg.clone());
                            r.xor = Some(*xor);
                        }
                        Fault::FlashXor { addr, xor } => {
                            if *xor == 0 {
                                return Err("flash-xor requires nonzero xor".into());
                            }
                            r.fault = Some(fault.kind_name().into());
                            r.addr = Some(*addr);
                            r.xor = Some(u32::from(*xor));
                        }
                        Fault::SramXor { addr, xor } => {
                            if *xor == 0 {
                                return Err("sram-xor requires nonzero xor".into());
                            }
                            r.fault = Some(fault.kind_name().into());
                            r.addr = Some(*addr);
                            r.xor = Some(u32::from(*xor));
                        }
                        Fault::WatchdogReset => r.fault = Some(fault.kind_name().into()),
                        Fault::DmaBusError { channel, kind } => {
                            r.fault = Some(fault.kind_name().into());
                            r.channel = Some(*channel);
                            r.access = Some(
                                match kind {
                                    DmaBusErrorKind::Read => "read",
                                    DmaBusErrorKind::Write => "write",
                                }
                                .into(),
                            );
                        }
                        Fault::UartRx { port, bytes, error } => {
                            r.fault = Some(fault.kind_name().into());
                            r.uart = Some(*port);
                            r.error = Some(
                                match error {
                                    UartLineError::Framing => "framing",
                                    UartLineError::Parity => "parity",
                                    UartLineError::Break => "break",
                                    UartLineError::Noise => "noise",
                                }
                                .into(),
                            );
                            if *error == UartLineError::Break {
                                if !bytes.is_empty() {
                                    return Err("break forbids bytes".into());
                                }
                            } else {
                                r.bytes = Some(bytes.clone());
                            }
                        }
                    },
                }
                Ok(r)
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(RawScript { version: 1, events })
    }
    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string_pretty(&self.to_raw()?).map_err(|e| e.to_string())
    }
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.to_raw()?).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::{Fault, UartLineError};
    #[test]
    fn uart_error_script_round_trips_and_break_is_one_frame() {
        for (source, expected) in [
            (
                "version=1\n[[event]]\ntick=4\nfault='uart-rx-error'\nuart=0\nerror='framing'\nbytes=[65,66]\n",
                Fault::UartRx {
                    port: 0,
                    bytes: vec![65, 66],
                    error: UartLineError::Framing,
                },
            ),
            (
                "version=1\n[[event]]\ntick=4\nfault='uart-rx-error'\nuart=0\nerror='break'\n",
                Fault::UartRx {
                    port: 0,
                    bytes: vec![],
                    error: UartLineError::Break,
                },
            ),
        ] {
            let script = InputScript::from_toml(source).unwrap();
            assert_eq!(script.events[0].action, Action::Fault(expected));
            assert_eq!(
                InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
                script
            );
            assert_eq!(
                InputScript::from_json(&script.to_json().unwrap()).unwrap(),
                script
            );
        }
        assert!(InputScript::from_toml("version=1\n[[event]]\ntick=4\nfault='uart-rx-error'\nuart=0\nerror='break'\nbytes=[0]\n").is_err());
    }
    use proptest::prelude::*;
    #[test]
    fn i2c_script_roundtrip() {
        let input = r#"version=1
[[event]]
tick=123
i2c={bus=1,address=23,write=[1,2],read=3,restart=true,hz=333333}
[[event]]
tick=124
spi={bus=0,words=[255,512],hz=500000}
"#;
        let script = InputScript::from_toml(input).unwrap();
        assert_eq!(
            InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
            script
        );
        assert!(InputScript::from_toml(&input.replace("333333", "0")).is_err());
        assert!(InputScript::from_toml(&input.replace("23,", "128,")).is_err());
    }
    #[test]
    fn parse_actions_and_reject_ambiguous() {
        let s = "version = 1\n[[event]]\nt = '1ms'\ngpio = 'GP3'\nlevel = 'high'\n[[event]]\ntick = 5\nuart = 0\ntext = 'hi'\n";
        let script = InputScript::from_toml(s).unwrap();
        assert_eq!(script.events.len(), 2);
        assert!(
            InputScript::from_toml("version=1\n[[event]]\ntick=1\nt='1ms'\nreset=true").is_err()
        );
        assert_eq!(
            InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
            script
        );
    }
    #[test]
    fn sram_fault_round_trips_and_rejects_invalid_fields() {
        let source = "version=1\n[[event]]\ntick=3\nfault='sram-xor'\naddr=0x20000100\nxor=1\n";
        let script = InputScript::from_toml(source).unwrap();
        assert_eq!(
            script.events[0].action,
            Action::Fault(Fault::SramXor {
                addr: 0x2000_0100,
                xor: 1
            })
        );
        assert_eq!(
            InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
            script
        );
        assert_eq!(
            InputScript::from_json(&script.to_json().unwrap()).unwrap(),
            script
        );
        for fields in [
            "xor=0",
            "xor=1",
            "addr=536871168\nxor=1\nreset=true",
            "addr=536871168\nxor=1\nlevel='high'",
        ] {
            let input = format!("version=1\n[[event]]\ntick=3\nfault='sram-xor'\n{fields}\n");
            assert!(InputScript::from_toml(&input).is_err(), "{input}");
        }
        let invalid = InputScript {
            version: 1,
            events: vec![InputEvent {
                at: At::Tick(0),
                action: Action::Fault(Fault::SramXor {
                    addr: 0x2000_0000,
                    xor: 0,
                }),
            }],
        };
        assert!(invalid.to_toml().is_err());
    }
    #[test]
    fn watchdog_fault_round_trips_without_extra_fields() {
        let source = "version=1\n[[event]]\ntick=3\nfault='watchdog-reset'\n";
        let script = InputScript::from_toml(source).unwrap();
        assert_eq!(script.events[0].action, Action::Fault(Fault::WatchdogReset));
        assert_eq!(
            InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
            script
        );
        assert!(
            InputScript::from_toml(
                "version=1\n[[event]]\ntick=3\nfault='watchdog-reset'\naddr=1\n"
            )
            .is_err()
        );
    }
    #[test]
    fn adc_export_floats_parse_to_exact_millivolts() {
        for (volts, mv) in [
            ("0.0", 0),
            ("0.001", 1),
            ("1.65", 1650),
            ("3.0", 3000),
            ("3.3", 3300),
            ("5.0", 5000),
        ] {
            let script = InputScript::from_toml(&format!(
                "version = 1\n[[event]]\ntick = 0\nadc = 0\nvolts = {volts}\n"
            ))
            .unwrap();
            let Action::Adc { volts, .. } = &script.events[0].action else {
                panic!("expected ADC");
            };
            assert_eq!((volts * 1000.0 + 0.5) as u32, mv);
        }
    }

    proptest! { #[test] fn gpio_round_trip(tick in any::<u64>(),pin in any::<u8>(),high in any::<bool>()) {
        let s=InputScript{version:1,events:vec![InputEvent{at:At::Tick(tick),action:Action::Gpio{pin:PinRef::Number(pin),level:if high {Level::High}else{Level::Low}}}]};
        prop_assert_eq!(InputScript::from_toml(&s.to_toml().unwrap()).unwrap(),s);
    }}
}
#[cfg(test)]
mod all_action_properties {
    use super::*;
    use proptest::prelude::*;
    fn action() -> impl Strategy<Value = Action> {
        prop_oneof![
            (any::<u8>(), 0u8..3).prop_map(|(pin, level)| Action::Gpio {
                pin: PinRef::Number(pin),
                level: match level {
                    0 => Level::Low,
                    1 => Level::High,
                    _ => Level::Release,
                }
            }),
            ("[A-Z][A-Z0-9]{0,8}", any::<bool>())
                .prop_map(|(name, pressed)| Action::Button { name, pressed }),
            (
                0u8..4,
                proptest::collection::vec(any::<u8>(), 0..16),
                prop_oneof![Just(None), (1u32..1_000_000).prop_map(Some)]
            )
                .prop_map(|(port, bytes, baud)| Action::Uart { port, bytes, baud }),
            (0u8..16, -10.0f64..10.0).prop_map(|(channel, volts)| Action::Adc { channel, volts }),
            any::<bool>().prop_map(|v| Action::Ethernet(EthernetInput::Cable(v))),
            prop::collection::vec(any::<u8>(), 14..=1518)
                .prop_map(|v| Action::Ethernet(EthernetInput::Frame(v))),
            (-160i32..=340).prop_map(|v| Action::Temperature(f64::from(v) / 4.)),
            Just(Action::Reset),
            Just(Action::Fault(Fault::WatchdogReset)),
            (any::<u64>(), 1u8..=255)
                .prop_map(|(addr, xor)| Action::Fault(Fault::SramXor { addr, xor })),
            (
                0u8..4,
                proptest::collection::vec(any::<u8>(), 1..16),
                0u8..3
            )
                .prop_map(|(port, bytes, kind)| Action::Fault(Fault::UartRx {
                    port,
                    bytes,
                    error: match kind {
                        0 => UartLineError::Framing,
                        1 => UartLineError::Parity,
                        _ => UartLineError::Noise,
                    }
                })),
            (0u8..4).prop_map(|port| Action::Fault(Fault::UartRx {
                port,
                bytes: vec![],
                error: UartLineError::Break
            })),
        ]
    }
    proptest! { #[test] fn every_action_round_trips(
        at in prop_oneof![any::<u64>().prop_map(At::Tick), any::<u64>().prop_map(|n| At::Fs(u128::from(n)))],
        action in action(),
    ) {
        let script = InputScript { version: 1, events: vec![InputEvent { at, action }] };
        let toml = script.to_toml().unwrap();
        prop_assert_eq!(InputScript::from_toml(&toml).unwrap(), script.clone());
        prop_assert_eq!(InputScript::from_json(&script.to_json().unwrap()).unwrap(), script);
    }}
}

#[test]
fn ethernet_fields() {
    for fields in [
        "plug'\ntext='x'",
        "plug'\nbytes=[]",
        "frame'",
        "frame'\nbytes=[1]",
        "unplug'\nbaud=1",
        "other'",
    ] {
        assert!(
            InputScript::from_toml(&format!("version=1\n[[event]]\ntick=1\nethernet='{fields}"))
                .is_err()
        );
    }
}

#[test]
fn usb_json_lines() {
    let script = InputScript::from_jsonl(
        r#"{"tick":0,"usb":"plug"}
{"tick":0,"usb":"dtr","dtr":true}
{"tick":1,"usb":"serial","text":"abc"}
{"tick":2,"usb":"serial","bytes":[0,255]}
{"tick":3,"usb":"transfer","transfer":{"out":{"endpoint":1,"size":64,"data":[42]}}}
{"tick":4,"usb":"expect","bytes":[]}
{"tick":5,"usb":"event","event":"suspend"}
{"tick":6,"usb":"unplug"}
{"tick":7,"usb":"peer","text":"hub:keyboard,storage"}
{"tick":8,"usb":"peer","text":"input:1","bytes":[0,0,4,0,0,0,0,0]}"#,
    )
    .unwrap();
    assert_eq!(
        script.events[2].action,
        Action::Usb(UsbInput::Serial(b"abc".to_vec()))
    );
    assert_eq!(
        InputScript::from_jsonl(&script.to_jsonl().unwrap())
            .unwrap()
            .events,
        script.events
    );
    for fields in [
        r#""usb":"plug","dtr":false"#,
        r#""usb":"dtr""#,
        r#""usb":"serial","bytes":[],"text":"x""#,
        r#""ethernet":"plug","dtr":true"#,
    ] {
        assert!(InputScript::from_jsonl(&format!(r#"{{"tick":0,{fields}}}"#)).is_err());
    }
}
