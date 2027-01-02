//! Native workbench. Only this thread mutates the board or assigns input ticks.
pub(super) mod inventory;
use super::*;
use crate::pace::Pacer;
use crate::web_json::{Emulator, RttState};
use axum::extract::ws::Message;
use mimop::board::MmioPolicy;
use std::path::{Path, PathBuf};

mod scenario;
mod snapshot;
#[cfg(test)]
mod tests;

#[derive(clap::Args)]
pub struct Args {
    #[arg(value_name = "FIRMWARE|PROJECT")]
    input: Option<PathBuf>,
    #[arg(long)]
    board: Option<String>,
    #[arg(long, default_value = "127.0.0.1:0")]
    listen: std::net::SocketAddr,
    #[arg(long)]
    web_root: Option<PathBuf>,
}

struct Upload {
    header: Value,
    length: usize,
    data: Vec<u8>,
}

struct Client {
    tx: mpsc::Sender<Packet>,
    cursor: Cursor,
    reported: bool,
}
struct Native {
    scenario: Option<mimop_scenario_ts::ts::TsRun<'static>>,
    outcome: Value,
    scenario_cursor: [usize; RTT],
    session: String,
    peers: BTreeMap<u64, Client>,
    owner: Option<u64>,
    dtr: bool,
    upload: Option<Upload>,
    staged: Option<Emulator>,
    board: String,
    emu: Emulator,
    firmware: Option<(String, Vec<u8>)>,
    project: Value,
    loaded: bool,
    epoch: u32,
    running: bool,
    target: Speed,
    pace: Option<Pacer>,
    clock: Instant,
    rtt: Option<RttState>,
    streams: [Vec<u8>; STREAMS],
    lost: u32,
    frame: Option<Vec<u8>>,
    stamp: u64,
    last: Instant,
    tick: u64,
    speed: f64,
}

fn policy(v: &str) -> Result<MmioPolicy, String> {
    match v {
        "strict" => Ok(MmioPolicy::Strict),
        "lenient" => Ok(MmioPolicy::Lenient),
        _ => Err("invalid MMIO policy".into()),
    }
}

impl Native {
    fn new(board: &str) -> Result<Self, String> {
        Ok(Self {
            session: String::new(),
            scenario: None,
            outcome: Value::Null,
            scenario_cursor: [0; RTT],
            peers: BTreeMap::new(),
            owner: None,
            dtr: false,
            upload: None,
            staged: None,
            board: board.into(),
            emu: Emulator::new(board)?,
            firmware: None,
            project: Value::Null,
            loaded: false,
            epoch: 1,
            running: false,
            target: Speed::Max,
            pace: None,
            clock: Instant::now(),
            rtt: None,
            streams: Default::default(),
            lost: 0,
            frame: None,
            stamp: 0,
            last: Instant::now(),
            tick: 0,
            speed: 0.,
        })
    }

