//! RP2350 SYSINFO register block (stateless reads).

pub const BASE: u32 = 0x4000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sysinfo;

impl Sysinfo {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0 => 0x3000_4927, // RP2350 A4: CHIP_ID.REVISION=3 (datasheet Appendix C).
            4 => 1,           // Pico 2 and XIAO RP2350 use QFN60 RP2350A.
            8 => 2,           // ASIC.
            0x14 => 0,        // Silicon gitref is not specified by the datasheet.
            _ => 0,
        }
    }
}
