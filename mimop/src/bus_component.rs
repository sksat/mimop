//! External SPI and I2C wiring, independent of controller and pin numbering.
use crate::board::push_json_str_escaped;
use crate::components::st7789::PROFILE as ST7789;
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

/// Bound saved state size (each W25Q16 carries 2 MiB of storage).
pub const MAX_BUS_COMPONENTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EepromPart {
    C01,
    C02,
    C32,
    C64,
    C128,
    C256,
    C512,
}
impl EepromPart {
    pub const fn size(self) -> usize {
        match self {
            Self::C01 => 128,
            Self::C02 => 256,
            Self::C32 => 4096,
            Self::C64 => 8192,
            Self::C128 => 16384,
            Self::C256 => 32768,
            Self::C512 => 65536,
        }
    }
    pub const fn page_size(self) -> usize {
        match self {
            Self::C01 | Self::C02 => 8,
            Self::C32 | Self::C64 => 32,
            Self::C128 | Self::C256 => 64,
            Self::C512 => 128,
        }
    }
    pub const fn address_bytes(self) -> u8 {
        if self.size() <= 256 { 1 } else { 2 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BusComponentModel {
    SpiLoopback,
    SpiEcho,
    SpiRegisterFile,
    SpiNorW25q16,
    Aps6404,
    I2cEeprom(EepromPart),
    I2cRegisterFile,
    St7789 {
        width: u16,
        height: u16,
        offset: [u16; 2],
    },
    CustomSpi,
    CustomI2c,
    Audio,
    AudioPeer {
        source: u8,
    },
    Sai,
}
impl BusComponentModel {
    const NAMES: &'static [(&'static str, Self)] = &[
        (
            ST7789.component,
            Self::St7789 {
                width: ST7789.glass[0],
                height: ST7789.glass[1],
                offset: [0; 2],
            },
        ),
        ("audio", Self::Audio),
        ("spi-loopback", Self::SpiLoopback),
        ("spi-echo", Self::SpiEcho),
        ("spi-regs", Self::SpiRegisterFile),
        ("aps6404", Self::Aps6404),
        ("w25q16", Self::SpiNorW25q16),
        ("24c01", Self::I2cEeprom(EepromPart::C01)),
        ("24c02", Self::I2cEeprom(EepromPart::C02)),
        ("24c32", Self::I2cEeprom(EepromPart::C32)),
        ("24c64", Self::I2cEeprom(EepromPart::C64)),
        ("24c128", Self::I2cEeprom(EepromPart::C128)),
        ("24c256", Self::I2cEeprom(EepromPart::C256)),
        ("24c512", Self::I2cEeprom(EepromPart::C512)),
        ("i2c-regs", Self::I2cRegisterFile),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BusSignal {
    Sck,
    Mosi,
    Miso,
    Cs,
    Scl,
    Sda,
    Dc,
    Rst,
    Bl,
    Ck,
    Ws,
    Sdout,
    Sdin,
    Mck,
}

impl BusSignal {
    pub fn key(self) -> &'static str {
        match self {
            Self::Sck => "sck",
            Self::Mosi => "mosi",
            Self::Miso => "miso",
            Self::Cs => "cs",
            Self::Scl => "scl",
            Self::Sda => "sda",
            Self::Dc => "dc",
            Self::Rst => "rst",
            Self::Bl => "bl",
            Self::Ck => "ck",
            Self::Ws => "ws",
            Self::Sdout => "sdout",
            Self::Sdin => "sdin",
            Self::Mck => "mck",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusComponentSpec {
    pub model: BusComponentModel,
    pub address: Option<u8>,
    pub pins: Vec<(BusSignal, String)>,
    /// One-based controller hint. The board resolves the actual instance.
    pub instance: Option<u8>,
}

impl BusComponentSpec {
    pub fn is_audio(&self) -> bool {
        matches!(
            self.model,
            BusComponentModel::Audio | BusComponentModel::AudioPeer { .. } | BusComponentModel::Sai
        )
    }
    /// Audio occupies the same controller as SPI.
    pub fn is_spi(&self) -> bool {
        !matches!(
            self.model,
            BusComponentModel::I2cEeprom(_)
                | BusComponentModel::I2cRegisterFile
                | BusComponentModel::CustomI2c
        )
    }
    pub fn pin(&self, signal: BusSignal) -> Option<&str> {
        self.pins
            .iter()
            .find(|(s, _)| *s == signal)
            .map(|(_, pin)| pin.as_str())
    }
    fn validate_signals(&self) -> Result<(), String> {
        if let BusComponentModel::St7789 {
            width,
            height,
            offset,
        } = self.model
            && !ST7789.fits(width, height, offset)
        {
            let [w, h] = ST7789.memory;
            return Err(format!("{} glass must fit in {w}×{h} memory", ST7789.name));
        }
        use BusSignal::*;
        if self.model == BusComponentModel::Aps6404 {
            return if self.pins.is_empty() && self.instance.is_none() {
                Ok(())
            } else {
                Err("aps6404 uses the dedicated QMI CS1 connection".into())
            };
        }
        let has = |s| self.pin(s).is_some();
        if self.model == BusComponentModel::Sai
            && (self.instance.is_none() || has(Sdin) == has(Sdout))
        {
            return Err("SAI requires one block and one SD direction".into());
        }
        if self.is_audio() {
            return if has(Ck) && has(Ws) && (has(Sdin) || has(Sdout)) {
                Ok(())
            } else {
                Err("audio requires ck, ws and sdin or sdout".into())
            };
        }
        if matches!(self.model, BusComponentModel::St7789 { .. })
            && !self.signals().iter().all(|&s| has(s))
        {
            return Err("ST7789 requires sck, mosi, dc, cs, rst and bl".into());
        }
        if self.is_spi() {
            if !has(Sck) || !(has(Mosi) || has(Miso)) {
                return Err("SPI requires sck and at least one of mosi or miso".into());
            }
        } else if !has(Scl) || !has(Sda) {
            return Err("I2C requires scl and sda".into());
        }
        Ok(())
    }
    pub(crate) fn bus(&self) -> &'static str {
        if self.is_audio() {
            "i2s"
        } else if self.is_spi() {
            "spi"
        } else {
            "i2c"
        }
    }
    fn signals(&self) -> &'static [BusSignal] {
        use BusSignal::*;
        if self.is_audio() {
            return &[Ck, Ws, Sdout, Sdin, Mck];
        }
        if matches!(self.model, BusComponentModel::St7789 { .. }) {
            &[Sck, Mosi, Dc, Cs, Rst, Bl]
        } else if self.is_spi() {
            &[Sck, Mosi, Miso, Cs]
        } else {
            &[Scl, Sda]
        }
    }
}

fn parse_address(value: &str) -> Result<u8, String> {
    let (digits, base) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .map_or((value, 10), |hex| (hex, 16));
    u8::from_str_radix(digits, base)
        .ok()
        .filter(|a| !digits.starts_with('+') && (0x08..=0x77).contains(a))
        .ok_or_else(|| format!("invalid I2C address '{value}', expected 0x08..=0x77"))
}

impl FromStr for BusComponentSpec {
    type Err = String;
    fn from_str(input: &str) -> Result<Self, String> {
        let input = input.trim();
        if input.contains(char::is_whitespace) {
            return Err("whitespace inside component spec".into());
        }
        let mut fields = input.split(',');
        let head = fields.next().unwrap();
        let (name, addr) = head
            .split_once('@')
            .map_or((head, None), |(n, a)| (n, Some(a)));
        let &(_, model) = BusComponentModel::NAMES
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("unknown component model '{name}'"))?;
        let address = match model {
            BusComponentModel::I2cEeprom(_) => {
                Some(addr.map(parse_address).transpose()?.unwrap_or(0x50))
            }
            BusComponentModel::I2cRegisterFile => {
                Some(parse_address(addr.ok_or("i2c-regs requires @address")?)?)
            }
            _ if addr.is_some() => return Err("SPI components cannot have an @address".into()),
            _ => None,
        };
        let mut spec = Self {
            model,
            address,
            pins: Vec::new(),
            instance: None,
        };
        let mut dimensions = [false; 4];
        for field in fields {
            let (key, value) = field
                .split_once('=')
                .filter(|(_, v)| !v.is_empty() && !v.contains('='))
                .ok_or_else(|| format!("expected key=value, got '{field}'"))?;
            if let BusComponentModel::St7789 {
                width,
                height,
                offset,
            } = &mut spec.model
                && matches!(key, "width" | "height" | "x_offset" | "y_offset")
            {
                let (index, slot) = match key {
                    "width" => (0, width),
                    "height" => (1, height),
                    "x_offset" => (2, &mut offset[0]),
                    _ => (3, &mut offset[1]),
                };
                if std::mem::replace(&mut dimensions[index], true) {
                    return Err(format!("duplicate {key}"));
                }
                *slot = value
                    .parse()
                    .ok()
                    .ok_or_else(|| format!("invalid ST7789 {key}"))?;
                continue;
            }
            if key == "sai" && spec.model == BusComponentModel::Audio && spec.instance.is_none() {
                let [n @ b'1'..=b'4', side @ (b'A' | b'B' | b'a' | b'b')] = value.as_bytes() else {
                    return Err("SAI block must be 1A through 4B".into());
                };
                spec.instance = Some(1 + 2 * (n - b'1') + (side.to_ascii_uppercase() - b'A'));
                spec.model = BusComponentModel::Sai;
                continue;
            }
            if key == "source" && spec.model == BusComponentModel::Audio {
                let source = value
                    .parse::<u8>()
                    .ok()
                    .filter(|n| !value.starts_with('+') && (1..=8).contains(n))
                    .ok_or("audio source must be 1..=8")?;
                spec.model = BusComponentModel::AudioPeer { source };
                continue;
            }
            if key == spec.bus() {
                if spec.instance.is_some() {
                    return Err(format!("duplicate key '{key}'"));
                }
                let n = value
                    .parse::<u8>()
                    .ok()
                    .filter(|n| !value.starts_with('+') && (1..=8).contains(n))
                    .ok_or_else(|| format!("{key} instance must be 1..=8"))?;
                spec.instance = Some(n);
                continue;
            }
            let &signal = spec
                .signals()
                .iter()
                .find(|s| s.key() == key)
                .ok_or_else(|| format!("unknown key '{key}' for {name}"))?;
            if spec.pin(signal).is_some() {
                return Err(format!("duplicate key '{key}'"));
            }
            let pin = value.to_ascii_uppercase();
            if spec.pins.iter().any(|(_, p)| p == &pin) {
                return Err(format!("duplicate pin '{pin}'"));
            }
            spec.pins.push((signal, pin));
        }
        spec.validate_signals()?;
        spec.pins.sort_unstable_by_key(|(s, _)| *s);
        Ok(spec)
    }
}

pub(crate) fn sai_block(id: u8) -> String {
    format!("{}{}", id.div_ceil(2), if id % 2 == 1 { 'A' } else { 'B' })
}

impl fmt::Display for BusComponentSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if matches!(self.model, BusComponentModel::St7789 { .. }) {
            f.write_str(ST7789.component)?;
        } else if self.model == BusComponentModel::Sai {
            f.write_str("audio")?;
        } else if let BusComponentModel::AudioPeer { source } = self.model {
            write!(f, "audio,source={source}")?;
        } else if self.model == BusComponentModel::CustomSpi {
            f.write_str("custom-spi")?;
        } else if self.model == BusComponentModel::CustomI2c {
            f.write_str("custom-i2c")?;
        } else {
            let (name, _) = BusComponentModel::NAMES
                .iter()
                .find(|(_, m)| *m == self.model)
                .unwrap();
            f.write_str(name)?;
        }
        if let Some(addr) = self.address {
            write!(f, "@0x{addr:02x}")?;
        }
        for &s in self.signals() {
            if let Some(pin) = self.pin(s) {
                write!(f, ",{}={pin}", s.key())?;
            }
        }
        if let BusComponentModel::St7789 {
            width,
            height,
            offset,
        } = self.model
            && ([width, height], offset) != (ST7789.glass, [0; 2])
        {
            write!(f, ",width={width},height={height}")?;
            if offset != [0; 2] {
                write!(f, ",x_offset={},y_offset={}", offset[0], offset[1])?;
            }
        }
        if let Some(id) = self.instance {
            if self.model == BusComponentModel::Sai {
                write!(f, ",sai={}", sai_block(id))?;
            } else {
                write!(f, ",{}={id}", self.bus())?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusSignalRoute {
    pub signal: String,
    pub pin: String,
    pub linked: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusComponentInfo {
    pub signals: Vec<BusSignalRoute>,
    pub index: usize,
    pub spec: BusComponentSpec,
    pub instance: String,
    pub routed: bool,
    /// All wired signals except CS were linked simultaneously at least once.
    pub ever_routed: bool,
    pub selected: Option<bool>,
}
impl BusComponentInfo {
    pub fn to_json(&self) -> String {
        use fmt::Write;
        let mut out = format!(r#"{{"index":{},"spec":""#, self.index);
        push_json_str_escaped(&mut out, &self.spec.to_string());
        out.push_str(r#"","instance":""#);
        push_json_str_escaped(&mut out, &self.instance);
        let selected = match self.selected {
            Some(true) => "true",
            Some(false) => "false",
            None => "null",
        };
        write!(
            out,
            r#"","routed":{},"everRouted":{},"selected":{selected},"signals":["#,
            self.routed, self.ever_routed
        )
        .unwrap();
        for (i, r) in self.signals.iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            out.push_str(r#"{"signal":""#);
            push_json_str_escaped(&mut out, &r.signal);
            out.push_str(r#"","pin":""#);
            push_json_str_escaped(&mut out, &r.pin);
            write!(out, r#"","linked":{},"reason":"#, r.linked).unwrap();
            if let Some(reason) = &r.reason {
                out.push('"');
                push_json_str_escaped(&mut out, reason);
                out.push('"');
            } else {
                out.push_str("null");
            }
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

#[derive(Debug)]
pub struct ResolvedComponent<P> {
    pub spec: BusComponentSpec,
    pub instance: u8,
    pub pads: Vec<(BusSignal, P)>,
}

impl<P: Copy> ResolvedComponent<P> {
    pub fn pad(&self, signal: BusSignal) -> Option<P> {
        self.pads
            .iter()
            .find(|(s, _)| *s == signal)
            .map(|(_, p)| *p)
    }
}

/// Resolve against one-based controllers for this bus. Prior components must use
/// canonical pin names so aliases cannot bypass conflict checks.
pub fn resolve_component<P: Copy + Eq>(
    spec: &BusComponentSpec,
    prior: &[(BusComponentSpec, u8)],
    instances: &[u8],
    pad: impl Fn(&str) -> Option<(P, String)>,
    route: impl Fn(P, BusSignal, u8) -> Option<String>,
    exclusive_routes: bool,
) -> Result<ResolvedComponent<P>, String> {
    // Public fields and deserialized specs need the same checks as CLI input.
    spec.validate_signals()?;
    if spec.pins.windows(2).any(|p| p[0].0 >= p[1].0)
        || spec.pins.iter().any(|(s, p)| {
            !spec.signals().contains(s) || p.is_empty() || *p != p.to_ascii_uppercase()
        })
        || spec.instance.is_some_and(|id| !(1..=8).contains(&id))
        || (spec.is_spi() && spec.address.is_some())
        || (!spec.is_spi() && !spec.address.is_some_and(|a| (0x08..=0x77).contains(&a)))
    {
        return Err("invalid component spec".into());
    }
    let mut spec = spec.clone();
    let mut pads = Vec::new();
    for (signal, name) in &mut spec.pins {
        let (pad, canonical) =
            pad(name).ok_or_else(|| format!("unknown or unbonded pin {name}"))?;
        *name = canonical;
        if pads.iter().any(|&(_, p)| p == pad) {
            return Err(format!("duplicate pin {name}"));
        }
        pads.push((*signal, pad));
    }
    let mut candidates = Vec::new();
    let mut mixed = Vec::new();
    'controller: for &n in instances {
        let mut labels = Vec::new();
        for &(signal, pad) in &pads {
            if signal == BusSignal::Cs {
                continue;
            }
            let Some(label) = route(pad, signal, n) else {
                continue 'controller;
            };
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
        // One remap field selects every pad of the controller at once (F1 AFIO).
        if exclusive_routes && labels.len() > 1 {
            mixed.push(format!(
                "{}{n} ({})",
                spec.bus().to_ascii_uppercase(),
                labels.join("/")
            ));
            continue;
        }
        candidates.push((n, labels));
    }
    let kind = spec.bus().to_ascii_uppercase();
    let id = match (spec.instance, candidates.as_slice()) {
        (_, []) if !mixed.is_empty() => {
            return Err(format!(
                "pins of {} need different routes at once in {spec}",
                mixed.join(", ")
            ));
        }
        (_, []) => return Err(format!("no matching {kind} instance for {spec}")),
        (Some(n), _) if candidates.iter().any(|(id, _)| *id == n) => n,
        (Some(n), _) => return Err(format!("{kind}{n} does not match pins in {spec}")),
        (None, [(n, _)]) => *n,
        _ => {
            let choices = candidates
                .iter()
                .map(|(id, labels)| format!("{kind}{id} ({})", labels.join("/")))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("ambiguous: {choices}; add {}=N", spec.bus()));
        }
    };
    if let BusComponentModel::AudioPeer { source } = spec.model {
        use BusSignal::*;
        let Some((master, _)) = prior
            .iter()
            .find(|(s, n)| *n == source && s.model == BusComponentModel::Audio)
        else {
            return Err("attach the I2S clock source first".into());
        };
        if spec.pin(Mck).is_some()
            || [Sdin, Sdout]
                .iter()
                .any(|&s| spec.pin(s).is_some() == master.pin(s).is_some())
        {
            return Err(
                "paired I2S requires opposite SD directions and MCK on the source only".into(),
            );
        }
    }
    check_conflicts(prior, &spec, id)?;
    Ok(ResolvedComponent {
        spec,
        instance: id,
        pads,
    })
}

pub fn check_conflicts(
    existing: &[(BusComponentSpec, u8)],
    new: &BusComponentSpec,
    new_instance: u8,
) -> Result<(), String> {
    if existing.len() >= MAX_BUS_COMPONENTS {
        return Err(format!(
            "at most {MAX_BUS_COMPONENTS} bus components allowed"
        ));
    }
    for (old, id) in existing {
        let same_bus = old.is_spi() == new.is_spi()
            && *id == new_instance
            && (old.model == BusComponentModel::Sai) == (new.model == BusComponentModel::Sai);
        if same_bus && (old.is_audio() || new.is_audio()) {
            if new.model == BusComponentModel::Sai {
                return Err(format!("SAI{} is already in use", sai_block(new_instance)));
            }
            return Err(format!("SPI/I2S{new_instance} is already in use"));
        }
        if same_bus && !new.is_spi() && old.address == new.address {
            return Err(format!("duplicate address on I2C{id}"));
        }
        for (signal, pin) in &new.pins {
            if let Some((other, _)) = old.pins.iter().find(|(_, p)| p == pin) {
                if !same_bus
                    || signal != other
                    || matches!(
                        signal,
                        BusSignal::Cs | BusSignal::Dc | BusSignal::Rst | BusSignal::Bl
                    )
                {
                    return Err(format!("pin {pin} already used by {}", other.key()));
                }
                if !new.is_spi() && new.signals().iter().any(|&s| new.pin(s) != old.pin(s)) {
                    return Err(format!("sharing {pin} requires identical scl and sda"));
                }
            }
        }
    }
    Ok(())
}

pub fn deserialize_specs<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<BusComponentSpec>, D::Error> {
    Vec::<String>::deserialize(deserializer)?
        .iter()
        .map(|s| s.parse().map_err(serde::de::Error::custom))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(s: &str) -> BusComponentSpec {
        s.parse().unwrap()
    }

    #[test]
    fn canonical_specs() {
        for name in ["spi-loopback", "spi-echo", "spi-regs", "w25q16"] {
            let s = spec(&format!("{name},spi=8,miso=pa6,sck=pa5,cs=pb6,mosi=pa7"));
            assert!(s.is_spi());
            assert_eq!(
                s.to_string(),
                format!("{name},sck=PA5,mosi=PA7,miso=PA6,cs=PB6,spi=8")
            );
            assert_eq!(spec(&s.to_string()), s);
        }
        for (name, size, page, bytes) in [
            ("24c01", 128, 8, 1),
            ("24c02", 256, 8, 1),
            ("24c32", 4096, 32, 2),
            ("24c64", 8192, 32, 2),
            ("24c128", 16384, 64, 2),
            ("24c256", 32768, 64, 2),
            ("24c512", 65536, 128, 2),
        ] {
            let s = spec(&format!("{name},sda=pb9,scl=pb8"));
            let BusComponentModel::I2cEeprom(part) = s.model else {
                panic!()
            };
            assert_eq!(
                (part.size(), part.page_size(), part.address_bytes()),
                (size, page, bytes)
            );
            assert_eq!(s.to_string(), format!("{name}@0x50,scl=PB8,sda=PB9"));
            assert_eq!(spec(&s.to_string()), s);
        }
        let s = spec(" I2C-REGS@8,sda=b,scl=a,i2c=1\n");
        assert_eq!(s.to_string(), "i2c-regs@0x08,scl=A,sda=B,i2c=1");
        assert_eq!(spec(&s.to_string()), s);
        assert_eq!(spec("24C01@0x77,scl=A,sda=B").address, Some(119));
    }

    #[test]
    fn invalid_specs() {
        for s in [
            "",
            "unknown,sck=a,miso=b",
            "24c04,scl=a,sda=b",
            "24c08,scl=a,sda=b",
            "24c16,scl=a,sda=b",
            "spi-echo@80,sck=a,miso=b",
            "i2c-regs,scl=a,sda=b",
            "24c02@7,scl=a,sda=b",
            "24c02@0x78,scl=a,sda=b",
            "24c02@,scl=a,sda=b",
            "24c02@+80,scl=a,sda=b",
            "24c02@0xgg,scl=a,sda=b",
            "24c02@80@80,scl=a,sda=b",
            "spi-regs,mosi=b",
            "spi-regs,sck=a,cs=b",
            "24c01,scl=a",
            "24c01,sda=b",
            "spi-regs,sck=a,mosi=b,foo=c",
            "spi-regs,sck=a,mosi=b,scl=c",
            "24c01,scl=a,sda=b,spi=1",
            "spi-echo,sck=a,miso=b,i2c=1",
            "24c01,scl=a,sda=b,cs=c",
            "spi-echo,sck=a,miso=b,sck=c",
            "24c01,scl=a,sda=b,i2c=1,i2c=2",
            "spi-echo,sck=a,miso=",
            "spi-echo,sck=a,miso=A",
            "24c02,scl=a,sda=A",
            "spi-echo,sck=a,miso=b,spi=0",
            "24c02,scl=a,sda=b,i2c=9",
            "24c02,scl=a,sda=b,i2c=+1",
            "spi-echo, sck=a,miso=b",
            "24c02,scl=p a,sda=b",
            "24c02,scl=a,sda=b,",
            "24c02,scl=a,sda=b=c",
        ] {
            assert!(s.parse::<BusComponentSpec>().is_err(), "{s}");
        }
    }

    fn resolve(
        component: &BusComponentSpec,
        prior: &[(BusComponentSpec, u8)],
    ) -> Result<ResolvedComponent<u8>, String> {
        resolve_with(component, prior, false)
    }

    #[test]
    fn exclusive_routes_reject_mixed_labels() {
        let mixed = spec("spi-echo,sck=A,miso=C");
        assert_eq!(resolve_with(&mixed, &[], false).unwrap().instance, 1);
        let error = resolve_with(&mixed, &[], true).unwrap_err();
        assert!(error.contains("SPI1 (AF5/AF7)"), "{error}");
        assert_eq!(
            resolve_with(&spec("spi-echo,sck=A,mosi=B,spi=1"), &[], true)
                .unwrap()
                .instance,
            1
        );
    }

    fn resolve_with(
        component: &BusComponentSpec,
        prior: &[(BusComponentSpec, u8)],
        exclusive: bool,
    ) -> Result<ResolvedComponent<u8>, String> {
        use BusSignal::*;
        resolve_component(
            component,
            prior,
            &[1, 2, 3],
            |name| match name {
                "A" | "CLK" => Some((0, "A".into())),
                "B" => Some((1, "B".into())),
                "C" => Some((2, "C".into())),
                _ => None,
            },
            |pad, signal, id| match (pad, signal, id) {
                (0, Sck, 1) | (1, Mosi, 1) => Some("AF5".into()),
                (0, Sck, 3) | (1, Mosi, 3) => Some("AF6".into()),
                (0, Scl, 2) | (1, Sda, 2) => Some("remap 1".into()),
                (2, Miso, 1) => Some("AF7".into()),
                _ => None,
            },
            exclusive,
        )
    }

    #[test]
    fn controller_selection() {
        use BusSignal::*;
        let spi = "spi-echo,sck=CLK,mosi=B,cs=C";
        assert_eq!(
            resolve(&spec(spi), &[]).unwrap_err(),
            "ambiguous: SPI1 (AF5), SPI3 (AF6); add spi=N"
        );
        let component = resolve(&spec(&format!("{spi},spi=3")), &[]).unwrap();
        assert_eq!(component.instance, 3);
        assert_eq!(component.spec.pin(Sck), Some("A"));
        assert_eq!(component.pad(Sck), Some(0));
        assert_eq!(component.pad(Cs), Some(2));
        assert_eq!(component.pad(Miso), None);
        assert_eq!(
            resolve(&spec(&format!("{spi},spi=2")), &[]).unwrap_err(),
            "SPI2 does not match pins in spi-echo,sck=A,mosi=B,cs=C,spi=2"
        );
        assert_eq!(
            resolve(&spec("spi-echo,sck=CLK,mosi=C,spi=1"), &[]).unwrap_err(),
            "no matching SPI instance for spi-echo,sck=A,mosi=C,spi=1"
        );
    }

    #[test]
    fn resolver_validates_pins_and_spec() {
        assert_eq!(
            resolve(&spec("24c02,scl=A,sda=X"), &[]).unwrap_err(),
            "unknown or unbonded pin X"
        );
        assert_eq!(
            resolve(&spec("24c02,scl=CLK,sda=A"), &[]).unwrap_err(),
            "duplicate pin A"
        );
        let mut invalid = spec("24c02,scl=A,sda=B");
        invalid.pins.reverse();
        assert_eq!(
            resolve(&invalid, &[]).unwrap_err(),
            "invalid component spec"
        );
    }

    #[test]
    fn resolver_checks_conflicts_with_canonical_pins() {
        let i2c = spec("24c02,scl=CLK,sda=B");
        let component = resolve(&i2c, &[]).unwrap();
        assert_eq!(component.instance, 2);
        assert_eq!(component.spec.instance, None);
        let prior = [(component.spec, component.instance)];
        assert_eq!(
            resolve(&i2c, &prior).unwrap_err(),
            "duplicate address on I2C2"
        );
        assert_eq!(
            resolve(&spec("spi-echo,sck=CLK,mosi=B,spi=1"), &prior).unwrap_err(),
            "pin A already used by scl"
        );
    }

    #[test]
    fn sharing() {
        let spi = spec("spi-regs,sck=a,mosi=b,cs=c");
        let i2c = spec("24c02,scl=a,sda=b");
        for (old, new, id, ok) in [
            (&spi, "spi-echo,sck=a,mosi=b", 1, true),
            (&spi, "spi-echo,sck=a,mosi=b", 2, false),
            (&spi, "spi-echo,sck=b,miso=d", 1, false),
            (&spi, "spi-echo,sck=d,miso=e,cs=c", 2, false),
            (&spi, "spi-echo,sck=c,miso=e", 1, false),
            (&spi, "spi-echo,sck=d,miso=e,cs=b", 1, false),
            (&spi, "24c02,scl=a,sda=d", 1, false),
            (&i2c, "spi-echo,sck=d,miso=b", 2, false),
            (&i2c, "24c02@81,scl=a,sda=b", 1, true),
            (&i2c, "24c02@81,scl=a,sda=b", 2, false),
            (&i2c, "24c02@81,scl=a,sda=c", 1, false),
            (&i2c, "24c02@81,scl=b,sda=a", 1, false),
            (&i2c, "24c02,scl=c,sda=d", 1, false),
            (&i2c, "24c02,scl=c,sda=d", 2, true),
        ] {
            assert_eq!(
                check_conflicts(&[(old.clone(), 1)], &spec(new), id).is_ok(),
                ok,
                "{new}"
            );
        }
        let shared = spec("spi-loopback,sck=a,miso=b");
        let full = vec![(shared.clone(), 1); MAX_BUS_COMPONENTS];
        assert!(check_conflicts(&full[..7], &shared, 1).is_ok());
        assert!(check_conflicts(&full, &shared, 1).is_err());
    }

    #[test]
    fn bridge_json() {
        let info = BusComponentInfo {
            signals: vec![],
            index: 0,
            spec: spec("24c02,scl=a,sda=b"),
            instance: "I2C\"1".into(),
            routed: false,
            ever_routed: true,
            selected: None,
        };
        assert_eq!(
            info.to_json(),
            r#"{"index":0,"spec":"24c02@0x50,scl=A,sda=B","instance":"I2C\"1","routed":false,"everRouted":true,"selected":null,"signals":[]}"#
        );
    }
}

#[test]
fn display_spec_roundtrip() {
    let s = "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21";
    for suffix in [
        "",
        ",width=240,height=240",
        ",height=320,width=200",
        ",height=135,y_offset=53",
        ",height=280,y_offset=20",
        ",width=135,x_offset=52",
    ] {
        let spec: BusComponentSpec = format!("{s}{suffix}").parse().unwrap();
        assert_eq!(spec.to_string().parse::<BusComponentSpec>().unwrap(), spec);
    }
    for suffix in [
        ",width=241",
        ",height=0",
        ",width=1,width=2",
        ",miso=GP3",
        ",x_offset=1",
        ",y_offset=81",
        ",y_offset=65535",
        ",x_offset=0,x_offset=0",
    ] {
        assert!(format!("{s}{suffix}").parse::<BusComponentSpec>().is_err());
    }
}
