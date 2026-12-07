//! RP2350 SYSINFO register block (stateless reads).

pub const BASE: u32 = 0x4000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sysinfo {
    variant: essiun_rp_common::errata::ChipVariant,
}
impl Default for Sysinfo {
    fn default() -> Self {
        // Appendix C lists A4 ROM and CHIP_ID revision 3; boards select their own defaults.
        Self::new(essiun_rp_common::errata::ChipVariant::rp2350_default())
    }
}

impl Sysinfo {
    pub fn new(variant: essiun_rp_common::errata::ChipVariant) -> Self {
        Self { variant }
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            // RP2350 datasheet Release 8, SYSINFO CHIP_ID Table 1425: PART=4, MANUFACTURER=0x493, STOP_BIT=1.
            0 => ((self.variant.chip_revision() as u32) << 28) | 0x4927,
            // SYSINFO PACKAGE_SEL Table 1426: 1 selects the RP2350A QFN60 package.
            4 => u32::from(self.variant.package == essiun_rp_common::errata::Package::Qfn60),
            8 => 2,    // ASIC.
            0x14 => 0, // Silicon gitref is not specified by the datasheet.
            _ => 0,
        }
    }
}
