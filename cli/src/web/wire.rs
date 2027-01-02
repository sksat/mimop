use super::*;
use crate::run::RunArgs;
use axum::extract::ws::Message;
use mimop::board::{LedStates, MmioPolicy};
use mimop::components::component::ComponentSpec;

pub fn capabilities(editable: bool) -> Value {
    json!({"input":true,"speed":true,"firmware":editable,"wiring":editable,"boot":editable,"scenarios":false,"saveState":editable})
}
pub const LIMIT: usize = 16384;
pub const TAIL: usize = 32768;
/// The first RTT stream. The UART ports come before it.
pub const RTT: usize = mimop::record::session::UART_PORTS;
pub const IMAGE: usize = RTT + 2;
pub const USB: usize = IMAGE + 1;
pub const STREAMS: usize = USB + 1;

pub fn usb_command(v: &Value) -> Result<UsbInput, String> {
    match v["type"].as_str() {
        Some("usb_peer") => Ok(UsbInput::Peer {
            spec: v["spec"].as_str().ok_or("missing USB peer spec")?.into(),
            bytes: serde_json::from_value(v["bytes"].clone())
                .map_err(|_| "invalid USB peer data")?,
        }),
        Some("usb_cable") => Ok(UsbInput::Cable(
            v["plugged"].as_bool().ok_or("missing plugged")?,
        )),
        Some("usb_dtr") => Ok(UsbInput::Dtr(v["high"].as_bool().ok_or("missing high")?)),
        Some("usb_serial") => {
            let bytes: Vec<u8> =
                serde_json::from_value(v["data"].clone()).map_err(|_| "invalid USB bytes")?;
            if !(1..=4096).contains(&bytes.len()) {
                return Err("USB requires 1 to 4096 bytes".into());
            }
            Ok(UsbInput::Serial(bytes))
        }
        _ => Err("invalid USB command".into()),
    }
}

pub fn parse(text: &str) -> Result<Value, String> {
    if text.len() > LIMIT {
        return Err("message too large".into());
    }
    let (mut depth, mut string, mut escape) = (0i32, false, false);
    for c in text.bytes() {
        if escape {
            escape = false;
            continue;
        }
        match c {
            b'\\' if string => escape = true,
            b'"' => string = !string,
            b'[' | b'{' if !string => {
                depth += 1;
                if depth > 6 {
                    return Err("JSON too deep".into());
                }
            }
            b']' | b'}' if !string => depth -= 1,
            _ => {}
        }
    }
    serde_json::from_str(text).map_err(|_| "invalid JSON".into())
}
pub fn auth(secret: &str, text: &str) -> bool {
    let Ok(v) = parse(text) else { return false };
    let Some(token) = v["token"].as_str() else {
        return false;
    };
    if v["type"] != "hello" || token.len() != secret.len() {
        return false;
    }
    let mut diff = 0;
    for (a, b) in secret.bytes().zip(token.bytes()) {
        diff = std::hint::black_box(diff | (a ^ b));
    }
    diff == 0
}
pub fn action(v: &Value, b: &dyn CliBoard) -> Result<Action, String> {
    let caps = b.input_capabilities();
    let byte = |k: &str| {
        v[k].as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or("invalid input")
    };
    match v["kind"].as_str() {
        Some("gpio") => {
            let p = byte("pin")?;
            if caps.can_drive(p) {
                return Ok(Action::Gpio {
                    pin: PinRef::Number(p),
                    level: match v["level"].as_str() {
                        Some("high") => Level::High,
                        Some("low") => Level::Low,
                        Some("release") => Level::Release,
                        _ => return Err("invalid level".into()),
                    },
                });
            }
        }
        Some("button") => {
            let name = v["name"].as_str().ok_or("missing button")?.to_owned();
            if caps.buttons.contains(&name) {
                return Ok(Action::Button {
                    name,
                    pressed: v["pressed"].as_bool().ok_or("missing pressed")?,
                });
            }
        }
        Some("spi") => {
            return serde_json::from_value(v["transfer"].clone())
                .map(Action::Spi)
                .map_err(|e| e.to_string());
        }
        Some("i2c") => {
            return serde_json::from_value(v["transfer"].clone())
                .map(Action::I2c)
                .map_err(|e| e.to_string());
        }
        Some("adc") => {
            let channel = byte("channel")?;
            if channel < 32 && caps.adc_channels & (1 << channel) != 0 {
                let mv = v["millivolts"]
                    .as_u64()
                    .filter(|n| *n <= 5000)
                    .ok_or("invalid voltage")?;
                return Ok(Action::Adc {
                    channel,
                    volts: mv as f64 / 1000.,
                });
            }
        }
        Some("reset") if caps.reset => return Ok(Action::Reset),
        _ => {}
    }
    Err("unsupported board input".into())
}

