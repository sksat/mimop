/// Integration-specific constant CSR and reset values.
#[derive(Debug, Clone, Copy)]
pub struct Hazard3Config {
    pub mhartid: u32,
    pub mvendorid: u32,
    pub mimpid: u32,
    pub mconfigptr: u32,
    pub reset_vector: u32,
    pub mtvec_reset: u32,
    pub mtvec_wmask: u32,
}
impl Default for Hazard3Config {
    fn default() -> Self {
        Self {
            mhartid: 0,
            mvendorid: 0,
            mimpid: 0x0101_0100,
            mconfigptr: 0,
            reset_vector: 0,
            mtvec_reset: 0,
            mtvec_wmask: !2,
        }
    }
}
impl Hazard3Config {
    /// RP2350 identity; its SoC reset and trap vector will be configured by
    /// the integration layer.
    pub fn rp2350(hartid: u32) -> Self {
        Self {
            mhartid: hartid,
            mvendorid: 0x493,
            mimpid: 0x86fc4e3f,
            ..Self::default()
        }
    }
}
