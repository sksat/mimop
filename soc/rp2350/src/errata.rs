//! RP2350 datasheet errata registry.
use mimop_rp_common::errata::{
    Affects, DefectKind, ErratumIndex, ErratumInfo, ModelStatus, Package, Rp2350Stepping, Stepping,
};

pub use mimop_rp_common::errata::{ChipVariant, ErrataConfig, ErrataError, ErrataSet, Override};
pub fn hazard3_config(hartid: u32, errata: &ErrataSet) -> mimop_riscv::hazard3::Hazard3Config {
    let mut config = mimop_riscv::hazard3::Hazard3Config::rp2350(hartid);
    config.pmp_standard_permissions = !errata.has(RP2350_E6);
    config
}
pub const RP2350_E1: ErratumIndex = ErratumIndex(0);
pub const RP2350_E2: ErratumIndex = ErratumIndex(1);
pub const RP2350_E3: ErratumIndex = ErratumIndex(2);
pub const RP2350_E4: ErratumIndex = ErratumIndex(3);
pub const RP2350_E5: ErratumIndex = ErratumIndex(4);
pub const RP2350_E6: ErratumIndex = ErratumIndex(5);
pub const RP2350_E7: ErratumIndex = ErratumIndex(6);
pub const RP2350_E8: ErratumIndex = ErratumIndex(7);
pub const RP2350_E9: ErratumIndex = ErratumIndex(8);
pub const RP2350_E10: ErratumIndex = ErratumIndex(9);
pub const RP2350_E11: ErratumIndex = ErratumIndex(10);
pub const RP2350_E12: ErratumIndex = ErratumIndex(11);
pub const RP2350_E13: ErratumIndex = ErratumIndex(12);
pub const RP2350_E14: ErratumIndex = ErratumIndex(13);
pub const RP2350_E15: ErratumIndex = ErratumIndex(14);
pub const RP2350_E16: ErratumIndex = ErratumIndex(15);
pub const RP2350_E17: ErratumIndex = ErratumIndex(16);
pub const RP2350_E18: ErratumIndex = ErratumIndex(17);
pub const RP2350_E19: ErratumIndex = ErratumIndex(18);
pub const RP2350_E20: ErratumIndex = ErratumIndex(19);
pub const RP2350_E21: ErratumIndex = ErratumIndex(20);
pub const RP2350_E22: ErratumIndex = ErratumIndex(21);
pub const RP2350_E23: ErratumIndex = ErratumIndex(22);
pub const RP2350_E24: ErratumIndex = ErratumIndex(23);
pub const RP2350_E25: ErratumIndex = ErratumIndex(24);
pub const RP2350_E26: ErratumIndex = ErratumIndex(25);
pub const RP2350_E27: ErratumIndex = ErratumIndex(26);
pub const RP2350_E28: ErratumIndex = ErratumIndex(27);
pub const RP2350_E29: ErratumIndex = ErratumIndex(28);
pub const RP2350_E30: ErratumIndex = ErratumIndex(29);
pub const RP2350_E31: ErratumIndex = ErratumIndex(30);

