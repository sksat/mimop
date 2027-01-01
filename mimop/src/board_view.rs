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
