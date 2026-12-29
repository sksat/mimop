//! RP2040 datasheet errata registry.
use mimop_rp_common::errata::{
    Affects, DefectKind, ErratumIndex, ErratumInfo, ModelStatus, Rp2040Stepping, Stepping,
};

pub use mimop_rp_common::errata::{ChipVariant, ErrataConfig, ErrataError, ErrataSet, Override};
pub const RP2040_E1: ErratumIndex = ErratumIndex(0);
pub const RP2040_E2: ErratumIndex = ErratumIndex(1);
pub const RP2040_E3: ErratumIndex = ErratumIndex(2);
pub const RP2040_E4: ErratumIndex = ErratumIndex(3);
pub const RP2040_E5: ErratumIndex = ErratumIndex(4);
pub const RP2040_E6: ErratumIndex = ErratumIndex(5);
pub const RP2040_E7: ErratumIndex = ErratumIndex(6);
pub const RP2040_E8: ErratumIndex = ErratumIndex(7);
pub const RP2040_E9: ErratumIndex = ErratumIndex(8);
pub const RP2040_E10: ErratumIndex = ErratumIndex(9);
pub const RP2040_E11: ErratumIndex = ErratumIndex(10);
pub const RP2040_E12: ErratumIndex = ErratumIndex(11);
pub const RP2040_E13: ErratumIndex = ErratumIndex(12);
pub const RP2040_E14: ErratumIndex = ErratumIndex(13);
pub const RP2040_E15: ErratumIndex = ErratumIndex(14);
pub const RP2040_E16: ErratumIndex = ErratumIndex(15);

