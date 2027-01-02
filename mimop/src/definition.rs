//! Board wiring. GPIO numbers use the selected MCU's snapshot numbering.
use crate::board_view::{Background, BoardView, Button, Connector, Led, Pin, Point, Size, Uart};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

pub struct Chip {
    pub mcu: &'static str,
    pub package: Option<&'static str>,
    pub pads: &'static [(&'static str, u8)],
}

macro_rules! record {
    ($name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    }
}
record!(Definition {
    version: u8,
    layout: Option<String>,
    configurations: Option<Configurations>,
    identity: Identity,
    #[serde(skip)] package: Option<&'static str>,
    electrical: Option<Electrical>,
    #[serde(default)] connectors: Vec<Header>,
    look: Option<Look>,
});
record!(Configurations { default:String, routes:std::collections::BTreeMap<String,std::collections::BTreeMap<String,String>> });
record!(Identity { name: String, id: Option<String>, mcu: Option<String>, package: Option<String>, state_id: Option<String> });
record!(Electrical {
    #[serde(default)] aliases: HashMap<String,Vec<String>>,
    #[serde(default)] unused: Vec<String>,
    #[serde(skip)] signals: Vec<Signal>,
    #[serde(default)] leds: Vec<Channel>,
    #[serde(default)] buttons: Vec<Switch>,
    clocks: Option<Clocks>, usb: Option<Usb>, serial_bridge: Option<Bridge>, flash: Option<Flash>,
    boot: Option<Boot>,
    supply: Option<Supply>,
    pixel: Option<Pixel>,
});
record!(Boot {
    vector_fallback: u32
});
record!(Supply { vddh_mv: u16 });
record!(Signal { gpio: u8, label: String, #[serde(default)] aliases: Vec<String> });
record!(Channel { signal: String, #[serde(default)] active_low: bool, color: Option<String> });
record!(Switch {
    name: String,
    signal: String,
    pressed_low: bool,
    pull: String
});
record!(Clocks { external_hz: u32 });
record!(Usb { vbus: Option<String> });
record!(Bridge {
    peripheral: String,
    tx: String,
    rx: String
});
record!(Flash { bytes: u32, jedec: Option<[u8;3]> });
record!(Pixel {
    power: Option<String>, data: String,
    width: Option<u16>, height: Option<u16>,
    #[serde(default)] order: crate::components::ws2812::Order,
});
record!(Header {
    id: String, side: Option<String>, at: Option<Point>,
    pitch: Option<f64>, #[serde(default)] unnumbered: bool,
    first: Option<u16>, #[serde(default)] reverse: bool,
    #[serde(deserialize_with = "read_pins")] pins: Vec<Pad>,
});
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    pin: Option<String>,
    pub label: Option<String>,
    pub color: Option<String>,
    pub number: Option<u16>,
    pub at: Option<Point>,
    pub sense: Option<Sense>,
    #[serde(skip)]
    pub position: u16,
    #[serde(skip)]
    pub signal: Option<String>,
    #[serde(skip)]
    pub rail: Option<String>,
    #[serde(skip)]
    pub gpio: Option<u8>,
}

/// Names appear in `--input` and as `D13/SCK` in headers. scripts/boards.py has the same rule.
fn signal_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

fn read_pins<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Pad>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Contact {
        Name(String),
        Detail(Pad),
    }
    Ok(Vec::<Contact>::deserialize(d)?
        .into_iter()
        .map(|c| match c {
            Contact::Name(pin) => Pad {
                pin: Some(pin),
                ..Pad::default()
            },
            Contact::Detail(p) => p,
        })
        .collect())
}

record!(Sense {
    signal: String,
    divider: u8,
    millivolts: Option<u32>
});
record!(Look {
    art: Option<String>, size: Option<Size>, background: Option<Background>,
    first: Option<f64>, pitch: Option<f64>,
    /// How far a connector stands over the top edge, in millimetres.
    overhang: Option<f64>,
    #[serde(default)] leds: Vec<Led>,
    #[serde(default)] rgb_leds: Vec<u8>,
    #[serde(default)] buttons: Vec<Button>,
    #[serde(default)] connectors: Vec<Connector>,
    #[serde(default)] uarts: Vec<Uart>,
});

fn signal_color(pin: &str) -> &'static str {
    let function = pin.rsplit('/').next().unwrap();
    match function.trim_end_matches(|c: char| c.is_ascii_digit()) {
        "TX" | "RX" => "uart",
        "A" if function.len() > 1 => "adc",
        _ => match function {
            "SDA" | "SCL" => "i2c",
            "MOSI" | "MISO" | "SCK" | "SS" => "spi",
            _ => "gpio",
        },
    }
}

impl Definition {
    pub fn parse(file: &str, source: &str, chips: &[Chip]) -> Result<Self, String> {
        if source.len() > 512 * 1024 {
            return Err(format!("{file}: board exceeds 512 KiB"));
        }
        let mut board: Self = toml::from_str(source).map_err(|e: toml::de::Error| {
            let line = e.span().map_or(1, |span| {
                source.as_bytes()[..span.start]
                    .iter()
                    .filter(|&&c| c == b'\n')
                    .count()
                    + 1
            });
            format!("{file}: line {line}: {}", e.message())
        })?;
        board
            .expand(chips)
            .and_then(|_| board.resolve_layout())
            .and_then(|_| board.route())
            .and_then(|_| board.validate())
            .map_err(|e| format!("{file}: {e}"))?;
        Ok(board)
    }
    fn expand(&mut self, chips: &[Chip]) -> Result<(), String> {
        let mcu = self
            .identity
            .mcu
            .as_deref()
            .ok_or("identity.mcu: missing")?;
        // The first entry of a chip is its usual package.
        let mut packages = chips.iter().filter(|c| c.mcu == mcu).peekable();
        if packages.peek().is_none() {
            let mut known = chips.iter().map(|c| c.mcu).collect::<Vec<_>>();
            known.dedup();
            let known = known.join(", ");
            return Err(format!("identity.mcu: unknown {mcu}, known chips: {known}"));
        }
        let package = self.identity.package.as_deref();
        let chip = packages
            .find(|c| {
                package.is_none_or(|p| c.package.is_some_and(|name| p.eq_ignore_ascii_case(name)))
            })
            .ok_or_else(|| {
                format!(
                    "identity.package: unsupported {} for {mcu}",
                    package.unwrap_or_default()
                )
            })?;
        self.package = package.and(chip.package);
        let mut names = HashMap::new();
        if let Some(e) = &mut self.electrical {
            let mut available: HashSet<_> = chip.pads.iter().map(|&(name, _)| name).collect();
            for pad in &e.unused {
                if !available.remove(pad.as_str()) {
                    return Err(format!("unused: unknown or repeated pin {pad}"));
                }
            }
            let mut by_pad = HashMap::new();
            for (label, aliases) in std::mem::take(&mut e.aliases) {
                let first = aliases
                    .first()
                    .ok_or_else(|| format!("aliases.{label}: empty list"))?;
                let pad = if available.contains(label.as_str()) {
                    &label
                } else {
                    first
                };
                if !available.contains(pad.as_str()) || by_pad.contains_key(pad) {
                    return Err(format!("aliases.{label}: unknown or repeated pin {pad}"));
                }
                by_pad.insert(pad.clone(), (label, aliases));
            }
            for &(pad, gpio) in chip.pads {
                if available.contains(pad) {
                    let (label, aliases) = by_pad
                        .remove(pad)
                        .unwrap_or_else(|| (pad.to_owned(), vec![]));
                    e.signals.push(Signal {
                        gpio,
                        label,
                        aliases,
                    });
                }
            }
            for s in &e.signals {
                for n in std::iter::once(&s.label).chain(&s.aliases) {
                    names.insert(n.as_str(), (s.label.as_str(), s.gpio));
                }
            }
        } else {
            for &(pad, gpio) in chip.pads {
                names.insert(pad, (pad, gpio));
            }
        }
        let colors: HashMap<String, Vec<String>> =
            toml::from_str(include_str!("rails.toml")).unwrap();
        for h in &mut self.connectors {
            for (i, p) in h.pins.iter_mut().enumerate() {
                let first = h.first.unwrap_or(1);
                let offset = u16::try_from(i).map_err(|_| "too many pins")?;
                p.position = if h.reverse {
                    first.checked_sub(offset)
                } else {
                    first.checked_add(offset)
                }
                .ok_or_else(|| format!("{}: invalid position", h.id))?;
                if h.unnumbered {
                    p.number = Some(0);
                }
                if let Some(pitch) = h.pitch {
                    let origin =
                        h.at.as_ref()
                            .ok_or_else(|| format!("{}: pitch requires at", h.id))?;
                    if pitch <= 0. || p.at.is_some() {
                        return Err(format!("{}: invalid pitch or conflicting geometry", h.id));
                    }
                    p.at = Some(Point {
                        x: origin.x,
                        y: origin.y + pitch * f64::from(offset),
                    });
                }
                let Some(pin) = p.pin.take() else { continue };
                let mut parts = pin.split('/');
                let first = parts.next().unwrap();
                if let Some(&(label, gpio)) = names.get(first) {
                    if !parts.all(|part| names.get(part) == Some(&(label, gpio))) {
                        return Err(format!("{}:{}: conflicting names {pin}", h.id, p.position));
                    }
                    p.color.get_or_insert_with(|| signal_color(&pin).into());
                    p.signal = Some(label.to_owned());
                    p.gpio = Some(gpio);
                    if pin != label {
                        p.label.get_or_insert(pin);
                    }
                } else if let Some((color, _)) =
                    colors.iter().find(|(_, rails)| rails.contains(&pin))
                {
                    p.rail = Some(pin);
                    p.color.get_or_insert_with(|| color.clone());
                } else {
                    return Err(format!("{}:{}: unknown pin {pin}", h.id, p.position));
                }
            }
        }
        Ok(())
    }
    pub fn pin(&self, name: &str) -> Option<u8> {
        self.electrical
            .as_ref()?
            .signals
            .iter()
            .find(|s| {
                std::iter::once(&s.label)
                    .chain(&s.aliases)
                    .any(|n| n.eq_ignore_ascii_case(name.trim()))
            })
            .map(|s| s.gpio)
    }
    fn route(&mut self) -> Result<(), String> {
        let Some(c) = &self.configurations else {
            return Ok(());
        };
        let signals = &mut self
            .electrical
            .as_mut()
            .ok_or("configurations require electrical")?
            .signals;
        let chosen = c
            .routes
            .get(&c.default)
            .ok_or_else(|| format!("configurations.default: unknown {}", c.default))?;
        for (name, route) in &c.routes {
            if !route.keys().eq(chosen.keys()) {
                return Err(format!("configurations.{name}: inconsistent positions"));
            }
            for (key, label) in route {
                let pad = self
                    .connectors
                    .iter_mut()
                    .find_map(|h| {
                        h.pins
                            .iter_mut()
                            .find(|p| format!("{}:{}", h.id, p.position) == *key)
                    })
                    .ok_or_else(|| format!("{key}: unknown position"))?;
                let s = signals
                    .iter_mut()
                    .find(|s| s.label == *label)
                    .ok_or_else(|| format!("{key}: unknown signal {label}"))?;
                if name == &c.default {
                    if pad.signal.is_some() || pad.rail.is_some() {
                        return Err(format!("{key}: duplicate assignment"));
                    }
                    pad.signal = Some(label.clone());
                    pad.gpio = Some(s.gpio);
                    if let Some(alias) = &pad.label {
                        s.aliases.push(alias.clone());
                    }
                }
            }
        }
        Ok(())
    }
    fn resolve_layout(&mut self) -> Result<(), String> {
        let Some(layout) = &self.layout else {
            return Ok(());
        };
        if layout != "nucleo-64" {
            return Err(format!("layout: unknown {layout}"));
        }
        record!(Grid { x:f64, y:f64, cols:u16, rows:u16, side:Option<String> });
        record!(Template { headers:std::collections::BTreeMap<String,Grid> });
        let mut template: Template = toml::from_str(include_str!("nucleo-64.toml")).unwrap();
        for h in &mut self.connectors {
            let grid = template
                .headers
                .remove(&h.id)
                .ok_or_else(|| format!("layout: unknown or duplicate {}", h.id))?;
            let count = grid.cols * grid.rows;
            if h.side.is_some() || h.at.is_some() {
                return Err(format!("{}: layout supplies geometry", h.id));
            }
            h.side = grid.side;
            let reverse = h.side.as_deref() == Some("right");
            for p in &mut h.pins {
                if !(1..=count).contains(&p.position) || p.at.is_some() {
                    return Err(format!(
                        "{}:{}: unknown position or conflicting geometry",
                        h.id, p.position
                    ));
                }
                let i = if reverse {
                    count - p.position
                } else {
                    p.position - 1
                };
                p.at = Some(Point {
                    x: grid.x + 2.54 * f64::from(i % grid.cols),
                    y: grid.y + 2.54 * f64::from(i / grid.cols),
                });
            }
            h.pins.sort_by_key(|p| {
                if reverse {
                    count - p.position
                } else {
                    p.position
                }
            });
            if h.pins.len() != usize::from(count) {
                return Err(format!("{}: expected {count} pins", h.id));
            }
        }
        if let Some(id) = template.headers.keys().next() {
            return Err(format!("layout: missing {id}"));
        }
        Ok(())
    }
    fn validate(&self) -> Result<(), String> {
        let valid = |s: &str| {
            !s.is_empty() && s.trim() == s && s.len() <= 64 && !s.chars().any(char::is_control)
        };
        if self.version != 1 {
            return Err("line 1: invalid version".into());
        }
        if !valid(&self.identity.name) {
            return Err("identity.name: invalid label".into());
        }
        let mut labels = HashSet::new();
        let mut names = HashSet::new();
        let mut gpios = HashSet::new();
        let check = |key: &str, signal: &str| {
            if self.electrical.as_ref().is_some_and(|e| {
                !e.signals
                    .iter()
                    .any(|s| s.label == signal || s.aliases.iter().any(|a| a == signal))
            }) {
                return Err(format!("{key}: unknown signal {signal}"));
            }
            Ok(())
        };
        if let Some(e) = &self.electrical {
            for (key, value) in [("id", &self.identity.id), ("mcu", &self.identity.mcu)] {
                if !value.as_deref().is_some_and(valid) {
                    return Err(format!("identity.{key}: missing or invalid"));
                }
            }
            for s in &e.signals {
                if !gpios.insert(s.gpio) {
                    return Err(format!("signals.{}: duplicate GPIO {}", s.label, s.gpio));
                }
                labels.insert(&s.label);
                for n in std::iter::once(&s.label).chain(&s.aliases) {
                    if !signal_name(n) || !names.insert(n.to_ascii_lowercase()) {
                        return Err(format!("signals.{n}: invalid or duplicate name"));
                    }
                }
            }
            for l in &e.leds {
                check("leds", &l.signal)?;
            }
            let mut buttons = HashSet::new();
            for b in &e.buttons {
                check("buttons", &b.signal)?;
                if !matches!(b.pull.as_str(), "up" | "down" | "none")
                    || !valid(&b.name)
                    || !buttons.insert(&b.name)
                {
                    return Err(format!(
                        "buttons.{}: invalid pull or duplicate name",
                        b.name
                    ));
                }
            }
            if let Some(p) = &e.pixel {
                if let Some(power) = &p.power {
                    check("pixel.power", power)?;
                }
                check("pixel.data", &p.data)?;
            }
            if let Some(b) = &e.serial_bridge {
                check("serial_bridge.tx", &b.tx)?;
                check("serial_bridge.rx", &b.rx)?;
            }
            if let Some(v) = e.usb.as_ref().and_then(|u| u.vbus.as_ref()) {
                check("usb.vbus", v)?;
            }
            if e.flash.as_ref().is_some_and(|f| f.bytes == 0) {
                return Err("flash.bytes: must be positive".into());
            }
            if e.clocks.as_ref().is_some_and(|c| c.external_hz == 0) {
                return Err("clocks.external_hz: must be positive".into());
            }
            if e.boot
                .as_ref()
                .is_some_and(|boot| boot.vector_fallback != 0x1000)
            {
                return Err("boot.vector_fallback: expected 0x1000".into());
            }
            if e.boot.is_some() && self.identity.mcu.as_deref() != Some("nrf52840") {
                return Err("boot: only nRF52840 vector fallback is supported".into());
            }
            if e.supply
                .as_ref()
                .is_some_and(|supply| !(2500..=5500).contains(&supply.vddh_mv))
            {
                return Err("supply.vddh_mv: expected 2500 through 5500".into());
            }
            if e.supply.is_some() && self.identity.mcu.as_deref() != Some("nrf52840") {
                return Err("supply: only nRF52840 VDDH is supported".into());
            }
        }
        let finite = |p: &Point| p.x.is_finite() && p.y.is_finite();
        if let Some(look) = &self.look {
            if look.first.is_some_and(|x| !x.is_finite()) {
                return Err("look.first: expected a finite offset".into());
            }
            if look.pitch.is_some_and(|p| !p.is_finite() || p <= 0.) {
                return Err("look.pitch: expected a positive spacing".into());
            }
            if !look.rgb_leds.is_empty() {
                let rgb = look.rgb_leds.iter().collect::<HashSet<_>>();
                let leds = look
                    .leds
                    .iter()
                    .map(|led| led.index)
                    .collect::<HashSet<_>>();
                if look.rgb_leds.len() != 3
                    || rgb.len() != 3
                    || look.rgb_leds.iter().any(|index| !leds.contains(index))
                {
                    return Err("look.rgb_leds: expected three distinct LED indices".into());
                }
            }
        }
        let mut headers = HashSet::new();
        for h in &self.connectors {
            if !valid(&h.id) || !headers.insert(&h.id) {
                return Err(format!("connectors.{}: invalid or duplicate id", h.id));
            }
            if h.at.as_ref().is_some_and(|p| !finite(p)) {
                return Err(format!("connectors.{}.at: invalid coordinates", h.id));
            }
            let mut positions = HashSet::new();
            for p in &h.pins {
                let key = format!("{}:{}", h.id, p.position);
                if p.position == 0 || !positions.insert(p.position) {
                    return Err(format!("{key}: invalid or duplicate position"));
                }
                if p.at.as_ref().is_some_and(|p| !finite(p)) {
                    return Err(format!("{key}.at: invalid coordinates"));
                }
                if p.label.as_deref().is_some_and(|s| !valid(s)) {
                    return Err(format!("{key}.label: invalid label"));
                }
                match (&p.signal, &p.rail) {
                    (Some(s), None) if valid(s) => check(&key, s)?,
                    (None, Some(r)) if valid(r) && !labels.contains(r) => (),
                    _ => return Err(format!("{key}: expected one signal or rail")),
                }
                if let Some(s) = &p.sense {
                    check(&key, &s.signal)?;
                    if s.divider == 0 {
                        return Err(format!("{key}: divider must be positive"));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn into_view(self) -> Result<BoardView, String> {
        let look = self.look.ok_or("missing look")?;
        if !look.rgb_leds.is_empty() {
            return Err("look.rgb_leds: custom board views do not support RGB grouping".into());
        }
        let mut pins = vec![];
        for h in self.connectors {
            for p in h.pins {
                let kind = if p.signal.is_some() {
                    "gpio"
                } else if p.rail.as_deref() == Some("GND") {
                    "ground"
                } else {
                    "power"
                };
                pins.push(Pin {
                    name: p.label.or(p.signal).or(p.rail).unwrap(),
                    gpio: p.gpio,
                    kind: kind.into(),
                    at: p
                        .at
                        .ok_or_else(|| format!("{}:{}: missing at", h.id, p.position))?,
                    number: match p.number.unwrap_or(p.position) {
                        0 => String::new(),
                        n => n.to_string(),
                    },
                    side: h
                        .side
                        .clone()
                        .ok_or_else(|| format!("{}: missing side", h.id))?,
                });
            }
        }
        Ok(BoardView {
            version: self.version,
            name: self.identity.name,
            size: look.size.ok_or("missing look.size")?,
            background: look.background.ok_or("missing look.background")?,
            pins,
            leds: look.leds,
            buttons: look.buttons,
            connectors: look.connectors,
            uarts: look.uarts,
        })
    }
}

pub type StaticConfig = BoardConfig<&'static [(&'static str, u8)], &'static str>;

#[derive(Debug, Clone, Copy)]
pub struct ButtonConfig<S> {
    pub name: S,
    pub gpio: u8,
    pub pressed_low: bool,
}

/// A voltage of the board that an ADC channel measures through a divider.
#[derive(Debug, Clone, Copy)]
pub struct SupplyConfig<S> {
    pub name: S,
    pub channel: u8,
    pub divider: u8,
    /// The voltage until a user sets another one.
    pub millivolts: Option<u32>,
}

#[derive(Debug)]
pub struct BoardConfig<N = Vec<(String, u8)>, S = String> {
    pub id: &'static str,
    pub state_id: &'static str,
    pub mcu: &'static str,
    /// The package, when the definition names one.
    pub package: Option<&'static str>,
    pub names: N,
    pub leds: [Option<(u8, bool)>; 4],
    pub buttons: [Option<ButtonConfig<S>>; 4],
    pub vbus: Option<u8>,
    pub pixel: Option<crate::components::ws2812::PixelConfig>,
    pub supply: Option<SupplyConfig<S>>,
    /// Whether the board has a 3V3_EN pin.
    pub regulator_enable: bool,
    /// The QSPI flash, when the definition names one.
    pub flash: Option<crate::components::spi_nor::FlashChip>,
}

impl<N, S> BoardConfig<N, S> {
    pub const fn rgb(&self) -> Option<[u8; 3]> {
        match self.leds {
            [Some((r, true)), Some((g, true)), Some((b, true)), None] => Some([r, g, b]),
            _ => None,
        }
    }
}

impl BoardConfig {
    pub fn button_names(&self) -> impl Iterator<Item = String> + '_ {
        self.buttons.iter().flatten().map(|b| b.name.clone())
    }
    pub fn button_drive(&self, name: &str, pressed: bool) -> Option<(u8, Option<bool>)> {
        let b = self.buttons.iter().flatten().find(|b| b.name == name)?;
        Some((b.gpio, pressed.then_some(!b.pressed_low)))
    }

    pub fn pin(&self, name: &str) -> Option<u8> {
        self.names
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
            .map(|(_, p)| *p)
    }
    pub fn label(&self, pin: u8) -> String {
        self.names
            .iter()
            .find(|(_, p)| *p == pin)
            .map_or_else(|| format!("gpio{pin}"), |(n, _)| n.clone())
    }
}