    fn join(&mut self, id: u64) -> mpsc::Receiver<Packet> {
        self.expire();
        let (tx, rx) = mpsc::channel(1);
        self.peers.insert(
            id,
            Client {
                tx,
                cursor: Cursor::new(self.lost),
                reported: false,
            },
        );
        self.owner.get_or_insert(id);
        rx
    }
    fn expire(&mut self) {
        self.peers.retain(|_, p| !p.tx.is_closed());
        if self.owner.is_some_and(|id| !self.peers.contains_key(&id)) {
            self.control(None)
        }
    }
    fn control(&mut self, id: Option<u64>) {
        if id != self.owner && std::mem::take(&mut self.dtr) {
            self.emu
                .usb_dtr(false)
                .expect("controller set DTR on this board");
        }
        self.owner = id;
        self.upload = None;
        self.staged = None;
        for p in self.peers.values_mut() {
            p.cursor.reset()
        }
    }
    fn replace(&mut self, emu: Emulator, loaded: bool) {
        self.emu = emu;
        self.new_generation(loaded);
    }
    fn new_generation(&mut self, loaded: bool) {
        self.outcome = Value::Null;
        self.scenario_cursor = [0; RTT];
        self.running = false;
        self.pace = None;
        self.loaded = loaded;
        self.dtr = false;
        self.epoch += 1;
        self.streams = Default::default();
        self.frame = None;
        self.lost = 0;
        self.tick = self.emu.current_tick();
        self.rtt = self
            .firmware
            .as_ref()
            .and_then(|(_, data)| RttState::from_elf(data, self.emu.rtt_capability()?.scan_range));
        self.control(self.owner);
        for p in self.peers.values_mut() {
            p.cursor = Cursor::default()
        }
    }
    fn reload(&mut self, mut candidate: Emulator) -> Result<(), String> {
        if let Some((_, bytes)) = &self.firmware {
            candidate.load_elf(bytes)?
        } else if self.loaded {
            return Err("attach firmware before resetting".into());
        }
        self.replace(candidate, self.loaded);
        Ok(())
    }
    fn chunk(&mut self, id: u64, bytes: &[u8]) {
        if self.owner != Some(id) {
            return;
        }
        if let Some(u) = &mut self.upload {
            if bytes.len() > LIMIT || bytes.len() > u.length - u.data.len() {
                self.upload = None
            } else {
                u.data.extend_from_slice(bytes)
            }
        }
    }
    fn begin(&mut self, v: &Value) -> Result<(), String> {
        if self.upload.is_some() {
            return Err("upload in progress".into());
        }
        let length = usize::try_from(v["length"].as_u64().ok_or("missing length")?)
            .map_err(|_| "invalid length")?;
        let limit = match v["kind"].as_str() {
            Some("load_elf" | "load_project" | "copy_uf2") => 32 << 20,
            Some("set_boot_rom") => 128 << 10,
            Some("restore_state") => {
                let state = v["stateLength"].as_u64().unwrap_or(length as u64);
                if state == 0 || state > 9 << 20 || state > length as u64 {
                    return Err("invalid state length".into());
                }
                state as usize + (32 << 20)
            }
            _ => return Err("unsupported upload".into()),
        };
        let name = v["name"].as_str().ok_or("missing name")?;
        if v["id"].as_u64().is_none()
            || name.len() > 255
            || name.contains(['/', '\\'])
            || length == 0
            || length > limit
        {
            return Err("invalid upload name, id or length".into());
        }
        self.upload = Some(Upload {
            header: v.clone(),
            length,
            data: vec![],
        });
        Ok(())
    }
    fn finish(&mut self, v: &Value) -> Result<Value, String> {
        let Upload {
            header: h,
            length,
            mut data,
        } = self.upload.take().ok_or("no upload")?;
        if h["id"] != v["id"] || length != data.len() {
            return Err("incomplete upload".into());
        }
        let name = h["name"].as_str().unwrap().to_owned();
        match h["kind"].as_str().unwrap() {
            "load_elf" | "load_project" => {
                let project = h["kind"] == "load_project";
                let mut candidate = if project {
                    self.staged.take().ok_or("project not prepared")?
                } else {
                    self.emu.configured_copy()?
                };
                if project && let Some(spec) = h["usbPeer"].as_str() {
                    let n = h["stateLength"]
                        .as_u64()
                        .filter(|n| *n <= length as u64)
                        .ok_or("invalid USB project length")? as usize;
                    let bytes = data.split_off(n);
                    candidate.load_elf(&data)?;
                    candidate.usb_input(UsbInput::Peer {
                        spec: spec.into(),
                        bytes,
                    })?;
                } else {
                    candidate.load_elf(&data)?;
                }
                self.firmware = Some((name, data));
                self.project = Value::Null;
                self.replace(candidate, true);
                if project {
                    return Ok(json!({"event":{"type":"project_loaded"}}));
                }
            }
            "copy_uf2" => {
                let program = self.emu.copy_uf2(&data)?;
                if program {
                    self.firmware = Some((name, data));
                    self.project = Value::Null;
                    self.rtt = None;
                }
                return Ok(
                    json!({"event":{"type":"uf2_copied","firmware":program.then(|| self.name()),"rtt":self.rtt_status()}}),
                );
            }
            "set_boot_rom" => {
                if h["forRestore"] == true {
                    self.emu.set_boot_rom(data)?;
                    self.control(self.owner)
                } else {
                    let mut candidate = self.emu.configured_copy()?;
                    candidate.set_boot_rom(data)?;
                    self.reload(candidate)?
                }
            }
            "restore_state" => {
                let n = h["stateLength"].as_u64().unwrap_or(length as u64) as usize;
                let attachment = data.split_off(n);
                let req = decode(&self.emu.state_requirements_json(&data)?);
                let hash = &req["bootRomSha256"];
                if !hash.is_null() && *hash != decode(&self.emu.config_json())["bootRom"]["sha256"]
                {
                    return Ok(
                        json!({"event":{"type":"state_error","message":"Select the required boot ROM.","requiredBootRom":{"sha256":hash,"known":req["bootRomKnown"]}}}),
                    );
                }
                self.emu.restore_state(&data)?;
                self.firmware = if attachment.is_empty() {
                    self.firmware.take()
                } else {
                    Some((name, attachment))
                }
                .filter(|(_, bytes)| self.emu.state_fingerprint_matches(bytes));
                self.project = Value::Null;
                self.new_generation(true);
                return Ok(
                    json!({"event":{"type":"state_restored","tick":self.emu.current_tick(),"firmware":self.name(),"rtt":self.rtt_status()}}),
                );
            }
            _ => unreachable!(),
        }
        Ok(Value::Null)
    }

