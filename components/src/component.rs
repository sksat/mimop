//! Host controls share the board's GPIO namespace with bus devices.
use mimop_core::{
    board_io::{BoardInput, BoardSignals},
    bus_device::{BusDeviceSpec, MAX_BUS_DEVICES},
};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    str::FromStr,
};

pub const MAX_CONTROLS: usize = 8;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComponentSpec {
    Bus(BusDeviceSpec),
    Button(Control),
    Joystick(Control),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub name: String,
    pub high: bool,
    pub pins: Vec<(&'static str, String)>,
}

impl FromStr for ComponentSpec {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let mut fields = s.split(',');
        let kind = fields.next().unwrap();
        let keys: &[&str] = match kind {
            "button" => &["pin"],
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
        let name = args.remove("name").unwrap_or_default();
        if !(1..=16).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Err("expected name=[A-Za-z0-9_-]{1,16}".into());
        }
        let high = match args.remove("active").unwrap_or("low") {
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
        Ok(if kind == "button" {
            Self::Button(c)
        } else {
            Self::Joystick(c)
        })
    }
}
impl fmt::Display for ComponentSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, c) = match self {
            Self::Bus(b) => return b.fmt(f),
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
            if c.high { ",active=high" } else { "" }
        )
    }
}
pub fn attach_components<B: BoardInput + BoardSignals + ?Sized>(
    board: &mut B,
    components: &[ComponentSpec],
) -> Result<(), String> {
    let mut buses = 0;
    for component in components {
        if let ComponentSpec::Bus(spec) = component {
            buses += 1;
            if buses > MAX_BUS_DEVICES {
                return Err(format!("at most {MAX_BUS_DEVICES} bus components allowed"));
            }
            board
                .attach_bus_device(spec)
                .map_err(|e| format!("component {spec}: {e}"))?;
        }
    }
    if buses == components.len() {
        return Ok(());
    }
    if components.len() - buses > MAX_CONTROLS {
        return Err(format!("at most {MAX_CONTROLS} controls allowed"));
    }
    let caps = board.input_capabilities();
    let mut names = HashSet::new();
    let mut used = HashSet::new();
    for dev in board.bus_devices() {
        for (_, pin) in dev.spec.pins {
            if let Some(n) = board.pin_by_name(&pin) {
                used.insert(n);
            }
        }
    }
    for component in components {
        let (ComponentSpec::Button(c) | ComponentSpec::Joystick(c)) = component else {
            continue;
        };
        if !names.insert(&c.name) || caps.buttons.iter().any(|b| b.eq_ignore_ascii_case(&c.name)) {
            return Err(format!("duplicate button or control name {}", c.name));
        }
        for (_, pin) in &c.pins {
            let n = board
                .pin_by_name(pin)
                .filter(|&n| n < 64 && caps.gpio_drive_mask & (1 << n) != 0)
                .ok_or_else(|| format!("cannot drive {pin}"))?;
            if board.button_gpio_mask() & (1 << n) != 0 {
                return Err(format!("{pin} used by board button"));
            }
            if !used.insert(n) {
                return Err(format!("{pin} already used by another component"));
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls() {
        for (raw, canonical) in [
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