#[derive(Default)]
pub struct Cursor {
    offsets: Vec<usize>,
    lost: u32,
    pub sequence: u32,
    pub frame: Option<(u64, bool, bool)>,
}
pub struct Cut<'a> {
    pub snapshot: bool,
    pub truncated: Vec<bool>,
    pub data: Vec<&'a [u8]>,
}
impl Cursor {
    pub fn new(lost: u32) -> Self {
        Self {
            lost,
            ..Self::default()
        }
    }
    pub fn reset(&mut self) {
        self.offsets.clear()
    }
    /// The run dropped the beginning of a stream. Only a client that had not
    /// read this far needs a new snapshot.
    pub fn pruned(&mut self, stream: usize, dropped: usize) {
        self.lost |= 1 << stream;
        match self.offsets.get_mut(stream) {
            Some(at) if *at >= dropped => *at -= dropped,
            _ => self.reset(),
        }
    }
    pub fn cut<'a>(&mut self, streams: &[&'a [u8]], force: bool) -> Cut<'a> {
        let snapshot = force
            || self.offsets.len() != streams.len()
            || streams
                .iter()
                .zip(&self.offsets)
                .any(|(s, &i)| i > s.len() || s.len() - i > TAIL);
        self.offsets.resize(streams.len(), 0);
        let mut truncated = vec![];
        let data = streams
            .iter()
            .zip(&mut self.offsets)
            .enumerate()
            .map(|(n, (&s, i))| {
                let start = if snapshot {
                    s.len().saturating_sub(TAIL)
                } else {
                    *i
                };
                *i = s.len();
                truncated.push(start != 0 || self.lost >> n & 1 != 0);
                &s[start..]
            })
            .collect();
        Cut {
            snapshot,
            truncated,
            data,
        }
    }
}
pub type Packet = Vec<Message>;
pub fn binary(kind: u8, epoch: u32, seq: u32, data: &[u8]) -> Message {
    let mut out = vec![kind];
    out.extend(epoch.to_le_bytes());
    out.extend(seq.to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    Message::Binary(out.into())
}
pub fn metadata(
    b: &dyn CliBoard,
    id: &str,
    name: &str,
    firmware: Option<&str>,
    args: &RunArgs,
) -> Value {
    let components: Vec<_> = args.component.iter().map(ToString::to_string).collect();
    let mut control_pins = json!({});
    for component in &args.component {
        if let ComponentSpec::Led(c) | ComponentSpec::Button(c) | ComponentSpec::Joystick(c) =
            component
        {
            for (_, label) in &c.pins {
                if let Some(pin) = b.pin_by_name(label) {
                    control_pins[label] = json!(pin);
                }
            }
        }
    }
    let project = args.project_view.as_ref().map(|(name, at)| {
        let at: serde_json::Map<_, _> = at
            .iter()
            .map(|(key, p)| (key.clone(), json!({"x":p.x,"y":p.y})))
            .collect();
        json!({"name":name,"at":at})
    });
    let mut rom = Value::Null;
    if let Some(soc) = b.as_rp2040()
        && let mimop_rp2040::bootrom::BootMode::RomFlash(r) = soc.boot_mode()
    {
        let stepping = match r.version() {
            1 => "B0",
            2 => "B1",
            _ => "B2",
        };
        rom = json!({"soc":"rp2040","version":r.version(),"sha256":r.sha256_hex(),"known":r.identify().map(|k|k.name),"stepping":stepping});
    }
    if let Some(soc) = b.as_rp2350()
        && let mimop_rp2350::bootrom::BootMode::RomFlash(r) = soc.boot_mode()
    {
        let stepping = match r.version() {
            2 => "A2",
            3 => "A3",
            _ => "A4",
        };
        rom = json!({"soc":"rp2350","version":r.version(),"sha256":r.sha256_hex(),"known":r.identify().map(|k|k.name),"stepping":stepping});
    }
    let mut live = if rom.is_null() {
        json!({"mode":"direct"})
    } else {
        rom.clone()
    };
    if !rom.is_null() {
        live["mode"] = json!("rom-flash")
    }
    live["components"] = json!(components);
    json!({
    "sessionId":id, "firmware":firmware, "loaded":true,
    "board":if crate::cli::registered(name).is_some(){name}else{name.trim_start_matches("rp-")}, "rtt":args.rtt, "project":project,
    "config":{"components":components,"controlPins":control_pins,"bootRom":rom}, "live":live
    })
}
pub fn state(
    b: &dyn CliBoard,
    meta: &Value,
    paused: bool,
    target: Speed,
    speed: f64,
    end: Option<&str>,
) -> Value {
    let mut v = meta.clone();
    let g = b.gpio_output_state();
    let d = b.external_gpio_drive();
    let mut driven = json!({});
    let mut analog = json!({});
    let upper = b.external_gpio_upper();
    for i in 0..128 {
        let d = if i < 64 { d } else { upper };
        if d.drive & (1 << (i % 64)) != 0 {
            driven[i.to_string()] = json!(if d.level & (1 << (i % 64)) != 0 {
                "high"
            } else {
                "low"
            })
        }
    }
    let c = b.input_capabilities();
    for i in 0..32 {
        if c.adc_channels & (1 << i) != 0
            && let Some(mv) = b.host_adc_millivolts(i)
        {
            analog[i.to_string()] = json!(mv)
        }
    }
    let mmio = if b.mmio_policy() == Some(MmioPolicy::Lenient) {
        "lenient"
    } else {
        "strict"
    };
    v["config"]["mmio"] = json!(mmio);
    v["live"]["mmio"] = json!(mmio);
    v["epoch"] = json!(1);
    v["capabilities"] = capabilities(false);
    v["driven"] = driven;
    v["analog"] = analog;
    v["ethernet"] = json!(false);
    v["inputs"] = json!({"gpioDriveUpper":[c.gpio_drive_upper as u32,c.gpio_drive_upper>>32],"gpioDriveLo":c.gpio_drive_mask as u32,"gpioDriveHi":c.gpio_drive_mask>>32,"buttons":c.buttons,"adcChannels":c.adc_channels,"uartPorts":c.paced_uart_ports,"ethernet":false,"usb":c.usb,"reset":c.reset,"pinFunctions":crate::web_json::pin_functions(b)});
    v["resetAvailable"] = json!(c.reset);
    v["componentStatus"] = json!(
        b.bus_components()
            .iter()
            .filter_map(|d| serde_json::from_str::<Value>(&d.to_json()).ok())
            .collect::<Vec<_>>()
    );
    v["supported"] = json!(b.bus_component_support());
    v["gpio"] = json!({"pinCount":g.pin_count,"outputLo":g.output as u32,"outputHi":g.output>>32,"outputEnableLo":g.output_enable as u32,"outputEnableHi":g.output_enable>>32});
    if let Some(high) = b.gpio_upper_state() {
        v["gpio"]["pinCount"] = json!(64 + high.pin_count);
        v["gpio"]["upper"] = json!([high.output as u32, high.output >> 32]);
        v["gpio"]["upperEnable"] = json!([high.output_enable as u32, high.output_enable >> 32]);
    }
    if let Some(frame) = b.strip_frame() {
        v["gpio"]["ws2812"] = json!(frame.rgb888);
    }
    if let Some(frame) = b.board_pixels() {
        v["gpio"]["pixels"] = json!(frame.rgb888);
    }
    let functions = crate::web_json::selected_pin_functions(b);
    if !functions.is_empty() {
        v["gpio"]["functions"] = json!(functions);
    }
    if meta["config"]["components"]
        .as_array()
        .is_some_and(|specs| {
            specs
                .iter()
                .any(|spec| spec.as_str().is_some_and(|s| s.starts_with("led,")))
        })
        && let Some(pads) = b.gpio_pad_levels()
    {
        v["gpio"]["padLo"] = json!(pads as u32);
        v["gpio"]["padHi"] = json!(pads >> 32);
        let high = b.gpio_upper_levels();
        v["gpio"]["padUpper"] = json!([high as u32, high >> 32]);
    }
    match b.led_states() {
        LedStates::Single { on } => v["ledOn"] = json!(on),
        LedStates::Rgb { red, green, blue } => v["ledRgb"] = json!({"r":red,"g":green,"b":blue}),
        LedStates::Independent(a) => v["ledMask"] = json!(mask(&a)),
        LedStates::Quad(a) => v["ledMask"] = json!(mask(&a)),
        LedStates::None => {}
    }
    v["tick"] = json!(b.current_tick().0);
    v["sysClkHz"] = json!(b.sys_clk_hz());
    v["running"] = json!(!paused && end.is_none());
    v["halted"] = json!(b.is_halted());
    v["haltReason"] = json!(b.halt_reason());
    v["speed"] = json!(speed);
    v["targetSpeed"] = match target {
        Speed::Max => json!("unlimited"),
        Speed::Factor(f) => json!(f),
    };
    v["end"] = json!(end);
    v
}
fn mask(leds: &[bool]) -> u8 {
    leds.iter().rev().fold(0, |m, on| m * 2 + u8::from(*on))
}
pub fn packet(
    cursor: &mut Cursor,
    mut state: Value,
    b: &dyn CliBoard,
    streams: &[&[u8]],
    control: bool,
) -> Packet {
    let cut = cursor.cut(streams, false);
    cursor.sequence += 1;
    let seq = cursor.sequence;
    let mut out = vec![];
    for (i, data) in cut.data.iter().enumerate() {
        if !data.is_empty() {
            out.push(binary(i as u8, 1, seq, data))
        }
    }
    if let Some(f) = b.framebuffer() {
        let stamp = (f.frame_counter, f.display_on, f.backlight);
        if cut.snapshot || cursor.frame != Some(stamp) {
            cursor.frame = Some(stamp);
            let mut rgba = Vec::with_capacity(f.rgb888.len() / 3 * 4);
            for rgb in f.rgb888.as_chunks::<3>().0 {
                rgba.extend_from_slice(if f.display_on && f.backlight {
                    rgb
                } else {
                    &[0; 3]
                });
                rgba.push(255);
            }
            state["display"] = json!({"width":f.width,"height":f.height,"flags":f.display_on as u8|((f.backlight as u8)<<1)});
            out.push(binary(IMAGE as u8, 1, seq, &rgba));
        }
    }
    if cut.snapshot
        && let Some(name) = state["board"].as_str()
        && let Some(factory) = crate::cli::web_board(name)
    {
        let view = json!(crate::cli::board_view(name));
        state["inventory"] = super::native::inventory::inventory(b, factory.web_profile());
        state["view"] = view;
    }
    state["type"] = json!(if cut.snapshot {
        "connect_snapshot"
    } else {
        "state"
    });
    state["role"] = json!(if control { "control" } else { "observe" });
    state["sequence"] = json!(seq);
    state["truncated"] = json!(cut.truncated);
    out.push(Message::text(state.to_string()));
    out
}

pub fn denied() -> Message {
    Message::text(r#"{"type":"denied"}"#)
}
pub fn ack(command: &Value, result: Result<Value, String>) -> Message {
    let mut v = match result {
        Ok(result) => json!({"type":"ack","result":result}),
        Err(message) => json!({"type":"reject","message":message}),
    };
    v["id"] = command["id"].clone();
    Message::text(v.to_string())
}
impl Hub {
    pub(super) fn command(
        &mut self,
        id: u64,
        v: &Value,
        s: &mut Session,
        b: &mut dyn CliBoard,
    ) -> Result<Value, String> {
        let peer = self.peers.get_mut(&id).ok_or("disconnected")?;
        let kind = v["type"].as_str().ok_or("missing command")?;
        if kind == "resync" {
            peer.cursor.reset();
            return Ok(Value::Null);
        }
        if v["epoch"] != 1 {
            return Err("stale generation".into());
        }
        if kind == "take_control" && self.owner != Some(id) {
            self.release(s, b)?;
            self.owner = Some(id);
            for peer in self.peers.values_mut() {
                peer.cursor.reset()
            }
        }
        if self.owner != Some(id) {
            return Err("observe only".into());
        }
        match kind {
            "take_control" => {}
            "run" => self.paused = false,
            "pause" => self.paused = true,
            "step" => {
                self.paused = true;
                self.step = true
            }
            "set_speed" => {
                self.speed = Some(if v["target"] == "unlimited" {
                    Speed::Max
                } else {
                    Speed::Factor(
                        v["target"]
                            .as_f64()
                            .filter(|f| *f >= 0.001 && *f <= 1000.)
                            .ok_or("invalid speed")?,
                    )
                })
            }
            "take_spi_result" => return Ok(json!(b.take_spi_result())),
            "take_i2c_result" => return Ok(json!(b.take_i2c_result())),
            "board_input" | "reset" => {
                let a = if kind == "reset" {
                    action(&json!({"kind":"reset"}), b)?
                } else {
                    action(&v["action"], b)?
                };
                s.push_host_input(b, a.clone())?;
                match a {
                    Action::Button { name, pressed } => {
                        let key = format!("button:{name}");
                        if pressed {
                            self.held.insert(
                                key,
                                Action::Button {
                                    name,
                                    pressed: false,
                                },
                            );
                        } else {
                            self.held.remove(&key);
                        }
                    }
                    Action::Gpio {
                        pin: PinRef::Number(n),
                        level,
                    } => {
                        let key = n.to_string();
                        if level == Level::Release {
                            self.held.remove(&key);
                        } else {
                            self.held.insert(
                                key,
                                Action::Gpio {
                                    pin: PinRef::Number(n),
                                    level: Level::Release,
                                },
                            );
                        }
                    }
                    _ => {}
                }
            }
            "usb_peer" | "usb_cable" | "usb_dtr" | "usb_serial" => {
                let input = usb_command(v)?;
                let total = if let UsbInput::Serial(bytes) = &input {
                    if s.usb_pending() {
                        return Err("USB busy, accepted 0 bytes".into());
                    }
                    bytes.len()
                } else {
                    0
                };
                let before = s.applied_log().entries.len();
                s.push_host_input(b, Action::Usb(input.clone()))?;
                if let UsbInput::Dtr(high) = input {
                    if high {
                        self.held
                            .insert("usb_dtr".into(), Action::Usb(UsbInput::Dtr(false)));
                    } else {
                        self.held.remove("usb_dtr");
                    }
                }
                if total > 0 {
                    let accepted = s.applied_log().entries[before..]
                        .last()
                        .filter(|e| matches!(e.action, Action::Usb(UsbInput::Serial(_))))
                        .map_or(0, |e| e.delivered.len());
                    return Ok(
                        json!({"accepted":accepted,"total":total,"queued":accepted<total,"tick":b.current_tick().0}),
                    );
                }
            }
            "push_uart_rx" => {
                let port = v["port"]
                    .as_u64()
                    .filter(|p| *p < 8)
                    .ok_or("invalid port")? as u8;
                if b.input_capabilities().paced_uart_ports & (1 << port) == 0 {
                    return Err("unsupported UART".into());
                }
                if s.uart_input_pending(port, HOST_SOURCE) {
                    return Err("UART busy, accepted 0 bytes".into());
                }
                let bytes: Vec<u8> =
                    serde_json::from_value(v["data"].clone()).map_err(|_| "invalid UART bytes")?;
                let total = bytes.len();
                if total == 0 || total > 4096 {
                    return Err("UART requires 1 to 4096 bytes".into());
                }
                s.push_host_input(
                    b,
                    Action::Uart {
                        port,
                        bytes,
                        baud: None,
                    },
                )?;
                let e = s.applied_log().entries.last().unwrap();
                return Ok(
                    json!({"accepted":e.delivered.len(),"total":total,"queued":e.continuation.is_some(),"tick":e.applied_tick}),
                );
            }
            _ => return Err("unsupported command".into()),
        }
        Ok(json!({"tick":b.current_tick().0}))
    }
}
