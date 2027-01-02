//! Version 1 mimop projects. File handles are supplied by the host.
use crate::{components::component::ComponentSpec, network::Delay, record::time::parse_time_fs};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};
use toml::Spanned;

#[derive(Debug)]
pub struct Project<F> {
    pub name: String,
    pub description: Option<String>,
    pub source: Option<String>,
    pub license: Option<String>,
    /// At least one.
    pub boards: Vec<ProjectBoard<F>>,
    pub wires: Vec<Wire>,
    /// The boards on each Ethernet network, and the delay of its switch.
    pub ethernet: Vec<(Vec<String>, Delay)>,
    pub scenario: Option<(F, Option<u64>)>,
    pub positions: BTreeMap<String, Position>,
}

#[derive(Debug, Clone)]
pub struct ProjectBoard<F> {
    pub config: Board,
    pub firmware: F,
    pub components: Vec<(String, ComponentSpec)>,
}

/// Pins that are connected, as (board, pin).
pub type Wire = Vec<(String, String)>;

impl<F> Project<F> {
    /// Whether the project needs a [`Network`](crate::network::Network) to run.
    pub fn is_network(&self) -> bool {
        self.boards.len() > 1 || !self.wires.is_empty() || !self.ethernet.is_empty()
    }
    /// The board of a project that has only one, without wires between its own pins.
    pub fn single_board(&self) -> Result<&ProjectBoard<F>, ProjectError> {
        match &self.boards[..] {
            [_] if !self.wires.is_empty() => Err(ProjectError::Invalid(format!(
                "the project '{}' has [[wires]], and only `mimop run` connects them",
                self.name
            ))),
            [board] => Ok(board),
            _ => Err(ProjectError::Invalid(format!(
                "the project '{}' has {} boards, and this needs a project with one",
                self.name,
                self.boards.len()
            ))),
        }
    }
    /// Positions by what the drawing of a board knows: "board", or the text of a component.
    pub fn arrangement(&self, board: &ProjectBoard<F>) -> BTreeMap<String, Position> {
        let components = board
            .components
            .iter()
            .map(|(id, spec)| (id, spec.to_string()));
        std::iter::once((&board.config.id, "board".to_owned()))
            .chain(components)
            .filter_map(|(id, key)| Some((key, *self.positions.get(id)?)))
            .collect()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format_version: Spanned<i64>,
    name: String,
    description: Option<String>,
    source: Option<String>,
    license: Option<String>,
    boards: Vec<Board>,
    #[serde(default)]
    wires: Vec<WireEntry>,
    #[serde(default)]
    cables: Vec<CableEntry>,
    #[serde(default)]
    components: Vec<Component>,
    scenario: Option<Scenario>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireEntry {
    connect: Spanned<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CableEntry {
    ethernet: Spanned<Vec<String>>,
    latency: Option<String>,
    jitter: Option<String>,
    #[serde(default)]
    seed: u64,
}

impl CableEntry {
    fn delay(&self) -> Result<Delay, String> {
        let time = |text: &Option<String>, default| {
            let Some(text) = text else {
                return Ok(default);
            };
            let ns =
                u64::try_from(parse_time_fs(text)? / 1_000_000).map_err(|_| "time overflow")?;
            Ok::<_, String>(Duration::from_nanos(ns))
        };
        let default = Delay::default();
        let delay = Delay {
            latency: time(&self.latency, default.latency)?,
            jitter: time(&self.jitter, default.jitter)?,
            seed: self.seed,
        };
        if !delay.is_valid() {
            return Err("expected a latency of 1 ns to 1 h and a jitter up to 1 h".into());
        }
        Ok(delay)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub view: Option<String>,
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub firmware: String,
    pub usb_peer: Option<String>,
    pub load_addr: Option<u32>,
    pub revision: Option<String>,
    pub package: Option<String>,
    pub gpin0_hz: Option<std::num::NonZeroU32>,
    pub gpin1_hz: Option<std::num::NonZeroU32>,
    pub timer2_clock: Option<String>,
    #[serde(default)]
    pub xip_cache_exact: bool,
    #[serde(default)]
    pub xip_strict: bool,
    /// clk_sys keeps its nominal frequency whatever the firmware selects.
    #[serde(default)]
    pub fixed_sys_clock: bool,
    #[serde(default)]
    pub errata: Vec<String>,
    pub boot: Option<String>,
    pub position: Option<Position>,
    pub mmio: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    file: String,
    seed: Option<u64>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Component {
    position: Option<Position>,
    id: Spanned<String>,
    #[serde(rename = "type")]
    kind: String,
    board: Option<String>,
    #[serde(default)]
    pins: BTreeMap<String, String>,
    address: Option<u8>,
    bank: Option<usize>,
    size: Option<usize>,
    image: Option<String>,
    bus: Option<u8>,
    source: Option<u8>,
    sai: Option<String>,
    active: Option<String>,
    width: Option<u16>,
    height: Option<u16>,
    order: Option<String>,
    x_offset: Option<u16>,
    y_offset: Option<u16>,
    name: Option<String>,
}

impl Component {
    fn spec(&self) -> Result<ComponentSpec, String> {
        // Keep TOML values in their own fields when adapting to --component.
        if self.kind.contains([',', '@', '=']) {
            return Err("invalid type".into());
        }
        let mut spec = self.kind.clone();
        if let Some(addr) = self.address {
            spec.push_str(&format!("@{addr}"));
        }
        for (key, value) in &self.pins {
            if key.contains([',', '='])
                || value.contains(',')
                || matches!(
                    key.as_str(),
                    "name"
                        | "active"
                        | "width"
                        | "height"
                        | "order"
                        | "spi"
                        | "i2c"
                        | "i2s"
                        | "source"
                        | "sai"
                        | "x_offset"
                        | "y_offset"
                )
            {
                return Err(format!("invalid pins.{key}"));
            }
            spec.push_str(&format!(",{key}={value}"));
        }
        for (key, value) in [
            ("bank", self.bank.map(|n| n.to_string())),
            ("size", self.size.map(|n| n.to_string())),
            ("image", self.image.clone()),
            ("source", self.source.map(|n| n.to_string())),
            ("sai", self.sai.clone()),
            ("order", self.order.clone()),
            ("active", self.active.clone()),
            ("name", self.name.clone()),
            ("width", self.width.map(|n| n.to_string())),
            ("height", self.height.map(|n| n.to_string())),
            ("x_offset", self.x_offset.map(|n| n.to_string())),
            ("y_offset", self.y_offset.map(|n| n.to_string())),
        ] {
            if let Some(value) = value {
                if value.contains(',') {
                    return Err(format!("invalid {key}"));
                }
                spec.push_str(&format!(",{key}={value}"));
            }
        }
        let parsed = spec.parse()?;
        if let Some(n) = self.bus {
            let ComponentSpec::Bus(bus_spec) = parsed else {
                return Err("unexpected bus".into());
            };
            let key = bus_spec.bus();
            return format!("{spec},{key}={n}").parse();
        }
        Ok(parsed)
    }
}

/// Identifies which input the host is resolving, including CLI overrides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asset {
    Firmware,
    Scenario,
}

use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("mimop.toml: {0}")]
    Syntax(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
    #[error("{label}: {source}")]
    Lookup {
        label: String,
        #[source]
        source: Box<dyn std::error::Error>,
    },
    #[error("{path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("project board: {0}")]
    Build(#[from] crate::BuildError),
    #[error("project firmware: {0}")]
    Load(#[from] crate::LoadError),
    #[error("unsupported project option: {0}")]
    Unsupported(&'static str),
}

impl From<String> for ProjectError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

/// Resolve the manifest and assets within the project directory, following symlinks.
pub fn load(path: impl AsRef<Path>) -> Result<Project<PathBuf>, ProjectError> {
    let path = path.as_ref();
    let root = if path.is_dir() {
        path
    } else if path.file_name().is_some_and(|s| s == "mimop.toml") {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        return Err(ProjectError::Invalid(
            "expected a project directory or mimop.toml".into(),
        ));
    };
    let root = root.canonicalize().map_err(|source| ProjectError::Read {
        path: root.to_owned(),
        source,
    })?;
    let inside = |name: &str| -> io::Result<PathBuf> {
        let file = root.join(name).canonicalize()?;
        if !file.starts_with(&root) || !file.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a file inside the project",
            ));
        }
        Ok(file)
    };
    let text = inside("mimop.toml")
        .and_then(fs::read_to_string)
        .map_err(|source| ProjectError::Read {
            path: root.join("mimop.toml"),
            source,
        })?;
    let mut project = parse(&text, |_, name| inside(name))?;
    for (_, component) in project.boards.iter_mut().flat_map(|b| &mut b.components) {
        if let ComponentSpec::Memory(m) = component
            && let Some(name) = &m.image
        {
            m.bytes = Some(
                inside(name)
                    .and_then(fs::read)
                    .map_err(|source| ProjectError::Read {
                        path: root.join(name),
                        source,
                    })?
                    .into(),
            );
        }
    }
    Ok(project)
}

/// Parse a manifest and resolve its relative files. The host must check
/// containment after following any links in its own file namespace.
pub fn parse<F, E: Into<Box<dyn std::error::Error>>>(
    text: &str,
    mut lookup: impl FnMut(Asset, &str) -> Result<F, E>,
) -> Result<Project<F>, ProjectError> {
    let m: Manifest = toml::from_str(text)?;
    let line = |offset| text[..offset].lines().count();
    if *m.format_version.get_ref() != 1 {
        return Err(ProjectError::Invalid(format!(
            "mimop.toml line {}: unsupported format_version {}",
            line(m.format_version.span().start),
            m.format_version.get_ref()
        )));
    }
    let invalid = |message: String| ProjectError::Invalid(format!("mimop.toml: {message}"));
    let several = m.boards.len() > 1;
    let mut ids = HashSet::new();
    if m.boards.is_empty() {
        return Err(invalid("boards requires an entry".into()));
    }
    for board in &m.boards {
        if board.id.trim().is_empty() || board.kind.trim().is_empty() || m.name.trim().is_empty() {
            return Err(invalid(
                "name, boards.id and boards.type must be nonempty".into(),
            ));
        }
        // `board.pin` names a pin of one of several boards.
        if several && board.id.contains('.') {
            return Err(invalid(format!("boards.id '{}' contains a dot", board.id)));
        }
        if !ids.insert(board.id.clone()) {
            return Err(invalid(format!("duplicate boards.id '{}'", board.id)));
        }
    }
    let mut positions = BTreeMap::new();
    let mut place = |id: &str, position: Option<Position>| {
        if let Some(at) = position {
            if !at.x.is_finite() || !at.y.is_finite() {
                return Err(ProjectError::Invalid(format!(
                    "mimop.toml: {id}: expected finite position"
                )));
            }
            positions.insert(id.to_owned(), at);
        }
        Ok::<(), ProjectError>(())
    };
    for board in &m.boards {
        place(&board.id, board.position)?;
    }
    let mut wires = Vec::new();
    for entry in &m.wires {
        let context = format!("line {}: wires", line(entry.connect.span().start));
        let mut wire = Wire::new();
        for end in entry.connect.get_ref() {
            let Some((board, pin)) = end.split_once('.') else {
                return Err(invalid(format!("{context}: '{end}' is not board.pin")));
            };
            if !m.boards.iter().any(|b| b.id == board) {
                return Err(invalid(format!("{context}: unknown board '{board}'")));
            }
            wire.push((board.to_owned(), pin.to_owned()));
        }
        wires.push(wire);
    }
    let mut ethernet = Vec::new();
    for entry in m.cables {
        let context = format!("line {}: cables", line(entry.ethernet.span().start));
        let delay = entry
            .delay()
            .map_err(|e| invalid(format!("{context}: {e}")))?;
        let ends = entry.ethernet.into_inner();
        for end in &ends {
            if !m.boards.iter().any(|b| &b.id == end) {
                return Err(invalid(format!("{context}: unknown board '{end}'")));
            }
        }
        ethernet.push((ends, delay));
    }
    let mut names = HashSet::new();
    let mut components: Vec<Vec<_>> = m.boards.iter().map(|_| vec![]).collect();
    for component in m.components {
        let id = component.id.get_ref();
        let context = format!(
            "mimop.toml line {}: component '{id}'",
            line(component.id.span().start)
        );
        if id.trim().is_empty() {
            return Err(ProjectError::Invalid(format!("{context}: empty id")));
        }
        if !ids.insert(id.clone()) {
            return Err(ProjectError::Invalid(format!("{context}: duplicate id")));
        }
        let owner = match &component.board {
            Some(b) => m
                .boards
                .iter()
                .position(|board| &board.id == b)
                .ok_or_else(|| ProjectError::Invalid(format!("{context}: unknown board '{b}'")))?,
            None if several => {
                return Err(ProjectError::Invalid(format!(
                    "{context}: board is required in a project with several boards"
                )));
            }
            None => 0,
        };
        place(id, component.position)?;
        if let Some(name) = &component.name
            && !names.insert((owner, name.clone()))
        {
            return Err(ProjectError::Invalid(format!(
                "{context}: duplicate name '{name}'"
            )));
        }
        components[owner].push((
            id.clone(),
            component.spec().map_err(|e| format!("{context}: {e}"))?,
        ));
    }
    let mut file = |asset, path: &str| {
        let key = match asset {
            Asset::Firmware => "boards.firmware",
            Asset::Scenario => "scenario.file",
        };
        let label = format!("mimop.toml: {key} '{path}'");
        if path.is_empty()
            || path.starts_with('/')
            || path.contains(['\\', ':', '\0'])
            || path.split('/').any(|s| s == "..")
        {
            return Err(ProjectError::Invalid(format!(
                "{label}: expected a relative project path"
            )));
        }
        lookup(asset, path).map_err(|e| ProjectError::Lookup {
            label,
            source: e.into(),
        })
    };
    let mut boards = vec![];
    for (config, components) in m.boards.into_iter().zip(components) {
        boards.push(ProjectBoard {
            firmware: file(Asset::Firmware, &config.firmware)?,
            config,
            components,
        });
    }
    let scenario = match m.scenario {
        Some(s) => Some((file(Asset::Scenario, &s.file)?, s.seed)),
        None => None,
    };
    Ok(Project {
        name: m.name,
        description: m.description,
        source: m.source,
        license: m.license,
        boards,
        wires,
        ethernet,
        scenario,
        positions,
    })
}

#[test]
fn display_offsets_are_parameters() {
    let component: Component = toml::from_str(
        r#"
id = "screen"
type = "st7789"
height = 135
y_offset = 53
pins = { sck="GP18", mosi="GP19", dc="GP16", cs="GP17", rst="GP20", bl="GP21" }
"#,
    )
    .unwrap();
    assert!(
        component
            .spec()
            .unwrap()
            .to_string()
            .contains("height=135,x_offset=0,y_offset=53")
    );
}
