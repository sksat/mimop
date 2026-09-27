//! System Control Space (SCS) for the RP2350 Cortex-M33.
//!
//! Hosts the small subset of SCB / SysTick / debug registers the MVP
//! cares about: ICSR (for VECTACTIVE / PENDSV / PENDST set-bits),
//! VTOR (vector table base), AIRCR (PRIGROUP / SYSRESETREQ scoreboard),
//! CCR, SHPR1-3 (system handler priorities), SHCSR, and CPACR (the
//! coprocessor / FPU access-control fields the executor enforces).
//!
//! Anything else inside the 0xE000E000-0xE000EFFF window reads as 0 and
//! accepts writes silently — the upstream silent-stub policy R-2 used
//! is preserved for unimplemented registers.
//!
//! See DESIGN.md §6.1 / §10.9 for the MVP scope; PSP-driven Thread mode,
//! BASEPRI, FAULTMASK, SHCSR-visible state, FPU stacking, NMI/HardFault
//! entry, and TrustZone secure/non-secure shadow banks are explicit
//! non-goals here and live behind `KNOWN LIMITATIONS`.

/// System Control Space register set (MVP).
#[derive(Debug, Clone, Default)]
pub struct Scs {
    vtor: u32,
    aircr_prigroup: u8,
    ccr: u32,
    shpr1: u32,
    shpr2: u32,
    shpr3: u32,
    shcsr: u32,
    /// CPACR coprocessor access control. Only the fields of coprocessors
    /// that exist on RP2350 are retained — CP0 (GPIOC), CP4/CP5 (DCP),
    /// CP7 (RCP) and CP10/CP11 (FPU); every other bit is RAZ/WI, so an
    /// unassigned coprocessor always reads as "access denied". Reset value
    /// is 0 → every coprocessor disabled. Enforcement (NOCP) lives in the
    /// executor (`cpu::coproc::cp_enabled`, VFP gate in `cpu::execute`).
    cpacr: u32,
    /// PENDSV set-bit (programmable by ICSR.PENDSVSET / cleared by ICSR.PENDSVCLR).
    pendsv_set: bool,
    /// SysTick pending set-bit (ICSR.PENDSTSET / .PENDSTCLR).
    pendst_set: bool,
    /// Latched SYSRESETREQ — caller (system layer) may observe this to halt
    /// the emulator if it wants to model a reset (out of MVP scope).
    pub sysresetreq: bool,
}

// --- Register offsets within the 0xE000E000 SCS window -----------------------

const OFFSET_ICSR: u32 = 0xD04;
const OFFSET_VTOR: u32 = 0xD08;
const OFFSET_AIRCR: u32 = 0xD0C;
const OFFSET_CCR: u32 = 0xD14;
const OFFSET_SHPR1: u32 = 0xD18;
const OFFSET_SHPR2: u32 = 0xD1C;
const OFFSET_SHPR3: u32 = 0xD20;
const OFFSET_SHCSR: u32 = 0xD24;
const OFFSET_CPACR: u32 = 0xD88;

// CPACR coprocessor access-control fields implemented on RP2350.
// ARMv8-M ARM (D1.2.x CPACR): CPn = bits [2n+1:2n]. RP2350 attaches CP0
// (GPIOC, [1:0]), CP4/CP5 (DCP, [11:8]), CP7 (RCP, [15:14]) and the FPU
// CP10/CP11 ([23:20]); the other fields are RAZ/WI. (Secure-state shadow
// CPACR_S / NSACR gating is out of scope; see KNOWN LIMITATIONS.)
const CPACR_IMPLEMENTED_MASK: u32 = 0x00F0_CF03;

// ICSR bit fields (ARMv8-M ARM B3.2.4)
const ICSR_PENDSV_SET: u32 = 1 << 28;
const ICSR_PENDSV_CLR: u32 = 1 << 27;
const ICSR_PENDST_SET: u32 = 1 << 26;
const ICSR_PENDST_CLR: u32 = 1 << 25;

// AIRCR: VECTKEY required on writes; PRIGROUP[10:8].
const AIRCR_VECTKEY_READ: u32 = 0xFA05_0000;
const AIRCR_VECTKEY_WRITE: u32 = 0x05FA_0000;
const AIRCR_VECTKEY_MASK: u32 = 0xFFFF_0000;
const AIRCR_SYSRESETREQ: u32 = 1 << 2;
const AIRCR_PRIGROUP_MASK: u32 = 0x7 << 8;

