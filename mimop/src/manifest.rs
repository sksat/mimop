//! Version 1 mimop projects. File handles are supplied by the host.
use crate::components::component::ComponentSpec;
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use toml::Spanned;

#[derive(Debug)]
pub struct Project<F> {
    pub name: String,
    pub description: Option<String>,
    pub source: Option<String>,
    pub license: Option<String>,
    pub board: Board,
    pub firmware: F,
    pub components: Vec<(String, ComponentSpec)>,
    pub scenario: Option<(F, Option<u64>)>,
    pub positions: BTreeMap<String, Position>,
}

impl<F> Project<F> {
    /// Positions by what a drawing knows: "board", or the text of a component.
    pub fn arrangement(&self) -> BTreeMap<String, Position> {
        let components = self
            .components
            .iter()
            .map(|(id, spec)| (id, spec.to_string()));
        std::iter::once((&self.board.id, "board".to_owned()))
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
    #[serde(deserialize_with = "one_board")]
    boards: Board,
    #[serde(default)]
    components: Vec<Component>,
    scenario: Option<Scenario>,
}

// Reject even an incomplete second board before decoding its options.
fn one_board<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Board, D::Error> {
    use serde::de::{Error, IgnoredAny, SeqAccess, Visitor};
    struct OneBoard;
    impl<'de> Visitor<'de> for OneBoard {
        type Value = Board;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("one [[boards]] entry")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Board, A::Error> {
            let board = seq
                .next_element()?
                .ok_or_else(|| A::Error::custom("boards requires one entry"))?;
            if seq.next_element::<IgnoredAny>()?.is_some() {
                return Err(A::Error::custom(
                    "boards: connected boards are not supported yet",
                ));
            }
            Ok(board)
        }
    }
    d.deserialize_seq(OneBoard)
}

#[derive(Debug, Deserialize)]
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
    for (_, component) in &mut project.components {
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
    let board = m.boards;
    if board.id.trim().is_empty() || board.kind.trim().is_empty() || m.name.trim().is_empty() {
        return Err(ProjectError::Invalid(
            "mimop.toml: name, boards.id and boards.type must be nonempty".into(),
        ));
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
    place(&board.id, board.position)?;
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    let mut components = Vec::new();
    for component in m.components {
        let id = component.id.get_ref();
        let context = format!(
            "mimop.toml line {}: component '{id}'",
            line(component.id.span().start)
        );
        if id.trim().is_empty() {
            return Err(ProjectError::Invalid(format!("{context}: empty id")));
        }
        if id == &board.id || !ids.insert(id.clone()) {
            return Err(ProjectError::Invalid(format!("{context}: duplicate id")));
        }
        if let Some(b) = &component.board
            && b != &board.id
        {
            return Err(ProjectError::Invalid(format!(
                "{context}: unknown board '{b}'"
            )));
        }
        place(id, component.position)?;
        if let Some(name) = &component.name
            && !names.insert(name.clone())
        {
            return Err(ProjectError::Invalid(format!(
                "{context}: duplicate name '{name}'"
            )));
        }
        components.push((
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
    let firmware = file(Asset::Firmware, &board.firmware)?;
    let scenario = match m.scenario {
        Some(s) => Some((file(Asset::Scenario, &s.file)?, s.seed)),
        None => None,
    };
    Ok(Project {
        name: m.name,
        description: m.description,
        source: m.source,
        license: m.license,
        board,
        firmware,
        components,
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