pub const ERRATA: &[ErratumInfo] = &[
    ErratumInfo {
        id: "RP2350-E1",
        summary: "Interpolator OVERF bits are broken by new right-rotate behaviour",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.9.1",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("SIO interpolator right-rotate overflow not emulated"),
    },
    // The alias release is modelled; the higher SIO registers themselves are not.
    ErratumInfo {
        id: "RP2350-E2",
        summary: "SIO SPINLOCK writes are mirrored at +0x80 offset",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.9.2",
        fixed_by: "Documentation, Software",
        model: ModelStatus::Modelled,
    },
    ErratumInfo {
        id: "RP2350-E3",
        summary: "In QFN-60 package, GPIO_NSMASK controls wrong PADS registers",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: Some(Package::Qfn60),
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.1.1",
        fixed_by: "RP2350 A3, Documentation, Software",
        model: ModelStatus::NotModelled("TrustZone / Non-secure PADS access not modelled"),
    },
    ErratumInfo {
        id: "RP2350-E4",
        summary: "System Bus Access stalls indefinitely when core 1 is in clock-gated sleep",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.6.1",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("debug SBA and clock-gated core1 sleep not modelled"),
    },
    ErratumInfo {
        id: "RP2350-E5",
        summary: "Interactions between CHAIN_TO and ABORT of active channels",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.4.1",
        fixed_by: "Documentation",
        model: ModelStatus::Partial(
            "in-flight transfers are not modelled, so the abort window is exactly one DMA cycle; triggers in that cycle reproduce behaviour 2; aborting an IDLE channel does not chain (D.4.1 scopes active channels)",
        ),
    },
    ErratumInfo {
        id: "RP2350-E6",
        summary: "PMPCFGx RWX fields are transposed",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.6.2",
        fixed_by: "Documentation",
        model: ModelStatus::Partial("PMP bit order modelled for Hazard3 DirectElf"),
    },
    ErratumInfo {
        id: "RP2350-E7",
        summary: "U-mode doesn’t ignore mstatus.mie",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.6.3",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("Hazard3 interrupt delivery not modelled"),
    },
    ErratumInfo {
        id: "RP2350-E8",
        summary: "CHAIN_TO might not fire for zero-length transfers",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.4.2",
        fixed_by: "Documentation",
        model: ModelStatus::Modelled,
    },
    ErratumInfo {
        id: "RP2350-E9",
        summary: "Increased leakage current on Bank 0 GPIO when pad input is enabled",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.5.1",
        fixed_by: "RP2350 A3, Documentation",
        model: ModelStatus::Partial(
            "released high inputs can remain high despite PDE; voltage and impedance are not simulated",
        ),
    },
    ErratumInfo {
        id: "RP2350-E10",
        summary: "UF2 drag-and-drop doesn’t work with partition tables",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.1",
        fixed_by: "RP2350 A3 bootrom, Documentation, Software",
        model: ModelStatus::NotModelled(
            "DirectElf: boot ROM is HLE; RomFlash: real ROM runs, USB writer not emulated",
        ),
    },
    ErratumInfo {
        id: "RP2350-E11",
        summary: "XIP cache clean by set/way operation modifies the tag of dirty lines",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.10.1",
        fixed_by: "Documentation, Software",
        model: ModelStatus::NotModelled("XIP cache not modelled"),
    },
    ErratumInfo {
        id: "RP2350-E12",
        summary: "Inadequate synchronisation of USB status signals",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.11.1",
        fixed_by: "Documentation, Software",
        model: ModelStatus::NotModelled("USB controller is a stub"),
    },
    ErratumInfo {
        id: "RP2350-E13",
        summary: "A binary containing an explicitly invalid IMAGE_DEF followed by a valid IMAGE_DEF (in that order) fails to boot",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.2",
        fixed_by: "RP2350 A3 bootrom, Documentation, Software",
        model: ModelStatus::NotModelled(
            "DirectElf: boot ROM is HLE; RomFlash: real ROM parser runs",
        ),
    },
    ErratumInfo {
        id: "RP2350-E14",
        summary: "The bootrom connect_internal_flash() function always uses pin 0, ignoring any configured FLASH_DEVINFO CS1 chip select pin",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.3",
        fixed_by: "RP2350 A3 bootrom, Documentation, Software",
        model: ModelStatus::NotModelled(
            "DirectElf: boot ROM is HLE; RomFlash: real ROM function runs",
        ),
    },
    ErratumInfo {
        id: "RP2350-E15",
        summary: "The bootrom otp_access() function applies incorrect access permission to pages 62 & 63",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.4",
        fixed_by: "RP2350 A3 bootrom, Documentation, Software",
        model: ModelStatus::NotModelled(
            "DirectElf: boot ROM is HLE; RomFlash: real ROM runs with blank OTP",
        ),
    },
    ErratumInfo {
        id: "RP2350-E16",
        summary: "USB_OTP_VDD disruption can result in corrupt OTP row read data",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.7.1",
        fixed_by: "RP2350 A3",
        model: ModelStatus::NotModelled("physical USB_OTP_VDD fault injection not emulated"),
    },
    ErratumInfo {
        id: "RP2350-E17",
        summary: "Performing a guarded read on a single ECC OTP row causes a fault if the data in the adjacent row isn’t also valid ECC data.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.7.2",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("OTP ECC not emulated"),
    },
    ErratumInfo {
        id: "RP2350-E18",
        summary: "The RP2350 will forever fail to boot if FLASH_PARTITION_SLOT_SIZE contains an invalid ECC bit pattern",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
            ],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.5",
        fixed_by: "RP2350 A4 bootrom, Documentation",
        model: ModelStatus::NotModelled(
            "DirectElf: boot ROM is HLE; RomFlash: real ROM runs, OTP ECC faults not emulated",
        ),
    },
    ErratumInfo {
        id: "RP2350-E19",
        // Real A2 ROM re-entry needs FRCE_OFF power gating and core release ordering;
        // otherwise core 1 faults before the ROM hang can be observed.
        summary: "RP2350 reboot hangs if certain bits are set in FRCE_OFF when rebooting.",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.6",
        fixed_by: "RP2350 A3 bootrom, Documentation",
        model: ModelStatus::Partial(
            "DirectElf: watchdog core 0 reboot hang modelled; RomFlash: real ROM runs, E19 hang not reproduced",
        ),
    },
    ErratumInfo {
        id: "RP2350-E20",
        summary: "An attacker with physical access to the chip and the ability to physically “glitch” the CPU at precise times, could cause unsigned code execution on a secured RP2350 by targeting legitimate Non-secure calls to the bootrom reboot() function",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.7",
        fixed_by: "RP2350 A3 bootrom, Documentation",
        model: ModelStatus::NotModelled(
            "physical fault injection and Non-secure boot ROM calls not modelled",
        ),
    },
    ErratumInfo {
        id: "RP2350-E21",
        summary: "An attacker with physical access to the chip, and the ability to physically “glitch” the CPU at precise times, could potentially extract sensitive data from OTP on a RP2350 in BOOTSEL mode.",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.8",
        fixed_by: "RP2350 A3 bootrom, Documentation",
        model: ModelStatus::NotModelled("physical fault injection and OTP not emulated"),
    },
    ErratumInfo {
        id: "RP2350-E22",
        summary: "Parsing a malformed “lollipop” block loop will cause a hang rather than a failure",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.9",
        fixed_by: "RP2350 A3 bootrom, Documentation",
        model: ModelStatus::NotModelled(
            "DirectElf: boot ROM is HLE; RomFlash: real ROM parser runs",
        ),
    },
    ErratumInfo {
        id: "RP2350-E23",
        summary: "PICOBOOT GET_INFO command always returns zero for PACKAGE_SEL",
        affects: Affects {
            steppings: &[Stepping::Rp2350(Rp2350Stepping::A2)],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.10",
        fixed_by: "RP2350 A3 bootrom, Documentation, Software",
        model: ModelStatus::NotModelled("boot ROM PICOBOOT USB protocol not emulated"),
    },
    ErratumInfo {
        id: "RP2350-E24",
        summary: "An attacker with physical access to the chip, moderate hardware, and the ability to physically “glitch” the CPU at precise times, could cause unsigned code execution on a secured RP2350.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
            ],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.11",
        fixed_by: "RP2350 A4 bootrom",
        model: ModelStatus::NotModelled("physical fault injection not emulated"),
    },
    ErratumInfo {
        id: "RP2350-E25",
        summary: "A LOAD_MAP that uses non-word sizes doesn’t cause an error.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
            ],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.12",
        fixed_by: "RP2350 A4 bootrom, Documentation",
        model: ModelStatus::NotModelled(
            "DirectElf: boot ROM is HLE; RomFlash: real ROM validation runs",
        ),
    },
    ErratumInfo {
        id: "RP2350-E26",
        summary: "RCP random delays can create a side-channel",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.8.1",
        fixed_by: "Documentation, Software",
        model: ModelStatus::NotModelled("power side-channel effects not emulated"),
    },
    ErratumInfo {
        id: "RP2350-E27",
        summary: "Bus priority controls apply to wrong managers for APB and FASTPERI arbiters.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.3.1",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("bus priority arbitration not modelled"),
    },
    ErratumInfo {
        id: "RP2350-E28",
        summary: "OTP keys for pages 62/63 are applied to all lock words 0 through 63",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.7.3",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("OTP key and lock words not emulated"),
    },
    ErratumInfo {
        id: "RP2350-E29",
        summary: "CSR writes covered by breakpoints still write to the CSR register file.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.6.4",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("Hazard3 RISC-V debug core not integrated"),
    },
    ErratumInfo {
        id: "RP2350-E30",
        summary: "reboot() API fails to reboot for delay_ms == 0",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Bootrom,
        },
        source: "RP2350 datasheet D.2.13",
        fixed_by: "Documentation, Software",
        model: ModelStatus::NotModelled("boot ROM reboot API is HLE"),
    },
    ErratumInfo {
        id: "RP2350-E31",
        summary: "Synchronous exceptions during cm.popret or cm.popretz instructions sample incorrect mepc value under certain conditions.",
        affects: Affects {
            steppings: &[
                Stepping::Rp2350(Rp2350Stepping::A2),
                Stepping::Rp2350(Rp2350Stepping::A3),
                Stepping::Rp2350(Rp2350Stepping::A4),
            ],
            package: None,
            kind: DefectKind::Silicon,
        },
        source: "RP2350 datasheet D.6.5",
        fixed_by: "Documentation",
        model: ModelStatus::NotModelled("Hazard3 cm.popret exception erratum not modelled"),
    },
];