    fn command(&mut self, id: u64, v: &Value) -> Result<Value, String> {
        let kind = v["type"].as_str().ok_or("missing command")?;
        let peer = self.peers.get_mut(&id).ok_or("disconnected")?;
        if kind == "resync" {
            peer.cursor.reset();
            if self.owner == Some(id) {
                self.upload = None;
                self.staged = None
            }
            return Ok(Value::Null);
        }
        if v["epoch"] != self.epoch {
            return Err("stale generation".into());
        }
        if kind == "take_control" {
            self.control(Some(id));
            return Ok(Value::Null);
        }
        if self.owner != Some(id) {
            return Err("observe only".into());
        }
        if self.scenario.is_some()
            && !matches!(
                kind,
                "scenario_stop" | "scenario_types" | "scenario_compile"
            )
        {
            return Err("Stop the scenario first.".into());
        }
        if kind.starts_with("scenario_") {
            return self.scenario_command(kind, v);
        }
        let copies = match kind {
            "begin" => v["kind"] == "copy_uf2",
            "end" => (self.upload.as_ref()).is_some_and(|u| u.header["kind"] == "copy_uf2"),
            _ => false,
        };
        if self.running
            && !copies
            && !matches!(
                kind,
                "run"
                    | "pause"
                    | "reset"
                    | "init"
                    | "set_speed"
                    | "board_input"
                    | "take_spi_result"
                    | "take_i2c_result"
                    | "push_uart_rx"
                    | "usb_peer"
                    | "usb_cable"
                    | "usb_dtr"
                    | "usb_serial"
            )
        {
            return Err("pause first".into());
        }
        match kind {
            "begin" => self.begin(v)?,
            "end" => return self.finish(v),
            "init" => {
                let board = v["board"].as_str().ok_or("missing board")?;
                let emu = Emulator::new(board)?;
                self.board = board.into();
                self.firmware = None;
                self.project = Value::Null;
                self.replace(emu, false)
            }
            "set_components" | "prepare_project" | "set_mmio_policy" | "clear_boot_rom" => {
                let mut candidate = self.emu.configured_copy()?;
                match kind {
                    "clear_boot_rom" => candidate.clear_boot_rom(),
                    "set_mmio_policy" => candidate
                        .set_mmio_policy(policy(v["policy"].as_str().ok_or("missing policy")?)?)?,
                    _ => {
                        let specs: Vec<String> = serde_json::from_value(v["specs"].clone())
                            .map_err(|_| "invalid components")?;
                        candidate.set_components(&specs.join("\n"))?
                    }
                }
                if kind == "prepare_project" {
                    candidate.set_fixed_sys_clock(v["fixedSysClock"] == true)?;
                    self.staged = Some(candidate);
                    return Ok(json!({"event":{"type":"project_prepared"}}));
                }
                self.reload(candidate)?;
            }
            "set_speed" => {
                self.target = if v["target"] == "unlimited" {
                    Speed::Max
                } else {
                    Speed::Factor(
                        v["target"]
                            .as_f64()
                            .filter(|x| (0.001..=1000.).contains(x))
                            .ok_or("invalid speed")?,
                    )
                };
                self.pace = None
            }
            "pause" => self.running = false,
            _ if !self.loaded => return Err("load firmware first".into()),
            "reset" => self.reload(self.emu.configured_copy()?)?,
            "run" => {
                self.running = true;
                self.pace = None
            }
            "step" => {
                self.emu.step_one();
            }
            "board_input" | "push_uart_rx" | "usb_peer" | "usb_cable" | "usb_dtr"
            | "usb_serial" => {
                return self.input(v);
            }
            "take_spi_result" => return Ok(json!(self.emu.take_spi_result())),
            "take_i2c_result" => return Ok(json!(self.emu.take_i2c_result())),
            "save_state" => return Ok(json!({"tick":self.emu.current_tick()})),
            _ => return Err("unsupported command".into()),
        }
        Ok(Value::Null)
    }

