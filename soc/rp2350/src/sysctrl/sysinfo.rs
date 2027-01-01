//! RP2350 SYSINFO register block (stateless reads).

pub const BASE: u32 = 0x4000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sysinfo {
    stepping: crate::errata::Stepping,
    qfn60: bool,
}
impl Default for Sysinfo {
    fn default() -> Self {
        // Appendix C lists A4 ROM and CHIP_ID revision 3; boards select their own defaults.
        Self::new(crate::errata::REGISTRY.default)
    }
}

impl Sysinfo {
    pub fn new(variant: mimop_rp_common::errata::ChipVariant) -> Self {
        Self {
            stepping: variant.into(),
            qfn60: variant.package == "QFN60",
        }
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            // RP2350 datasheet Release 8, SYSINFO CHIP_ID Table 1425: PART=4, MANUFACTURER=0x493, STOP_BIT=1.
            0 => ((self.stepping.chip_revision() as u32) << 28) | 0x4927,
            // SYSINFO PACKAGE_SEL Table 1426: 1 selects the RP2350A QFN60 package.
            4 => u32::from(self.qfn60),
            8 => 2,    // ASIC.
            0x14 => 0, // Silicon gitref is not specified by the datasheet.
            _ => 0,
        }
    }
}