const _: () = assert!(ERRATA.len() <= 64);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_index_names_exactly_one_entry() {
        let indices = [
            (RP2350_E3, "RP2350-E3"),
            (RP2350_E10, "RP2350-E10"),
            (RP2350_E13, "RP2350-E13"),
            (RP2350_E14, "RP2350-E14"),
            (RP2350_E15, "RP2350-E15"),
            (RP2350_E18, "RP2350-E18"),
            (RP2350_E19, "RP2350-E19"),
            (RP2350_E20, "RP2350-E20"),
            (RP2350_E21, "RP2350-E21"),
            (RP2350_E22, "RP2350-E22"),
            (RP2350_E23, "RP2350-E23"),
            (RP2350_E24, "RP2350-E24"),
            (RP2350_E25, "RP2350-E25"),
            (RP2350_E30, "RP2350-E30"),
            (RP2350_E27, "RP2350-E27"),
            (RP2350_E5, "RP2350-E5"),
            (RP2350_E8, "RP2350-E8"),
            (RP2350_E9, "RP2350-E9"),
            (RP2350_E4, "RP2350-E4"),
            (RP2350_E6, "RP2350-E6"),
            (RP2350_E7, "RP2350-E7"),
            (RP2350_E29, "RP2350-E29"),
            (RP2350_E31, "RP2350-E31"),
            (RP2350_E16, "RP2350-E16"),
            (RP2350_E17, "RP2350-E17"),
            (RP2350_E28, "RP2350-E28"),
            (RP2350_E26, "RP2350-E26"),
            (RP2350_E1, "RP2350-E1"),
            (RP2350_E2, "RP2350-E2"),
            (RP2350_E11, "RP2350-E11"),
            (RP2350_E12, "RP2350-E12"),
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
        assert_eq!(ERRATA.len(), 31);
        let mut ids = std::collections::HashSet::new();
        for entry in ERRATA {
            assert!(ids.insert(entry.id));
            assert!(entry.id.starts_with("RP2350-"));
            assert!(!entry.affects.steppings.is_empty());
            if matches!(entry.model, ModelStatus::Modelled) {
                assert!(matches!(entry.id, "RP2350-E2" | "RP2350-E8"));
            }
            if entry.id == "RP2350-E5" {
                assert_eq!(
                    entry.model,
                    ModelStatus::Partial(
                        "in-flight transfers are not modelled, so the abort window is exactly one DMA cycle; triggers in that cycle reproduce behaviour 2; aborting an IDLE channel does not chain (D.4.1 scopes active channels)"
                    )
                );
            }
        }
        for step in [Rp2350Stepping::A2, Rp2350Stepping::A3, Rp2350Stepping::A4] {
            for package in [Package::Qfn60, Package::Qfn80] {
                let variant = ChipVariant::new(Stepping::Rp2350(step), package).unwrap();
                assert_eq!(
                    ERRATA[RP2350_E3.0 as usize].applies_to(variant),
                    step == Rp2350Stepping::A2 && package == Package::Qfn60
                );
                let set = ErrataSet::resolve(&ErrataConfig::new(variant), ERRATA).unwrap();
                assert_eq!(
                    set.has(RP2350_E3),
                    step == Rp2350Stepping::A2 && package == Package::Qfn60
                );
                assert_eq!(set.has(RP2350_E10), step == Rp2350Stepping::A2);
                assert_eq!(set.has(RP2350_E18), step != Rp2350Stepping::A4);
                assert!(set.has(RP2350_E2));
                assert!(set.has(RP2350_E5));
                assert!(set.has(RP2350_E8));
                let e5_off = ErrataSet::resolve(
                    &ErrataConfig::new(variant).with_override("RP2350-E5", Override::ForceOff),
                    ERRATA,
                )
                .unwrap();
                assert!(!e5_off.has(RP2350_E5));
                let e5_on = ErrataSet::resolve(
                    &ErrataConfig::new(variant).with_override("RP2350-E5", Override::ForceOn),
                    ERRATA,
                )
                .unwrap();
                assert!(e5_on.has(RP2350_E5));
                assert!(!hazard3_config(0, &set).pmp_standard_permissions);
                let off = ErrataSet::resolve(
                    &ErrataConfig::new(variant).with_override("RP2350-E6", Override::ForceOff),
                    ERRATA,
                )
                .unwrap();
                assert!(hazard3_config(1, &off).pmp_standard_permissions);
            }
        }
        let c = ErrataConfig::new(ChipVariant::rp2350_default());
        assert_eq!(
            ErrataSet::resolve(
                &c.clone().with_override("RP2350-E99", Override::ForceOff),
                ERRATA
            )
            .unwrap_err()
            .to_string(),
            "unknown erratum RP2350-E99"
        );
        assert_eq!(
            ErrataSet::resolve(
                &c.clone().with_override("RP2040-E1", Override::ForceOff),
                ERRATA
            )
            .unwrap_err()
            .to_string(),
            "RP2040-E1 belongs to another chip family than RP2350 A4"
        );
        assert_eq!(
            ErrataSet::resolve(
                &c.clone()
                    .with_override("RP2350-E2", Override::ForceOff)
                    .with_override("RP2350-E2", Override::ForceOn),
                ERRATA
            )
            .unwrap_err()
            .to_string(),
            "duplicate override for RP2350-E2"
        );
        assert_eq!(
            ErrataSet::resolve(
                &c.clone().with_override("RP2350-E3", Override::ForceOn),
                ERRATA
            )
            .unwrap_err()
            .to_string(),
            "RP2350-E3 is not modelled (TrustZone / Non-secure PADS access not modelled), it can only be forced off"
        );
        assert!(matches!(
            ErrataSet::resolve(
                &c.clone().with_override("RP2350-E99", Override::ForceOff),
                ERRATA
            ),
            Err(ErrataError::UnknownId(_))
        ));
        assert!(matches!(
            ErrataSet::resolve(
                &c.clone().with_override("RP2040-E1", Override::ForceOff),
                ERRATA
            ),
            Err(ErrataError::WrongFamily { .. })
        ));
        assert!(matches!(
            ErrataSet::resolve(
                &c.clone()
                    .with_override("RP2350-E2", Override::ForceOff)
                    .with_override("RP2350-E2", Override::ForceOn),
                ERRATA
            ),
            Err(ErrataError::DuplicateOverride(_))
        ));
        assert!(matches!(
            ErrataSet::resolve(&c.with_override("RP2350-E3", Override::ForceOn), ERRATA),
            Err(ErrataError::NotModelled { .. })
        ));
    }

    #[test]
    fn resolved_set_round_trips_through_config() {
        use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
        for (stepping, overrides) in [
            (Rp2350Stepping::A4, vec![]),
            (
                Rp2350Stepping::A2,
                vec![
                    ("RP2350-E5", Override::ForceOff),
                    ("RP2350-E8", Override::ForceOff),
                ],
            ),
            (
                Rp2350Stepping::A4,
                vec![
                    ("RP2350-E3", Override::ForceOff),
                    ("RP2350-E2", Override::ForceOn),
                ],
            ),
        ] {
            let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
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