    fn input(&mut self, v: &Value) -> Result<Value, String> {
        let tick = self.emu.current_tick();
        let mut action = v["action"].clone();
        let mut result = json!({"tick":tick});
        if v["type"].as_str().is_some_and(|k| k.starts_with("usb_")) {
            let input = usb_command(v)?;
            let accepted = self.emu.usb_input(input.clone())?;
            action = match input {
                UsbInput::Peer { spec, bytes } => {
                    json!({"kind":"usb_peer","spec":spec,"bytes":bytes})
                }
                UsbInput::Cable(plugged) => json!({"kind":"usb_cable","plugged":plugged}),
                UsbInput::Dtr(high) => {
                    self.dtr = high;
                    json!({"kind":"usb_dtr","high":high})
                }
                UsbInput::Event(_) | UsbInput::Transfer(_) | UsbInput::Expect(_) => {
                    return Err("raw USB requires scenario replay".into());
                }
                UsbInput::Serial(bytes) => {
                    result["accepted"] = json!(accepted);
                    result["total"] = json!(bytes.len());
                    result["queued"] = json!(false);
                    if accepted == 0 {
                        return Ok(result);
                    }
                    json!({"kind":"usb_serial","bytes":&bytes[..accepted]})
                }
            };
        } else if v["type"] == "push_uart_rx" {
            let port: u8 = field(v, "port")?;
            let bytes: Vec<u8> = field(v, "data")?;
            if bytes.is_empty() || bytes.len() > 4096 || port >= 8 {
                return Err("invalid UART input".into());
            }
            let summary = self.emu.push_uart_rx_bytes(port, &bytes);
            if summary.accepted == 0 {
                return Err(summary.reason.unwrap_or("UART busy").into());
            }
            result["accepted"] = json!(summary.accepted);
            result["total"] = json!(bytes.len());
            action = json!({"kind":"uart","port":port,"bytes":&bytes[..summary.accepted]});
        } else {
            match action["kind"].as_str() {
                Some("gpio") => self.emu.drive_gpio(
                    field(&action, "pin")?,
                    match action["level"].as_str() {
                        Some("high") => Some(true),
                        Some("low") => Some(false),
                        Some("release") => None,
                        _ => return Err("invalid level".into()),
                    },
                )?,
                Some("button") => self.emu.set_button(
                    action["name"].as_str().ok_or("missing button")?,
                    field(&action, "pressed")?,
                )?,
                Some("spi") => self.emu.spi_transfer(field(&action, "transfer")?)?,
                Some("i2c") => self.emu.i2c_transfer(field(&action, "transfer")?)?,
                Some("adc") => {
                    let mv = field(&action, "millivolts")?;
                    if mv > 5000 {
                        return Err("invalid voltage".into());
                    }
                    self.emu
                        .set_adc_millivolts(field(&action, "channel")?, mv)?
                }
                Some("ethernet") => self
                    .emu
                    .ethernet()
                    .ok_or("no Ethernet")?
                    .set_cable(field(&action, "plugged")?),
                Some("reset") => {
                    self.emu.board_reset()?;
                    self.pace = None
                }
                _ => return Err("unsupported input".into()),
            }
        }
        result["event"] = json!({"type":"input_applied","entry":{"tick":tick,"action":action}});
        Ok(result)
    }

