//! Construction-time RP-family variant and errata resolution.

use std::fmt;
use std::str::FromStr;

/// RP2040 silicon stepping, which also selects its boot ROM revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Rp2040Stepping {
    B0,
    B1,
    B2,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// RP2350 silicon stepping, which also selects its boot ROM revision.
pub enum Rp2350Stepping {
    A2,
    A3,
    A4,
}
/// A chip stepping, distinct from the numeric CHIP_ID revision and ROM version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Stepping {
    Rp2040(Rp2040Stepping),
    Rp2350(Rp2350Stepping),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Package used to select package-specific defects.
pub enum Package {
    Qfn56,
    Qfn60,
    Qfn80,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// The physical variant whose errata defaults are selected at construction.
pub struct ChipVariant {
    pub stepping: Stepping,
    pub package: Package,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ErrataError {
    InvalidPackage {
        package: Package,
        stepping: Stepping,
    },
    WrongFamily {
        id: String,
        stepping: Stepping,
    },
    UnknownId(String),
    DuplicateOverride(String),
    NotModelled {
        id: String,
        reason: &'static str,
    },
    InvalidSyntax(String),
}

impl fmt::Display for ErrataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPackage { package, stepping } => write!(
                f,
                "package {package} is not valid for {}",
                match stepping {
                    Stepping::Rp2040(_) => "RP2040",
                    Stepping::Rp2350(_) => "RP2350",
                }
            ),
            Self::WrongFamily { id, stepping } => {
                write!(f, "{id} belongs to another chip family than {stepping}")
            }
            Self::UnknownId(id) => write!(f, "unknown erratum {id}"),
            Self::DuplicateOverride(id) => write!(f, "duplicate override for {id}"),
            Self::NotModelled { id, reason } => write!(
                f,
                "{id} is not modelled ({reason}), it can only be forced off"
            ),
            Self::InvalidSyntax(value) => write!(f, "invalid errata syntax: {value}"),
        }
    }
}
impl std::error::Error for ErrataError {}

impl fmt::Display for Package {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Qfn56 => "QFN56",
            Self::Qfn60 => "QFN60",
            Self::Qfn80 => "QFN80",
        })
    }
}
impl fmt::Display for Stepping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rp2040(step) => write!(f, "RP2040 {step:?}"),
            Self::Rp2350(step) => write!(f, "RP2350 {step:?}"),
        }
    }
}

impl ChipVariant {
    pub fn new(stepping: Stepping, package: Package) -> Result<Self, ErrataError> {
        match (stepping, package) {
            (Stepping::Rp2040(_), Package::Qfn56)
            | (Stepping::Rp2350(_), Package::Qfn60 | Package::Qfn80) => {
                Ok(Self { stepping, package })
            }
            _ => Err(ErrataError::InvalidPackage { package, stepping }),
        }
    }
    pub const fn rp2040_default() -> Self {
        Self {
            stepping: Stepping::Rp2040(Rp2040Stepping::B2),
            package: Package::Qfn56,
        }
    }
    pub const fn rp2350_default() -> Self {
        Self {
            stepping: Stepping::Rp2350(Rp2350Stepping::A4),
            package: Package::Qfn60,
        }
    }
    pub const fn chip_revision(self) -> u8 {
        match self.stepping {
            Stepping::Rp2040(Rp2040Stepping::B0 | Rp2040Stepping::B1) => 1,
            Stepping::Rp2040(Rp2040Stepping::B2) => 2,
            Stepping::Rp2350(Rp2350Stepping::A2) => 2,
            Stepping::Rp2350(_) => 3,
        }
    }
    // Appendix C identifies A3/A4 ROM bytes; A2's byte is undocumented, so use 2.
    pub const fn bootrom_version(self) -> u8 {
        match self.stepping {
            Stepping::Rp2040(Rp2040Stepping::B0) => 1,
            Stepping::Rp2040(Rp2040Stepping::B1) => 2,
            Stepping::Rp2040(Rp2040Stepping::B2) => 3,
            Stepping::Rp2350(Rp2350Stepping::A2) => 2,
            Stepping::Rp2350(Rp2350Stepping::A3) => 3,
            Stepping::Rp2350(Rp2350Stepping::A4) => 4,
        }
    }
}

impl FromStr for Stepping {
    type Err = ErrataError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_uppercase().as_str() {
            "B0" => Ok(Self::Rp2040(Rp2040Stepping::B0)),
            "B1" => Ok(Self::Rp2040(Rp2040Stepping::B1)),
            "B2" => Ok(Self::Rp2040(Rp2040Stepping::B2)),
            "A2" => Ok(Self::Rp2350(Rp2350Stepping::A2)),
            "A3" => Ok(Self::Rp2350(Rp2350Stepping::A3)),
            "A4" => Ok(Self::Rp2350(Rp2350Stepping::A4)),
            _ => Err(ErrataError::InvalidSyntax(s.into())),
        }
    }
}
impl FromStr for Package {
    type Err = ErrataError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "qfn56" => Ok(Self::Qfn56),
            "qfn60" => Ok(Self::Qfn60),
            "qfn80" => Ok(Self::Qfn80),
            _ => Err(ErrataError::InvalidSyntax(s.into())),
        }
    }
}

