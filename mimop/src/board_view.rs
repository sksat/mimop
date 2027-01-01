//! Versioned board drawings. Coordinates are millimetres.
use serde::{Deserialize, Serialize};
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardView {
    pub version: u8,
    pub name: String,
    pub size: Size,
    pub background: Background,
    #[serde(default)]
    pub pins: Vec<Pin>,
    #[serde(default)]
    pub leds: Vec<Led>,
    #[serde(default)]
    pub buttons: Vec<Button>,
    #[serde(default)]
    pub connectors: Vec<Connector>,
    #[serde(default)]
    pub uarts: Vec<Uart>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpio: Option<u8>,
    pub kind: String,
    pub at: Point,
    pub number: String,
    pub side: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Led {
    pub index: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub color: String,
    pub shape: String,
    pub at: Point,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Button {
    pub name: String,
    pub at: Point,
    pub size: Size,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connector {
    pub kind: String,
    pub at: Point,
    pub size: Size,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Uart {
    pub port: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Background {
    Outline { color: String },
    Image { data: String },
}

pub fn validate(
    v: BoardView,
    board: &(impl crate::board_io::BoardSignals + crate::board_io::BoardInput + ?Sized),
) -> Result<BoardView, String> {
    use crate::board::LedStates;
    let caps = board.input_capabilities();
    let check = |ok: bool, section: &str, index: usize, field: &str| {
        if ok {
            return Ok(());
        }
        let path = if section.is_empty() {
            format!("look.{field}")
        } else {
            format!("{section}[{index}].{field}")
        };
        Err(format!("invalid {path}"))
    };
    let label = |s: &str| !s.trim().is_empty() && s.len() <= 64 && !s.chars().any(char::is_control);
    let color = |s: &str| {
        s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
    };
    let size = |s: &Size| {
        [s.width, s.height]
            .into_iter()
            .all(|n| (0.1..=500.).contains(&n))
    };
    let point =
        |p: &Point| (0.0..=v.size.width).contains(&p.x) && (0.0..=v.size.height).contains(&p.y);
    let fits = |p: &Point, s: &Size| {
        size(s) && p.x + s.width <= v.size.width && p.y + s.height <= v.size.height
    };
    check(v.version == 1, "", 0, "version")?;
    check(label(&v.name), "", 0, "name")?;
    check(size(&v.size), "", 0, "size")?;
    check(
        match &v.background {
            Background::Outline { color: c } => color(c),
            Background::Image { data } => ["data:image/svg+xml;base64,", "data:image/png;base64,"]
                .iter()
                .any(|prefix| {
                    data.strip_prefix(prefix).is_some_and(|s| {
                        let body = s.trim_end_matches('=');
                        !body.is_empty()
                            && s.len() - body.len() <= 2
                            && s.len() <= 349524
                            && s.len() % 4 == 0
                            && body
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
                    })
                }),
        },
        "",
        0,
        "background",
    )?;
    let mut names = std::collections::HashMap::new();
    for (i, p) in v.pins.iter().enumerate() {
        check(
            i < 256
                && label(&p.name)
                && names
                    .insert(&p.name, p.gpio)
                    .is_none_or(|prev| prev == p.gpio),
            "pins",
            i,
            "name",
        )?;
        check(p.number.is_empty() || label(&p.number), "pins", i, "number")?;
        check(
            point(&p.at)
                && !v.pins[..i]
                    .iter()
                    .any(|other| other.at.x == p.at.x && other.at.y == p.at.y),
            "pins",
            i,
            "at",
        )?;
        check(
            matches!(p.side.as_str(), "left" | "right"),
            "pins",
            i,
            "side",
        )?;
        match p.kind.as_str() {
            "gpio" => {
                check(
                    p.gpio
                        .is_some_and(|g| caps.can_drive(g) || !board.pin_functions(g).is_empty()),
                    "pins",
                    i,
                    "gpio",
                )?;
                check(
                    p.gpio.is_some_and(|g| {
                        board.pin_label(g) == p.name
                            || board.pin_by_name(&p.name) == Some(g)
                            || (p.name.contains('/')
                                && p.name.split('/').all(|n| board.pin_by_name(n) == Some(g)))
                    }),
                    "pins",
                    i,
                    "name",
                )?;
            }
            "ground" | "power" => check(p.gpio.is_none(), "pins", i, "gpio")?,
            _ => check(false, "pins", i, "kind")?,
        }
    }
    let count = match board.led_states() {
        LedStates::None => 0,
        LedStates::Single { .. } => 1,
        LedStates::Quad(_) => 4,
        _ => 3,
    };
    for (i, l) in v.leds.iter().enumerate() {
        check(
            l.index < count && !v.leds[..i].iter().any(|x| x.index == l.index),
            "leds",
            i,
            "index",
        )?;
        check(color(&l.color), "leds", i, "color")?;
        check(
            matches!(l.shape.as_str(), "circle" | "square"),
            "leds",
            i,
            "shape",
        )?;
        check(point(&l.at), "leds", i, "at")?;
    }
    for (i, b) in v.buttons.iter().enumerate() {
        check(
            i < 32
                && (caps.buttons.contains(&b.name) || b.name == "RESET" && caps.reset)
                && !v.buttons[..i].iter().any(|x| x.name == b.name),
            "buttons",
            i,
            "name",
        )?;
        check(point(&b.at), "buttons", i, "at")?;
        check(fits(&b.at, &b.size), "buttons", i, "size")?;
    }
    for (i, c) in v.connectors.iter().enumerate() {
        check(
            (c.kind == "usb" && caps.usb || c.kind == "rj45" && caps.ethernet)
                && !v.connectors[..i].iter().any(|x| x.kind == c.kind),
            "connectors",
            i,
            "kind",
        )?;
        check(point(&c.at), "connectors", i, "at")?;
        check(fits(&c.at, &c.size), "connectors", i, "size")?;
    }
    for (i, u) in v.uarts.iter().enumerate() {
        check(
            u.port < 8
                && caps.paced_uart_ports & (1 << u.port) != 0
                && !v.uarts[..i].iter().any(|x| x.port == u.port),
            "uarts",
            i,
            "port",
        )?;
        check(u.label.as_deref().is_none_or(label), "uarts", i, "label")?;
    }
    Ok(v)
}