    fn slice(&mut self) {
        let hz = self.emu.sys_clk_hz();
        let tick = self.emu.current_tick();
        // One virtual millisecond, short enough to answer requests between.
        let mut budget = (hz / 1000).max(1);
        if let Speed::Factor(f) = self.target {
            let p = self
                .pace
                .get_or_insert_with(|| Pacer::new(f, tick, hz, self.clock.elapsed()));
            let delay = p.delay(tick, hz, self.clock.elapsed());
            if !delay.is_zero() {
                std::thread::sleep(delay.min(Duration::from_millis(2)));
                return;
            }
            budget = budget.min(p.slice(hz));
        }
        self.emu.run_slice(budget);
        if self.emu.is_halted() || self.emu.current_tick() == tick {
            self.running = false
        }
    }
}
fn field<T: serde::de::DeserializeOwned>(v: &Value, key: &str) -> Result<T, String> {
    serde_json::from_value(v[key].clone()).map_err(|_| format!("invalid {key}"))
}
fn decode(s: &str) -> Value {
    serde_json::from_str(s).expect("emulator JSON")
}

fn startup(input: Option<&Path>, board: Option<&str>) -> Result<Native, String> {
    let board = match board {
        Some(file) if file.ends_with(".toml") => {
            Some(crate::cli::definition::install(file.as_ref())?)
        }
        other => other,
    };
    let Some(mut path) = input else {
        return Native::new(board.unwrap_or("pico"));
    };
    let project = if path.is_dir() || path.file_name().is_some_and(|n| n == "mimop.toml") {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let root = dir.canonicalize().map_err(|e| e.to_string())?;
        let inside = |name: &str| crate::resolve_project::inside(&root, &root.join(name));
        let text = std::fs::read_to_string(inside("mimop.toml")?).map_err(|e| e.to_string())?;
        let mut p =
            mimop::project::parse(&text, |_, name| inside(name)).map_err(|e| e.to_string())?;
        p.single_board().map_err(|e| e.to_string())?;
        let config = &mut p.boards[0].config;
        if config.kind.ends_with(".toml") {
            config.kind = crate::cli::definition::install(&inside(&config.kind)?)?.into();
        }
        if let Some(spec) = &config.usb_peer {
            config.usb_peer = Some(crate::resolve_project::project_peer(&root, spec)?)
        }
        Some(p)
    } else {
        None
    };
    let mut n = Native::new(
        board
            .or_else(|| project.as_ref().map(|p| p.boards[0].config.kind.as_str()))
            .unwrap_or("pico"),
    )?;
    if let Some(p) = &project {
        let member = &p.boards[0];
        if n.board != member.config.kind {
            return Err("--board conflicts with project".into());
        }
        if member.config.load_addr.is_some()
            || member.config.revision.is_some()
            || member.config.package.is_some()
            || member.config.xip_cache_exact
            || member.config.xip_strict
            || member.config.gpin0_hz.is_some()
            || member.config.gpin1_hz.is_some()
            || member.config.timer2_clock.is_some()
            || !member.config.errata.is_empty()
            || member.config.boot.as_deref().is_some_and(|s| s != "direct")
        {
            return Err(
                "serve does not support project load_addr, revision, package, XIP options, GPIN clocks, timer2_clock, errata or ROM boot".into(),
            );
        }
        if let Some(m) = &member.config.mmio {
            n.emu.set_mmio_policy(policy(m)?)?
        }
        n.emu.set_fixed_sys_clock(member.config.fixed_sys_clock)?;
        n.emu.set_components(
            &member
                .components
                .iter()
                .map(|(_, s)| s.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        )?;
        let at: serde_json::Map<_, _> = p
            .arrangement(member)
            .into_iter()
            .map(|(k, p)| (k, json!({"x":p.x,"y":p.y})))
            .collect();
        n.project = json!({"name":p.name,"at":at});
        path = &member.firmware;
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    n.emu.load_elf(&bytes)?;
    if let Some(spec) = project
        .as_ref()
        .and_then(|p| p.boards[0].config.usb_peer.as_ref())
    {
        n.emu.usb_input(crate::resolve_project::peer_input(spec)?)?;
    }
    n.firmware = Some((
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        bytes,
    ));
    n.new_generation(true);
    Ok(n)
}

impl Native {
    // The board is paused during serialization and loading. Keep observers
    // on the last coherent state without lending the emulator to another thread.
    fn execute(&mut self, id: u64, v: &Value) -> Packet {
        if self.peers.len() < 2
            || self.owner != Some(id)
            || !matches!(
                v["type"].as_str(),
                Some(
                    "end"
                        | "save_state"
                        | "reset"
                        | "set_components"
                        | "set_mmio_policy"
                        | "clear_boot_rom"
                )
            )
        {
            return self.reply(id, v);
        }
        let observers: Vec<_> = self
            .peers
            .iter()
            .filter(|(key, _)| **key != id)
            .map(|(_, p)| p.tx.clone())
            .collect();
        let mut state = self.state();
        state["type"] = json!("progress");
        let message = Message::text(state.to_string());
        let (stop, until) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                while matches!(
                    until.recv_timeout(Duration::from_millis(100)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    for tx in &observers {
                        let _ = tx.try_send(vec![message.clone()]);
                    }
                }
            });
            let result = self.reply(id, v);
            drop(stop);
            result
        })
    }

    fn reply(&mut self, id: u64, v: &Value) -> Packet {
        let result = self.command(id, v);
        if result.is_ok() {
            if v["type"] == "begin" {
                return vec![Message::text(
                    json!({"type":"upload_ready","id":v["id"]}).to_string(),
                )];
            }
            if v["type"] == "save_state" {
                let bytes = match self.emu.save_state(v["compressed"] == true) {
                    Ok(b) => b,
                    Err(e) => return vec![ack(v, Err(e))],
                };
                let key = &v["id"];
                let mut out=vec![Message::text(json!({"type":"begin","kind":"state","id":key,"name":"snapshot","length":bytes.len(),"tick":self.emu.current_tick()}).to_string())];
                out.extend(bytes.chunks(LIMIT).map(|b| Message::binary(b.to_vec())));
                out.push(Message::text(json!({"type":"end","id":key}).to_string()));
                return out;
            }
        }
        vec![ack(v, result)]
    }
}

