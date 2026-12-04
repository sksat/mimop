//! RP2040 errata configuration. A later generic errata mechanism can absorb this small registry.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rp2040Revision {
    B0,
    B1,
    B2,
}

pub const MODELLED_REVISION: Rp2040Revision = Rp2040Revision::B2;

#[derive(Debug, Clone, Copy)]
pub struct Erratum {
    pub id: &'static str,
    pub summary: &'static str,
    pub affects: &'static [Rp2040Revision],
    pub reference: &'static str,
}

pub const RP2040_E1: Erratum = Erratum {
    id: "RP2040-E1",
    summary: "Watchdog count is decremented twice per tick",
    affects: &[Rp2040Revision::B0, Rp2040Revision::B1, Rp2040Revision::B2],
    reference: "RP2040 datasheet B.6.1, §4.7.3",
};

pub const ERRATA: &[Erratum] = &[RP2040_E1];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrataSet(u64);

impl ErrataSet {
    pub fn default_for(rev: Rp2040Revision) -> Self {
        let mut bits = 0;
        for (index, erratum) in ERRATA.iter().enumerate() {
            if erratum.affects.contains(&rev) {
                bits |= 1 << index;
            }
        }
        Self(bits)
    }

    fn index(erratum: &Erratum) -> Option<usize> {
        ERRATA.iter().position(|entry| entry.id == erratum.id)
    }

    pub fn is_enabled(&self, erratum: &Erratum) -> bool {
        Self::index(erratum).is_some_and(|index| self.0 & (1 << index) != 0)
    }

    pub fn set_enabled(&mut self, erratum: &Erratum, enabled: bool) {
        if let Some(index) = Self::index(erratum) {
            if enabled {
                self.0 |= 1 << index;
            } else {
                self.0 &= !(1 << index);
            }
        }
    }

    pub fn enabled(&self) -> impl Iterator<Item = &Erratum> {
        ERRATA.iter().filter(|erratum| self.is_enabled(erratum))
    }
}

impl Default for ErrataSet {
    fn default() -> Self {
        Self::default_for(MODELLED_REVISION)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_defaults_and_toggle() {
        for rev in [Rp2040Revision::B0, Rp2040Revision::B1, Rp2040Revision::B2] {
            let mut set = ErrataSet::default_for(rev);
            assert_eq!(
                set.enabled().map(|e| e.id).collect::<Vec<_>>(),
                vec!["RP2040-E1"]
            );
            set.set_enabled(&RP2040_E1, false);
            assert!(!set.is_enabled(&RP2040_E1));
            set.set_enabled(&RP2040_E1, true);
            assert!(set.is_enabled(&RP2040_E1));
        }
    }
}