impl Scs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn vtor(&self) -> u32 {
        self.vtor
    }

    pub fn ccr(&self) -> u32 {
        self.ccr
    }

    pub fn shpr1(&self) -> u32 {
        self.shpr1
    }
    pub fn shpr2(&self) -> u32 {
        self.shpr2
    }
    pub fn shpr3(&self) -> u32 {
        self.shpr3
    }

    pub fn shcsr(&self) -> u32 {
        self.shcsr
    }

    /// CPACR (retained CP0/4/5/7/10/11 access-control fields; others read 0).
    pub fn cpacr(&self) -> u32 {
        self.cpacr
    }

    pub fn aircr_prigroup(&self) -> u8 {
        self.aircr_prigroup
    }

    pub fn pendsv_set(&self) -> bool {
        self.pendsv_set
    }

    pub fn pendst_set(&self) -> bool {
        self.pendst_set
    }

    /// Read SCS register at `offset` (relative to 0xE000E000). The current
    /// VECTACTIVE field is supplied by the caller (system layer) because
    /// the SCS itself does not own the exception-active stack.
    pub fn read(&self, offset: u32, vectactive: u16) -> u32 {
        match offset {
            OFFSET_ICSR => {
                let mut v = (vectactive as u32) & 0x1FF;
                if self.pendsv_set {
                    v |= ICSR_PENDSV_SET;
                }
                if self.pendst_set {
                    v |= ICSR_PENDST_SET;
                }
                v
            }
            OFFSET_VTOR => self.vtor,
            OFFSET_AIRCR => AIRCR_VECTKEY_READ | ((self.aircr_prigroup as u32) << 8),
            OFFSET_CCR => self.ccr,
            OFFSET_SHPR1 => self.shpr1,
            OFFSET_SHPR2 => self.shpr2,
            OFFSET_SHPR3 => self.shpr3,
            OFFSET_SHCSR => self.shcsr,
            // CPACR: implemented access-control fields are retained and read
            // back; all other bits read as 0 (FPU PoC step F0).
            OFFSET_CPACR => self.cpacr,
            _ => 0,
        }
    }

    /// Write SCS register at `offset` (relative to 0xE000E000).
    /// Always returns `true` — anything in the SCS window is silently
    /// accepted by the MVP, even if it's not modelled.
    pub fn write(&mut self, offset: u32, value: u32) -> bool {
        match offset {
            OFFSET_ICSR => {
                // PENDSV / PENDST set/clr bits — set has priority if both 1.
                if value & ICSR_PENDSV_SET != 0 {
                    self.pendsv_set = true;
                } else if value & ICSR_PENDSV_CLR != 0 {
                    self.pendsv_set = false;
                }
                if value & ICSR_PENDST_SET != 0 {
                    self.pendst_set = true;
                } else if value & ICSR_PENDST_CLR != 0 {
                    self.pendst_set = false;
                }
            }
            OFFSET_VTOR => {
                // VTOR must be 128-byte aligned on ARMv8-M (table size up to
                // 512 entries × 4 bytes). Mask off the low 7 bits.
                self.vtor = value & !0x7F;
            }
            OFFSET_AIRCR => {
                // Writes require VECTKEY = 0x05FA in [31:16].
                if value & AIRCR_VECTKEY_MASK != AIRCR_VECTKEY_WRITE {
                    return true;
                }
                self.aircr_prigroup = ((value & AIRCR_PRIGROUP_MASK) >> 8) as u8;
                if value & AIRCR_SYSRESETREQ != 0 {
                    self.sysresetreq = true;
                }
            }
            OFFSET_CCR => self.ccr = value,
            OFFSET_SHPR1 => self.shpr1 = value,
            OFFSET_SHPR2 => self.shpr2 = value,
            OFFSET_SHPR3 => self.shpr3 = value,
            OFFSET_SHCSR => self.shcsr = value,
            // CPACR: retain only the fields of coprocessors RP2350
            // implements (CP0/4/5/7/10/11) so firmware can enable them and
            // read the bits back. Unassigned fields are RAZ/WI.
            OFFSET_CPACR => self.cpacr = value & CPACR_IMPLEMENTED_MASK,
            // Anything else inside the 4KB SCS window is silently absorbed.
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_zero() {
        let scs = Scs::new();
        assert_eq!(scs.vtor(), 0);
        assert_eq!(scs.ccr(), 0);
        assert_eq!(scs.shpr1(), 0);
        assert!(!scs.pendsv_set());
        assert!(!scs.pendst_set());
        assert!(!scs.sysresetreq);
    }

    #[test]
    fn vtor_alignment_is_128_bytes() {
        let mut scs = Scs::new();
        scs.write(OFFSET_VTOR, 0x2000_0180);
        assert_eq!(scs.read(OFFSET_VTOR, 0), 0x2000_0180);
        // Unaligned bits masked off (128-byte alignment, low 7 bits).
        scs.write(OFFSET_VTOR, 0x2000_017F);
        assert_eq!(scs.read(OFFSET_VTOR, 0), 0x2000_0100);
    }

    #[test]
    fn icsr_reports_vectactive_via_caller() {
        let scs = Scs::new();
        assert_eq!(scs.read(OFFSET_ICSR, 16) & 0x1FF, 16);
    }

    #[test]
    fn icsr_pendsv_set_then_clear() {
        let mut scs = Scs::new();
        scs.write(OFFSET_ICSR, ICSR_PENDSV_SET);
        assert!(scs.pendsv_set());
        assert!(scs.read(OFFSET_ICSR, 0) & ICSR_PENDSV_SET != 0);
        scs.write(OFFSET_ICSR, ICSR_PENDSV_CLR);
        assert!(!scs.pendsv_set());
    }

    #[test]
    fn icsr_pendst_set_then_clear() {
        let mut scs = Scs::new();
        scs.write(OFFSET_ICSR, ICSR_PENDST_SET);
        assert!(scs.pendst_set());
        scs.write(OFFSET_ICSR, ICSR_PENDST_CLR);
        assert!(!scs.pendst_set());
    }

    #[test]
    fn aircr_requires_vectkey() {
        let mut scs = Scs::new();
        // Bad VECTKEY: ignore.
        scs.write(OFFSET_AIRCR, 0x0000_0500);
        assert_eq!(scs.aircr_prigroup(), 0);
        // Good VECTKEY: PRIGROUP captured.
        scs.write(OFFSET_AIRCR, AIRCR_VECTKEY_WRITE | (0x5 << 8));
        assert_eq!(scs.aircr_prigroup(), 5);
        // Read-back exposes VECTKEY read pattern + PRIGROUP.
        let v = scs.read(OFFSET_AIRCR, 0);
        assert_eq!(v & AIRCR_VECTKEY_MASK, AIRCR_VECTKEY_READ);
        assert_eq!((v >> 8) & 0x7, 0x5);
    }

    #[test]
    fn aircr_sysresetreq_latched() {
        let mut scs = Scs::new();
        scs.write(OFFSET_AIRCR, AIRCR_VECTKEY_WRITE | AIRCR_SYSRESETREQ);
        assert!(scs.sysresetreq);
    }

    #[test]
    fn shpr_round_trip() {
        let mut scs = Scs::new();
        scs.write(OFFSET_SHPR1, 0x0102_0304);
        scs.write(OFFSET_SHPR2, 0xAABB_CCDD);
        scs.write(OFFSET_SHPR3, 0xDEAD_BEEF);
        assert_eq!(scs.read(OFFSET_SHPR1, 0), 0x0102_0304);
        assert_eq!(scs.read(OFFSET_SHPR2, 0), 0xAABB_CCDD);
        assert_eq!(scs.read(OFFSET_SHPR3, 0), 0xDEAD_BEEF);
    }

    #[test]
    fn cpacr_cp10_cp11_round_trip() {
        let mut scs = Scs::new();
        // Reset value: FPU disabled.
        assert_eq!(scs.read(OFFSET_CPACR, 0), 0);
        assert_eq!(scs.cpacr(), 0);
        // FPU enable pattern (CP10/CP11 full access = bits [23:20]).
        assert!(scs.write(OFFSET_CPACR, 0x00F0_0000));
        assert_eq!(scs.read(OFFSET_CPACR, 0), 0x00F0_0000);
        assert_eq!(scs.cpacr(), 0x00F0_0000);
        // Writing 0 disables again.
        assert!(scs.write(OFFSET_CPACR, 0));
        assert_eq!(scs.read(OFFSET_CPACR, 0), 0);
        // Fields of unassigned coprocessors are RAZ/WI; CP0/4/5/7 and
        // CP10/CP11 are retained.
        assert!(scs.write(OFFSET_CPACR, 0xFFFF_FFFF));
        assert_eq!(scs.read(OFFSET_CPACR, 0), 0x00F0_CF03);
    }

    #[test]
    fn cpacr_retains_rp2350_coprocessor_fields_independently() {
        let mut scs = Scs::new();
        // CP0 GPIOC, CP4/CP5 DCP, CP7 RCP: each field round-trips alone.
        for cp in [0u32, 4, 5, 7] {
            for val in [0b00u32, 0b01, 0b10, 0b11] {
                assert!(scs.write(OFFSET_CPACR, val << (2 * cp)));
                assert_eq!(scs.cpacr(), val << (2 * cp), "CP{cp} = {val:02b}");
            }
        }
        // Unassigned coprocessors (CP1-3, CP6, CP8, CP9, CP12-15) are RAZ/WI.
        for cp in [1u32, 2, 3, 6, 8, 9, 12, 13, 14, 15] {
            assert!(scs.write(OFFSET_CPACR, 0b11 << (2 * cp)));
            assert_eq!(scs.cpacr(), 0, "CP{cp} must be RAZ/WI");
        }
    }

    #[test]
    fn unknown_offsets_are_silently_absorbed() {
        let mut scs = Scs::new();
        // SYST_CSR @ 0x010 — not modelled by MVP.
        assert!(scs.write(0x010, 0x7));
        assert_eq!(scs.read(0x010, 0), 0);
    }
}