/// Whether the defect is in fabricated hardware or the mask ROM program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DefectKind {
    Silicon,
    Bootrom,
}
/// ForceOn is supported for Modelled and Partial entries; ForceOff selects the documented erratum-free behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ModelStatus {
    Modelled,
    Partial(&'static str),
    NotModelled(&'static str),
}
#[derive(Debug, Clone, Copy)]
/// Conditions under which a datasheet erratum applies by default.
pub struct Affects {
    pub steppings: &'static [Stepping],
    pub package: Option<Package>,
    pub kind: DefectKind,
}
#[derive(Debug, Clone, Copy)]
/// One datasheet entry and the emulator's ability to reproduce it.
pub struct ErratumInfo {
    pub id: &'static str,
    pub summary: &'static str,
    pub affects: Affects,
    pub source: &'static str,
    pub fixed_by: &'static str,
    pub model: ModelStatus,
}
impl ErratumInfo {
    /// Whether this physical variant has the documented defect by default.
    pub fn applies_to(&self, variant: ChipVariant) -> bool {
        self.affects.steppings.contains(&variant.stepping)
            && self
                .affects
                .package
                .is_none_or(|package| package == variant.package)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Bit position in the owning SoC's ERRATA table.
pub struct ErratumIndex(pub u8);
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// ForceOff selects documented erratum-free behaviour even on affected steppings.
pub enum Override {
    ForceOn,
    ForceOff,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ErratumOverride {
    pub id: String,
    pub action: Override,
}
impl FromStr for ErratumOverride {
    type Err = ErrataError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (id, action) = s
            .split_once('=')
            .ok_or_else(|| ErrataError::InvalidSyntax(s.into()))?;
        let action = match action {
            "on" => Override::ForceOn,
            "off" => Override::ForceOff,
            _ => return Err(ErrataError::InvalidSyntax(s.into())),
        };
        Ok(Self {
            id: id.into(),
            action,
        })
    }
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ErrataConfig {
    pub variant: ChipVariant,
    pub overrides: Vec<ErratumOverride>,
}
impl ErrataConfig {
    pub fn new(variant: ChipVariant) -> Self {
        Self {
            variant,
            overrides: vec![],
        }
    }
    pub fn with_override(mut self, id: impl Into<String>, action: Override) -> Self {
        self.overrides.push(ErratumOverride {
            id: id.into(),
            action,
        });
        self
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ErrataSet(u64);
impl ErrataSet {
    pub const fn has(self, index: ErratumIndex) -> bool {
        self.0 & (1_u64 << index.0) != 0
    }
    pub fn config(self, variant: ChipVariant, table: &[ErratumInfo]) -> ErrataConfig {
        let mut config = ErrataConfig::new(variant);
        for (i, entry) in table.iter().enumerate() {
            let default = entry.applies_to(variant);
            let actual = self.has(ErratumIndex(i as u8));
            if actual != default {
                config = config.with_override(
                    entry.id,
                    if actual {
                        Override::ForceOn
                    } else {
                        Override::ForceOff
                    },
                );
            }
        }
        config
    }
    pub fn resolve(config: &ErrataConfig, table: &[ErratumInfo]) -> Result<Self, ErrataError> {
        ChipVariant::new(config.variant.stepping, config.variant.package)?;
        let family = match config.variant.stepping {
            Stepping::Rp2040(_) => "RP2040-",
            Stepping::Rp2350(_) => "RP2350-",
        };
        if let Some(entry) = table.iter().find(|e| !e.id.starts_with(family)) {
            return Err(ErrataError::WrongFamily {
                id: entry.id.into(),
                stepping: config.variant.stepping,
            });
        }
        let mut bits = 0_u64;
        for (i, e) in table.iter().enumerate() {
            if e.applies_to(config.variant) {
                bits |= 1 << i;
            }
        }
        let mut seen = 0_u64;
        for override_ in &config.overrides {
            if !override_.id.starts_with(family) {
                return Err(ErrataError::WrongFamily {
                    id: override_.id.clone(),
                    stepping: config.variant.stepping,
                });
            }
            let i = table
                .iter()
                .position(|e| e.id == override_.id)
                .ok_or_else(|| ErrataError::UnknownId(override_.id.clone()))?;
            let mask = 1_u64 << i;
            if seen & mask != 0 {
                return Err(ErrataError::DuplicateOverride(override_.id.clone()));
            }
            seen |= mask;
            match override_.action {
                Override::ForceOn => {
                    if let ModelStatus::NotModelled(reason) = table[i].model {
                        return Err(ErrataError::NotModelled {
                            id: override_.id.clone(),
                            reason,
                        });
                    }
                    bits |= mask;
                }
                Override::ForceOff => bits &= !mask,
            }
        }
        Ok(Self(bits))
    }
}
