//! Construction-time variant and errata resolution.
use serde::Deserialize;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ChipVariant {
    pub mcu: &'static str,
    pub revision: &'static str,
    pub package: &'static str,
}

pub struct ErrataRegistry {
    pub mcu: &'static str,
    pub revisions: &'static [&'static str],
    pub packages: &'static [&'static str],
    pub default: ChipVariant,
    pub table: &'static [ErratumInfo],
}
/// A variant and its bit mask, bound to the table that defines the bit positions.
#[derive(Clone, Copy)]
pub struct ResolvedErrata {
    registry: &'static ErrataRegistry,
    variant: ChipVariant,
    set: ErrataSet,
}

impl ResolvedErrata {
    pub fn variant(self) -> ChipVariant {
        self.variant
    }
    pub fn set(self) -> ErrataSet {
        self.set
    }
    pub fn for_registry(
        self,
        registry: &'static ErrataRegistry,
    ) -> Result<(ChipVariant, ErrataSet), ErrataError> {
        if !std::ptr::eq(self.registry, registry) {
            return Err(ErrataError::InvalidSyntax(format!(
                "expected {} errata registry",
                registry.mcu
            )));
        }
        Ok((self.variant, self.set))
    }
}

impl ErrataRegistry {
    pub fn configure(&'static self, config: &ErrataConfig) -> Result<ResolvedErrata, ErrataError> {
        Ok(ResolvedErrata {
            registry: self,
            variant: config.variant,
            set: self.resolve(config)?,
        })
    }
    pub fn variant(&self, revision: &str, package: &str) -> Result<ChipVariant, ErrataError> {
        let revision = self
            .revisions
            .iter()
            .find(|s| s.eq_ignore_ascii_case(revision))
            .ok_or_else(|| {
                ErrataError::InvalidSyntax(format!(
                    "revision {revision} incompatible with {} (choose {})",
                    self.mcu,
                    self.revisions.join(", ")
                ))
            })?;
        let package = self
            .packages
            .iter()
            .find(|s| s.eq_ignore_ascii_case(package))
            .ok_or_else(|| {
                ErrataError::InvalidSyntax(format!(
                    "package {package} incompatible with {} (choose {})",
                    self.mcu,
                    self.packages.join(", ")
                ))
            })?;
        Ok(ChipVariant {
            mcu: self.mcu,
            revision,
            package,
        })
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        &self,
        d: D,
    ) -> Result<ChipVariant, D::Error> {
        let (mcu, revision, package) = <(&str, &str, &str)>::deserialize(d)?;
        if mcu != self.mcu {
            return Err(serde::de::Error::custom("wrong MCU"));
        }
        self.variant(revision, package)
            .map_err(serde::de::Error::custom)
    }
    pub fn decode(&self, bytes: &[u8]) -> Result<(ChipVariant, ErrataSet), String> {
        let mut d = postcard::Deserializer::from_bytes(bytes);
        let v = self.deserialize(&mut d).map_err(|e| e.to_string())?;
        let set = ErrataSet::deserialize(&mut d).map_err(|e| e.to_string())?;
        if self
            .resolve(&set.config(v, self.table))
            .map_err(|e| e.to_string())?
            != set
            || postcard::to_allocvec(&(v, set)).map_err(|e| e.to_string())? != bytes
        {
            return Err("invalid variant header".into());
        }
        Ok((v, set))
    }
    pub fn resolve(&self, config: &ErrataConfig) -> Result<ErrataSet, ErrataError> {
        let v = config.variant;
        if self.variant(v.revision, v.package)? != v {
            return Err(ErrataError::InvalidSyntax(
                "wrong MCU or noncanonical variant".into(),
            ));
        }
        ErrataSet::resolve(config, self.table)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ErrataError {
    #[error("{id} belongs to another chip family than {mcu}")]
    WrongFamily { id: String, mcu: &'static str },
    #[error("unknown erratum {0}")]
    UnknownId(String),
    #[error("duplicate override for {0}")]
    DuplicateOverride(String),
    #[error("{id} is not modelled ({reason}), it can only be forced off")]
    NotModelled { id: String, reason: &'static str },
    #[error("{0} depends on the mask ROM image and cannot be overridden")]
    MaskRom(String),
    #[error("invalid errata syntax: {0}")]
    InvalidSyntax(String),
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
    NeedsRom,
    Partial(&'static str),
    NotModelled(&'static str),
}
#[derive(Debug, Clone, Copy)]
/// Conditions under which a datasheet erratum applies by default.
pub struct Affects {
    pub revisions: &'static [&'static str],
    pub package: Option<&'static str>,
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
        self.affects.revisions.contains(&variant.revision)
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
#[derive(Debug, Clone)]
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
        if table.len() > 64 {
            return Err(ErrataError::InvalidSyntax("more than 64 errata".into()));
        }
        let family = &format!("{}-", config.variant.mcu);
        if let Some(entry) = table.iter().find(|e| !e.id.starts_with(family)) {
            return Err(ErrataError::WrongFamily {
                id: entry.id.into(),
                mcu: config.variant.mcu,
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
                    mcu: config.variant.mcu,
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
            if table[i].model == ModelStatus::NeedsRom {
                return Err(ErrataError::MaskRom(override_.id.clone()));
            }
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
