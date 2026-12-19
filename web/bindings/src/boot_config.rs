use essiun_core::board::MmioPolicy;
use essiun_core::bus_device::BusDeviceSpec;
use essiun_rp_common::errata::{Rp2040Stepping, Rp2350Stepping, Stepping};

#[derive(Clone)]
pub(crate) enum WebBootRom {
    Rp2040(essiun_rp2040::bootrom::BootRom),
    Rp2350(essiun_rp2350::bootrom::BootRom),
}

#[derive(Clone, Default)]
pub(crate) struct SessionConfig {
    pub mmio: MmioPolicy,
    pub devices: Vec<BusDeviceSpec>,
    pub boot_rom: Option<WebBootRom>,
}

pub(crate) fn stepping_name(stepping: Stepping) -> &'static str {
    match stepping {
        Stepping::Rp2040(Rp2040Stepping::B0) => "B0",
        Stepping::Rp2040(Rp2040Stepping::B1) => "B1",
        Stepping::Rp2040(Rp2040Stepping::B2) => "B2",
        Stepping::Rp2350(Rp2350Stepping::A2) => "A2",
        Stepping::Rp2350(Rp2350Stepping::A3) => "A3",
        Stepping::Rp2350(Rp2350Stepping::A4) => "A4",
    }
}

#[derive(Debug)]
pub(crate) struct BootRomInfo {
    pub soc: &'static str,
    pub sha256_hex: String,
    pub known: Option<&'static str>,
    pub version: u8,
    pub stepping: &'static str,
}

impl BootRomInfo {
    pub fn to_json(&self) -> String {
        let known = self
            .known
            .map_or_else(|| "null".to_owned(), |name| format!("\"{name}\""));
        format!(
            "{{\"soc\":\"{}\",\"sha256\":\"{}\",\"known\":{},\"version\":{},\"stepping\":\"{}\"}}",
            self.soc, self.sha256_hex, known, self.version, self.stepping
        )
    }
}

impl WebBootRom {
    pub fn version(&self) -> u8 {
        match self {
            Self::Rp2040(rom) => rom.version(),
            Self::Rp2350(rom) => rom.version(),
        }
    }
    pub fn stepping(&self) -> Stepping {
        match self {
            Self::Rp2040(rom) => Stepping::Rp2040(match rom.version() {
                1 => Rp2040Stepping::B0,
                2 => Rp2040Stepping::B1,
                _ => Rp2040Stepping::B2,
            }),
            Self::Rp2350(rom) => Stepping::Rp2350(match rom.version() {
                2 => Rp2350Stepping::A2,
                3 => Rp2350Stepping::A3,
                _ => Rp2350Stepping::A4,
            }),
        }
    }
    pub fn sha256_hex(&self) -> &str {
        match self {
            Self::Rp2040(rom) => rom.sha256_hex(),
            Self::Rp2350(rom) => rom.sha256_hex(),
        }
    }
    pub fn known(&self) -> Option<&'static str> {
        match self {
            Self::Rp2040(rom) => rom.identify().map(|known| known.name),
            Self::Rp2350(rom) => rom.identify().map(|known| known.name),
        }
    }
    pub fn soc(&self) -> &'static str {
        match self {
            Self::Rp2040(_) => "rp2040",
            Self::Rp2350(_) => "rp2350",
        }
    }
    pub fn info(&self) -> BootRomInfo {
        BootRomInfo {
            soc: self.soc(),
            sha256_hex: self.sha256_hex().to_owned(),
            known: self.known(),
            version: self.version(),
            stepping: stepping_name(self.stepping()),
        }
    }
    pub fn to_json(&self) -> String {
        self.info().to_json()
    }
}