pub fn serve(args: Args) -> Result<(), String> {
    let mut n = startup(args.input.as_deref(), args.board.as_deref())?;
    let interrupt = crate::interrupt::install()?;
    let (tx, mut rx) = mpsc::channel(64);
    let (_shutdown, stop) = oneshot::channel();
    n.session = server::start(args.listen, args.web_root.as_deref(), tx, stop)?;
    while !interrupt.load(std::sync::atomic::Ordering::Relaxed) {
        n.expire();
        let mut dirty = false;
        for _ in 0..64 {
            match rx.try_recv() {
                Ok(Request::Join(id, reply)) => {
                    let _ = reply.send(n.join(id));
                    dirty = true
                }
                Ok(Request::Chunk(id, bytes)) => n.chunk(id, &bytes),
                Ok(Request::Command(id, v, reply)) => {
                    if !reply.is_closed() {
                        let _ = reply.send(n.execute(id, &v));
                        dirty = true
                    }
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(_) => return Err("web server stopped".into()),
            }
        }
        if dirty || n.last.elapsed() >= Duration::from_millis(33) {
            n.publish()
        }
        if n.scenario.is_some() {
            n.scenario_slice()
        } else if n.running {
            n.slice()
        } else if rx.is_empty() {
            std::thread::sleep(Duration::from_millis(2))
        }
    }
    Ok(())
}