pub const ERRATA: &[ErratumInfo] = &[
    ErratumInfo {
        id: "RP2040-E1",
        summary: "Watchdog count is decremented twice per tick.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.6.1",
        fixed_by: "Documentation, Software",
        model: ModelStatus::Modelled,
    },
    ErratumInfo {
        id: "RP2040-E2",
        summary: "USB device endpoint abort is not cleared.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.5.1",
        fixed_by: "RP2040B2",
        model: ModelStatus::NotModelled("USB erratum is not emulated"),
    },
    ErratumInfo {
        id: "RP2040-E3",
        summary: "USB host: interrupt endpoint buffer done flag can be set with incorrect buffer select.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.5.2",
        fixed_by: "Software",
        model: ModelStatus::NotModelled("USB erratum is not emulated"),
    },
    ErratumInfo {
        id: "RP2040-E4",
        summary: "USB host writes to upper half of buffer status in single buffered mode.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.5.3",
        fixed_by: "Software",
        model: ModelStatus::NotModelled("USB erratum is not emulated"),
    },
    ErratumInfo {
        id: "RP2040-E5",
        summary: "USB device fails to exit RESET state on busy USB bus.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.5.4",
        fixed_by: "RP2040B2. Software workaround on RP2040B0, RP2040B1. The workaround isn’t present in the USB mass storage code in the bootrom. The software workaround requires use of GPIO15 during USB bus reset.",
        model: ModelStatus::NotModelled("USB erratum is not emulated"),
    },
    ErratumInfo {
        id: "RP2040-E6",
        summary: "GPIO digital inputs not disabled for ADC pins by default",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
            ],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2040 datasheet B.4.1",
        fixed_by: "RP2040B2 bootrom. Fixed on RP2040B0 and RP2040B1 in Pico SDK. Custom user code should disable these inputs early on.",
        model: ModelStatus::NotModelled("boot ROM is HLE (bootrom image not executed)"),
    },
    ErratumInfo {
        id: "RP2040-E7",
        summary: "ROSC and XOSC COUNT registers are unreliable",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.2.1",
        fixed_by: "Not fixed, do not use. These registers are not used by the C SDK.",
        model: ModelStatus::NotModelled("ROSC/XOSC COUNT has no documented wrong value"),
    },
    ErratumInfo {
        id: "RP2040-E8",
        summary: "Race condition when aborting an XIP DMA stream and immediately starting a new stream",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.7.1",
        fixed_by: "Documentation, Software",
        model: ModelStatus::NotModelled("XIP stream FIFO not emulated"),
    },
    ErratumInfo {
        id: "RP2040-E9",
        summary: "ROM bootloader cannot boot directly into XIP cache-as-SRAM",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2040 datasheet B.1.1",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled(
            "boot ROM is HLE and XIP cache-as-SRAM boot is not emulated",
        ),
    },
    ErratumInfo {
        id: "RP2040-E10",
        summary: "BADWRITE field in ROSC STATUS register is unreliable",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.2.2",
        fixed_by: "Not fixed, do not use. This field is not used by the C SDK.",
        model: ModelStatus::NotModelled("ROSC STATUS.BADWRITE has no documented wrong value"),
    },
    ErratumInfo {
        id: "RP2040-E11",
        summary: "DNL error peaks in ADC",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.4.2",
        fixed_by: "Not fixed.",
        model: ModelStatus::NotModelled("analog ADC non-linearity not emulated"),
    },
    ErratumInfo {
        id: "RP2040-E12",
        summary: "Reading DMA WRITE_ADDR and READ_ADDR registers when an address-wrapping or non-incrementing transfer sequence is in progress gives wrong values",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.3.1",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("DMA has no in-flight transfers / READ_ADDR pipeline"),
    },
    ErratumInfo {
        id: "RP2040-E13",
        summary: "After aborting a channel, the ABORT status clears prematurely, and an interrupt may be asserted",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.3.2",
        fixed_by: "Software",
        model: ModelStatus::NotModelled(
            "CHAN_ABORT has a one-cycle window, but premature ABORT clear and spurious IRQ are not reproduced",
        ),
    },
    ErratumInfo {
        id: "RP2040-E14",
        summary: "Sparse or mis-aligned flash-binary UF2 may not be written to flash correctly by the UF2 bootloader",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2040 datasheet B.1.2",
        fixed_by: "Documentation, Software",
        model: ModelStatus::NotModelled("boot ROM UF2 writer is HLE"),
    },
    ErratumInfo {
        id: "RP2040-E15",
        summary: "USB Device controller will hang if certain bus errors occur during an IN transfer.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.5.5",
        fixed_by: "Documentation, Software",
        model: ModelStatus::NotModelled("USB erratum is not emulated"),
    },
    ErratumInfo {
        id: "RP2040-E16",
        summary: "Inadequate synchronisation of USB status signals",
        affects: Affects {
            steppings: &[
                Stepping::Rp2040(Rp2040Stepping::B0),
                Stepping::Rp2040(Rp2040Stepping::B1),
                Stepping::Rp2040(Rp2040Stepping::B2),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2040 datasheet B.5.6",
        fixed_by: "Documentation, Software. Not fixed in the RP2040 bootrom.",
        model: ModelStatus::NotModelled("USB erratum is not emulated"),
    },
];

const _: () = assert!(ERRATA.len() <= 64);

#[cfg(test)]
mod tests {
    use super::*;
    use mimop_rp_common::errata::{Package, Rp2040Stepping, Stepping};
    #[test]
    fn every_index_names_exactly_one_entry() {
        let indices = [
            (RP2040_E9, "RP2040-E9"),
            (RP2040_E14, "RP2040-E14"),
            (RP2040_E7, "RP2040-E7"),
            (RP2040_E10, "RP2040-E10"),
            (RP2040_E12, "RP2040-E12"),
            (RP2040_E13, "RP2040-E13"),
            (RP2040_E6, "RP2040-E6"),
            (RP2040_E11, "RP2040-E11"),
            (RP2040_E2, "RP2040-E2"),
            (RP2040_E3, "RP2040-E3"),
            (RP2040_E4, "RP2040-E4"),
            (RP2040_E5, "RP2040-E5"),
            (RP2040_E15, "RP2040-E15"),
            (RP2040_E16, "RP2040-E16"),
            (RP2040_E1, "RP2040-E1"),
            (RP2040_E8, "RP2040-E8"),
        ];
        assert_eq!(indices.len(), ERRATA.len());
        let mut seen = std::collections::HashSet::new();
        for (index, id) in indices {
            assert_eq!(ERRATA[index.0 as usize].id, id);
            assert!(seen.insert(index.0));
        }
    }

    #[test]
    fn registry_and_resolution() {
        assert_eq!(ERRATA.len(), 16);
        let mut ids = std::collections::HashSet::new();
        for entry in ERRATA {
            assert!(ids.insert(entry.id));
            assert!(entry.id.starts_with("RP2040-"));
            assert!(!entry.affects.steppings.is_empty());
            if matches!(entry.model, ModelStatus::Modelled) {
                assert_eq!(entry.id, "RP2040-E1");
            }
        }
        for (step, affected) in [
            (Rp2040Stepping::B0, true),
            (Rp2040Stepping::B1, true),
            (Rp2040Stepping::B2, false),
        ] {
            let variant = ChipVariant::new(Stepping::Rp2040(step), Package::Qfn56).unwrap();
            assert_eq!(ERRATA[RP2040_E2.0 as usize].applies_to(variant), affected);
            let set = ErrataSet::resolve(&ErrataConfig::new(variant), ERRATA).unwrap();
            assert_eq!(set.has(RP2040_E2), affected);
            assert_eq!(set.has(RP2040_E6), affected);
            assert!(set.has(RP2040_E1));
        }
        let c = ErrataConfig::new(ChipVariant::rp2040_default());
        assert!(matches!(
            ErrataSet::resolve(
                &c.clone().with_override("RP2040-E99", Override::ForceOff),
                ERRATA
            ),
            Err(ErrataError::UnknownId(_))
        ));
        assert!(matches!(
            ErrataSet::resolve(
                &c.clone().with_override("RP2350-E2", Override::ForceOff),
                ERRATA
            ),
            Err(ErrataError::WrongFamily { .. })
        ));
        assert!(matches!(
            ErrataSet::resolve(
                &c.clone()
                    .with_override("RP2040-E1", Override::ForceOff)
                    .with_override("RP2040-E1", Override::ForceOn),
                ERRATA
            ),
            Err(ErrataError::DuplicateOverride(_))
        ));
        assert!(matches!(
            ErrataSet::resolve(&c.with_override("RP2040-E2", Override::ForceOn), ERRATA),
            Err(ErrataError::NotModelled { .. })
        ));
    }

    #[test]
    fn resolved_set_round_trips_through_config() {
        for (stepping, overrides) in [
            (Rp2040Stepping::B2, vec![]),
            (Rp2040Stepping::B0, vec![("RP2040-E1", Override::ForceOff)]),
        ] {
            let variant = ChipVariant::new(Stepping::Rp2040(stepping), Package::Qfn56).unwrap();
            let mut config = ErrataConfig::new(variant);
            for (id, action) in overrides {
                config = config.with_override(id, action);
            }
            let set = ErrataSet::resolve(&config, ERRATA).unwrap();
            assert_eq!(
                ErrataSet::resolve(&set.config(variant, ERRATA), ERRATA).unwrap(),
                set
            );
        }
    }
}
