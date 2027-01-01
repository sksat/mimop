use mimop::board::MmioPolicy;
use mimop::components::component::ComponentSpec;

#[derive(Clone)]
pub enum WebBootRom {
    Rp2040(mimop_rp2040::bootrom::BootRom),
    Rp2350(mimop_rp2350::bootrom::BootRom),
}

#[derive(Clone, Default)]
pub struct SessionConfig {
    pub mmio: MmioPolicy,
    pub components: Vec<ComponentSpec>,
    pub boot_rom: Option<WebBootRom>,
    pub fixed_sys_clock: bool,
}

#[derive(Debug)]
pub struct BootRomInfo {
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
    pub fn stepping(&self) -> &'static str {
        match self {
            Self::Rp2040(rom) => match rom.version() {
                1 => "B0",
                2 => "B1",
                _ => "B2",
            },
            Self::Rp2350(rom) => match rom.version() {
                2 => "A2",
                3 => "A3",
                _ => "A4",
            },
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
            stepping: self.stepping(),
        }
    }
    pub fn to_json(&self) -> String {
        self.info().to_json()
    }
}
