//! Host controls share the board's GPIO namespace with bus components.
use super::ws2812::{Order, Strip};
use crate::components::gpio::runtime::ComponentState;
use crate::{
    board::Board,
    board_io::{BoardInput, BoardSignals},
    bus_component::{BusComponentSpec, MAX_BUS_COMPONENTS},
};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    str::FromStr,
};

pub const MAX_CONTROLS: usize = 8;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComponentSpec {
    Bus(BusComponentSpec),
    Memory(MemorySpec),
    Led(Control),
    Ws2812 {
        pin: String,
        width: u16,
        height: u16,
        order: Order,
    },
    Button(Control),
    Joystick(Control),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub name: String,
    pub high: bool,
    pub pins: Vec<(&'static str, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemorySpec {
    pub kind: String,
    pub bank: usize,
    pub size: Option<usize>,
    pub image: Option<String>,
    pub bytes: Option<std::sync::Arc<[u8]>>,
}
impl MemorySpec {
    fn parse(kind: &str, fields: std::str::Split<'_, char>) -> Result<Self, String> {
        let mut m = Self {
            kind: kind.into(),
            bank: 1,
            size: None,
            image: None,
            bytes: None,
        };
        let mut keys = HashSet::new();
        for field in fields {
            let (key, v) = field.split_once('=').ok_or("expected key=value")?;
            if !keys.insert(key) {
                return Err(format!("duplicate {key}"));
            }
            match key {
                "bank" => m.bank = v.parse().map_err(|_| "invalid memory bank")?,
                "size" => m.size = Some(v.parse().map_err(|_| "invalid image size")?),
                "image" if !v.is_empty() && !v.contains(['\n', '\r']) => m.image = Some(v.into()),
                _ => return Err(format!("invalid memory field {key}")),
            }
        }
        let max = match kind {
            "nand" => 1,
            "sdram" => 2,
            _ => 4,
        };
        if !(1..=max).contains(&m.bank)
            || m.size.is_some() == m.image.is_some()
            || m.size.is_some_and(|n| !n.is_power_of_two() || n > 1 << 28)
        {
            return Err("expected valid bank and either size in bytes or image".into());
        }
        Ok(m)
    }
    pub fn contents(&self) -> Result<Vec<u8>, String> {
        if let Some(bytes) = &self.bytes {
            return Ok(bytes.to_vec());
        }
        let size = self
            .size
            .filter(|&n| n <= 1 << 28)
            .ok_or("memory image bytes required")?;
        Ok(vec![
            if matches!(self.kind.as_str(), "nor" | "nand") {
                255
            } else {
                0
            };
            size
        ])
    }
}

impl FromStr for ComponentSpec {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let mut fields = s.split(',');
        let kind = fields.next().unwrap();
        let keys: &[&str] = match kind {
            "sram" | "nor" | "nand" | "sdram" => {
                return MemorySpec::parse(kind, fields).map(Self::Memory);
            }
            "button" | "led" | "ws2812" => &["pin"],
            "joystick" => &["up", "down", "left", "right", "press"],
            _ => return s.parse().map(Self::Bus),
        };
        let mut args = HashMap::new();
        for field in fields {
            let (k, v) = field.split_once('=').ok_or("expected key=value")?;
            if args.insert(k, v).is_some() {
                return Err(format!("duplicate {k}"));
            }
        }
        if kind == "ws2812" {
            let pin = args
                .remove("pin")
                .filter(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_alphanumeric()))
                .ok_or("WS2812 needs a pin")?
                .to_ascii_uppercase();
            let width = args
                .remove("width")
                .unwrap_or("1")
                .parse::<u16>()
                .map_err(|_| "invalid width")?;
            let height = args
                .remove("height")
                .unwrap_or("1")
                .parse::<u16>()
                .map_err(|_| "invalid height")?;
            if !(1..=1024).contains(&(u32::from(width) * u32::from(height))) {
                return Err("WS2812 needs 1 to 1024 pixels".into());
            }
            let order = match args.remove("order").unwrap_or("grb") {
                "grb" => Order::Grb,
                "rgb" => Order::Rgb,
                _ => return Err("expected grb or rgb".into()),
            };
            if !args.is_empty() {
                return Err("unknown WS2812 option".into());
            }
            return Ok(Self::Ws2812 {
                pin,
                width,
                height,
                order,
            });
        }
        let name = args.remove("name").unwrap_or_default();
        if !(1..=16).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Err("expected name=[A-Za-z0-9_-]{1,16}".into());
        }
        let high = match args
            .remove("active")
            .unwrap_or(if kind == "led" { "high" } else { "low" })
        {
            "high" => true,
            "low" => false,
            _ => return Err("expected active=low or high".into()),
        };
        let mut pins = Vec::new();
        for &key in keys {
            let pin = args
                .remove(key)
                .filter(|p| {
                    !p.is_empty()
                        && p.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
                .ok_or_else(|| format!("missing or invalid {key}"))?
                .to_ascii_uppercase();
            if pins.iter().any(|(_, p)| p == &pin) {
                return Err(format!("duplicate pin {pin}"));
            }
            pins.push((key, pin));
        }
        if let Some(key) = args.keys().next() {
            return Err(format!("unknown key {key}"));
        }
        let c = Control {
            name: name.into(),
            high,
            pins,
        };
        Ok(if kind == "led" {
            Self::Led(c)
        } else if kind == "button" {
            Self::Button(c)
        } else {
            Self::Joystick(c)
        })
    }
}
impl fmt::Display for ComponentSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, c) = match self {
            Self::Memory(m) => {
                write!(f, "{},bank={},", m.kind, m.bank)?;
                return if let Some(path) = &m.image {
                    write!(f, "image={path}")
                } else {
                    write!(f, "size={}", m.size.unwrap_or_default())
                };
            }
            Self::Ws2812 {
                pin,
                width,
                height,
                order,
            } => {
                return write!(
                    f,
                    "ws2812,pin={pin},width={width},height={height},order={}",
                    if *order == Order::Grb { "grb" } else { "rgb" }
                );
            }
            Self::Bus(b) => return b.fmt(f),
            Self::Led(c) => ("led", c),
            Self::Button(c) => ("button", c),
            Self::Joystick(c) => ("joystick", c),
        };
        write!(f, "{kind}")?;
        for (k, v) in &c.pins {
            write!(f, ",{k}={v}")?;
        }
        write!(
            f,
            ",name={}{}",
            c.name,
            match (kind, c.high) {
                ("led", false) => ",active=low",
                ("led", true) | (_, false) => "",
                (_, true) => ",active=high",
            }
        )
    }
}
pub fn attach_components<B: BoardInput + BoardSignals + Board + ?Sized>(
    board: &mut B,
    components: &[ComponentSpec],
) -> Result<(), String> {
    let mut buses = 0;
    let mut strip = false;
    for component in components {
        if let ComponentSpec::Ws2812 {
            pin,
            width,
            height,
            order,
        } = component
        {
            if strip {
                return Err("only one WS2812 chain is supported".into());
            }
            strip = true;
            let n = board
                .pin_by_name(pin)
                .ok_or_else(|| format!("cannot observe {pin}"))?;
            board
                .attach_strip(n, Strip::new(*width, *height, *order, board.sys_clk_hz())?)
                .map_err(|e| e.to_string())?;
        }
        if !matches!(component, ComponentSpec::Memory(_) | ComponentSpec::Bus(_)) {
            continue;
        }
        buses += 1;
        if buses > MAX_BUS_COMPONENTS {
            return Err(format!(
                "at most {MAX_BUS_COMPONENTS} bus components allowed"
            ));
        }
        match component {
            ComponentSpec::Memory(m) => board.attach_memory(m),
            ComponentSpec::Bus(spec) => board.attach_bus_component(spec).map(drop),
            _ => unreachable!(),
        }
        .map_err(|e| format!("component {component}: {e}"))?;
    }
    if buses == components.len() {
        return Ok(());
    }
    if components.len() - buses - usize::from(strip) > MAX_CONTROLS {
        return Err(format!("at most {MAX_CONTROLS} controls allowed"));
    }
    let caps = board.input_capabilities();
    let mut names = HashSet::new();
    let mut used = HashSet::new();
    for dev in board.bus_components() {
        for (_, pin) in dev.spec.pins {
            if let Some(n) = board.pin_by_name(&pin) {
                used.insert(n);
            }
        }
    }
    for component in components {
        let (ComponentSpec::Button(c) | ComponentSpec::Joystick(c) | ComponentSpec::Led(c)) =
            component
        else {
            continue;
        };
        if !names.insert(&c.name) || caps.buttons.iter().any(|b| b.eq_ignore_ascii_case(&c.name)) {
            return Err(format!("duplicate button or control name {}", c.name));
        }
        for (_, pin) in &c.pins {
            if matches!(component, ComponentSpec::Led(_)) {
                // Observers can share a pad with a driver or other LEDs.
                board
                    .pin_by_name(pin)
                    .filter(|&n| n < board.gpio_output_state().pin_count || caps.can_drive(n))
                    .ok_or_else(|| format!("cannot observe {pin}"))?;
                continue;
            }
            let n = board
                .pin_by_name(pin)
                .filter(|&n| caps.can_drive(n))
                .ok_or_else(|| format!("cannot drive {pin}"))?;
            if n < 64 && board.button_gpio_mask() & (1 << n) != 0 {
                return Err(format!("{pin} used by board button"));
            }
            if !used.insert(n) {
                return Err(format!("{pin} already used by another component"));
            }
        }
    }
    Ok(())
}
impl ComponentSpec {
    /// Sample an indicator or button at an observation boundary.
    pub fn gpio_state<B: BoardSignals + Board + ?Sized>(
        &self,
        board: &B,
    ) -> Option<(&str, ComponentState)> {
        let (Self::Led(c) | Self::Button(c)) = self else {
            return None;
        };
        let pin = board.pin_by_name(&c.pins.first()?.1)?;
        let mask = 1u64 << (pin % 64);
        let state = if matches!(self, Self::Led(_)) {
            let levels = if pin >= 64 {
                board.gpio_upper_levels()
            } else {
                board.gpio_pad_levels().unwrap_or_else(|| {
                    let g = board.gpio_output_state();
                    g.output & g.output_enable
                })
            };
            ComponentState::Led {
                on: (levels & mask != 0) == c.high,
            }
        } else {
            let d = if pin >= 64 {
                board.external_gpio_upper()
            } else {
                board.external_gpio_drive()
            };
            ComponentState::PushButton {
                pressed: d.drive & mask != 0 && (d.level & mask != 0) == c.high,
            }
        };
        Some((&c.name, state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls() {
        for (raw, canonical) in [
            ("led,name=D,pin=gp2", "led,pin=GP2,name=D"),
            ("button,name=A,pin=gp6,active=low", "button,pin=GP6,name=A"),
            (
                "joystick,name=B,press=gp6,left=gp2,right=gp5,up=gp3,down=gp4,active=high",
                "joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=B,active=high",
            ),
        ] {
            assert_eq!(raw.parse::<ComponentSpec>().unwrap().to_string(), canonical);
        }
        for raw in [
            "button,pin=GP1",
            "button,name=!,pin=GP1",
            "button,name=A,pin=GP1,active=true",
            "button,name=A,name=B,pin=GP1",
            "joystick,name=A,up=GP1",
            "joystick,name=A,up=GP1,down=GP1,left=GP2,right=GP3,press=GP4",
        ] {
            assert!(raw.parse::<ComponentSpec>().is_err(), "{raw}");
        }
    }
}

#[test]
fn fmc_spec_round_trip() {
    use crate::components::component::ComponentSpec;
    for kind in ["sram", "nor", "nand", "sdram"] {
        let text = format!("{kind},bank=1,size=1048576");
        let parsed = text.parse::<ComponentSpec>().unwrap();
        assert_eq!(parsed.to_string(), text);
    }
    assert!("sram,bank=5,size=2048".parse::<ComponentSpec>().is_err());
    assert!(
        "sdram,size=4096,image=data.bin"
            .parse::<ComponentSpec>()
            .is_err()
    );
}

#[test]
fn strip_spec() {
    let spec = "ws2812,pin=GP16,width=32,height=32,order=rgb";
    assert_eq!(spec.parse::<ComponentSpec>().unwrap().to_string(), spec);
    for bad in [
        "width=0",
        "width=1025",
        "width=32,height=33",
        "order=red",
        "pin=GP0",
        "width=2,width=3",
    ] {
        assert!(
            format!("ws2812,pin=GP16,{bad}")
                .parse::<ComponentSpec>()
                .is_err()
        );
    }
}
