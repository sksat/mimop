//! RP2040 testbench manager PLATFORM register.

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Tbman;

impl Tbman {
    pub fn contains(addr: u32) -> bool {
        (0x4006_c000..0x4007_0000).contains(&addr)
    }

    pub fn read(&self, addr: u32) -> u32 {
        u32::from(addr & 0xfff == 0)
    }
}
