/// Integration-specific constant CSR, PMP, and reset values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hazard3Config {
    pub num_irqs: u8,
    pub irq_priority_bits: u8,
    pub mhartid: u32,
    pub mvendorid: u32,
    pub mimpid: u32,
    pub mconfigptr: u32,
    pub reset_vector: u32,
    pub mtvec_reset: u32,
    pub mtvec_wmask: u32,
    /// Number of implemented PMP entries, including hardwired entries.
    pub pmp_regions: u8,
    /// PMP grain exponent: minimum region size is `2^(pmp_grain + 2)` bytes.
    pub pmp_grain: u8,
    /// Select the standard R/W/X bit order corrected in Hazard3 7d37029.
    /// RP2350-E6 uses X/W/R (RP2350 datasheet section 3.8.8).
    pub pmp_standard_permissions: bool,
    /// RP2350-E7 gates machine interrupts in U-mode too.
    pub user_requires_mie: bool,
    /// RP2350-E31 makes some cm.popret bus faults unrecoverable.
    pub popret_final_fault: bool,
    /// Static PMP entries; `None` selects a dynamically configurable entry.
    pub pmp_hardwired: [Option<PmpHardwiredRegion>; 16],
}
/// A PMP entry whose address and permissions ignore CSR writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PmpHardwiredRegion {
    pub addr: u32,
    pub cfg: u8,
}
impl Default for Hazard3Config {
    fn default() -> Self {
        Self {
            num_irqs: 52,
            irq_priority_bits: 4,
            mhartid: 0,
            mvendorid: 0,
            mimpid: 0x0101_0100,
            mconfigptr: 0,
            reset_vector: 0,
            mtvec_reset: 0,
            mtvec_wmask: !2,
            pmp_regions: 8,
            pmp_grain: 3,
            pmp_standard_permissions: false,
            user_requires_mie: true,
            popret_final_fault: false,
            pmp_hardwired: [None; 16],
        }
    }
}
impl Hazard3Config {
    /// RP2350 identity; its SoC reset and trap vector will be configured by
    /// the integration layer.
    pub fn rp2350(hartid: u32) -> Self {
        let mut cfg = Self {
            mhartid: hartid,
            mvendorid: 0x493,
            mimpid: 0x86fc4e3f,
            ..Self::default()
        };
        cfg.pmp_regions = 11;
        // RP2350 datasheet 3.8.8.1: ROM, peripheral, and SIO windows.
        for (i, addr) in [(8, 0x01ff_ffff), (9, 0x13ff_ffff), (10, 0x35ff_ffff)] {
            cfg.pmp_hardwired[i] = Some(PmpHardwiredRegion { addr, cfg: 0x1f });
        }
        cfg
    }
}
