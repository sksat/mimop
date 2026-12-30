//! Version 1 mimop projects. File handles are supplied by the host.
use manifest_toml::Spanned;
use mimop_core::component::ComponentSpec;
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};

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
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub firmware: String,
    pub load_addr: Option<u32>,
    pub revision: Option<String>,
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
    bus: Option<u8>,
    active: Option<String>,
    width: Option<u16>,
    height: Option<u16>,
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
                    "name" | "active" | "width" | "height" | "spi" | "i2c"
                )
            {
                return Err(format!("invalid pins.{key}"));
            }
            spec.push_str(&format!(",{key}={value}"));
        }
        for (key, value) in [
            ("active", self.active.clone()),
            ("name", self.name.clone()),
            ("width", self.width.map(|n| n.to_string())),
            ("height", self.height.map(|n| n.to_string())),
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
            let key = if bus_spec.is_spi() { "spi" } else { "i2c" };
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

/// Parse a manifest and resolve its relative files. The host must check
/// containment after following any links in its own file namespace.
pub fn parse<F>(
    text: &str,
    mut lookup: impl FnMut(Asset, &str) -> Result<F, String>,
) -> Result<Project<F>, String> {
    let m: Manifest = manifest_toml::from_str(text).map_err(|e| format!("mimop.toml: {e}"))?;
    let line = |offset| text[..offset].lines().count();
    if *m.format_version.get_ref() != 1 {
        return Err(format!(
            "mimop.toml line {}: unsupported format_version {}",
            line(m.format_version.span().start),
            m.format_version.get_ref()
        ));
    }
    let board = m.boards;
    if board.id.trim().is_empty() || board.kind.trim().is_empty() || m.name.trim().is_empty() {
        return Err("mimop.toml: name, boards.id and boards.type must be nonempty".into());
    }
    let mut positions = BTreeMap::new();
    let mut place = |id: &str, position: Option<Position>| {
        if let Some(at) = position {
            if !at.x.is_finite() || !at.y.is_finite() {
                return Err(format!("mimop.toml: {id}: expected finite position"));
            }
            positions.insert(id.to_owned(), at);
        }
        Ok(())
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
            return Err(format!("{context}: empty id"));
        }
        if id == &board.id || !ids.insert(id.clone()) {
            return Err(format!("{context}: duplicate id"));
        }
        if let Some(b) = &component.board
            && b != &board.id
        {
            return Err(format!("{context}: unknown board '{b}'"));
        }
        place(id, component.position)?;
        if let Some(name) = &component.name
            && !names.insert(name.clone())
        {
            return Err(format!("{context}: duplicate name '{name}'"));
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
            return Err(format!("{label}: expected a relative project path"));
        }
        lookup(asset, path).map_err(|e| format!("{label}: {e}"))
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
