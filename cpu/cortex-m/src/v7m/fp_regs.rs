pub mod fpccr {
    pub const LSPACT: u32 = 1 << 0;
    pub const USER: u32 = 1 << 1;
    pub const S: u32 = 1 << 2;
    pub const THREAD: u32 = 1 << 3;
    pub const HFRDY: u32 = 1 << 4;
    pub const MMRDY: u32 = 1 << 5;
    pub const BFRDY: u32 = 1 << 6;
    pub const SFRDY: u32 = 1 << 7;
    pub const MONRDY: u32 = 1 << 8;
    pub const SPLIMVIOL: u32 = 1 << 9;
    pub const UFRDY: u32 = 1 << 10;
    pub const TS: u32 = 1 << 26;
    pub const CLRONRETS: u32 = 1 << 27;
    pub const CLRONRET: u32 = 1 << 28;
    pub const LSPENS: u32 = 1 << 29;
    /// Lazy state preservation enable: 1 = an exception entry only
    /// reserves the FP area of the extended frame (LSPACT), 0 = eager.
    pub const LSPEN: u32 = 1 << 30;
    /// Automatic state preservation enable: FP instructions set
    /// CONTROL.FPCA and load FPSCR from FPDSCR for a new FP context.
    pub const ASPEN: u32 = 1 << 31;
    /// Architectural reset value (ASPEN = LSPEN = 1).
    pub const RESET: u32 = ASPEN | LSPEN;
    /// The lazy-save state a lazy exception entry replaces
    /// (`Scs::activate_lazy_fp`).
    pub const LAZY_STATE: u32 =
        LSPACT | USER | THREAD | HFRDY | MMRDY | BFRDY | MONRDY | SPLIMVIOL | UFRDY;
    /// The bits that exist only with the Security Extension.
    pub const SECURITY: u32 = S | SFRDY | TS | CLRONRETS | CLRONRET | LSPENS;
    /// Bits software can write and read back in this model.
    pub const WRITABLE: u32 = ASPEN | LSPEN | LAZY_STATE;
}

/// FPDSCR implemented bits: AHP `[26]`, DN `[25]`, FZ `[24]`, RMode `[23:22]`
/// (the FPSCR fields a new FP context starts from). Everything else is
/// RES0 on the Cortex-M33 (no FZ16 / LTPSIZE: those are Armv8.1-M).
pub const FPDSCR_MASK: u32 = 0x07C0_0000;
/// FPCAR.ADDRESS `[31:3]`; bits `[2:0]` are RES0.
pub const FPCAR_MASK: u32 = 0xFFFF_FFF8;
