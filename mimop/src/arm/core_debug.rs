//! ARM CoreSight debug register definitions (Cortex-M common).
//!
//! These registers are identical across all ARM Cortex-M variants
//! (M0/M0+/M3/M4/M7/M23/M33). Verified against ARMv6-M Architecture
//! Reference Manual (DDI0419).
//!
//! - DHCSR (0xE000_EDF0): Debug Halt Control and Status Register
//! - DCRSR (0xE000_EDF4): Debug Core Register Selector Register
//! - DCRDR (0xE000_EDF8): Debug Core Register Data Register
//! - DEMCR (0xE000_EDFC): Debug Exception and Monitor Control Register
//! - FPB/BPU (0xE000_2000): Flash Patch / Breakpoint Unit

/// CoreDebug register state for a single core.
///
/// Implements the DHCSR/DCRSR/DCRDR protocol that probe-rs uses to
/// read/write CPU registers and control halt/resume/step.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CoreDebugRegs {
    c_debugen: bool,
    c_halt: bool,
    c_step: bool,
    c_maskints: bool,
    dcrsr: u32,
    dcrdr: u32,
    demcr: u32,
    s_regrdy: bool,
}

/// DHCSR write key (must be in bits `[31:16]` for writes to take effect).
pub const DHCSR_DBGKEY: u32 = 0xA05F_0000;
pub const DHCSR_DBGKEY_MASK: u32 = 0xFFFF_0000;

/// DHCSR bit definitions.
pub mod dhcsr {
    pub const C_DEBUGEN: u32 = 1 << 0;
    pub const C_HALT: u32 = 1 << 1;
    pub const C_STEP: u32 = 1 << 2;
    pub const C_MASKINTS: u32 = 1 << 3;
    pub const S_REGRDY: u32 = 1 << 16;
    pub const S_HALT: u32 = 1 << 17;
    pub const S_SLEEP: u32 = 1 << 18;
    #[allow(dead_code)]
    pub const S_LOCKUP: u32 = 1 << 19;
    #[allow(dead_code)]
    pub const S_RETIRE_ST: u32 = 1 << 24;
    #[allow(dead_code)]
    pub const S_RESET_ST: u32 = 1 << 25;
}

/// DCRSR bit definitions.
pub mod dcrsr {
    pub const REGSEL_FP_MASK: u32 = 0x7f;
    pub const SPECIAL: u16 = 0x14;
    /// The same registers of one security state (Armv8-M).
    pub const SPECIAL_S: u16 = 0x22;
    pub const SPECIAL_NS: u16 = 0x23;
    pub const REGWNR: u32 = 1 << 16;
    /// REGSEL field: bits `[4:0]` on cores without FP (5 bits, max 31).
    /// FP register transfers extend this to bits `[6:0]`.
    pub const REGSEL_MASK: u32 = 0x1F;
}

/// CoreDebug register addresses.
pub const DHCSR_ADDR: u32 = 0xE000_EDF0;
pub const DCRSR_ADDR: u32 = 0xE000_EDF4;
pub const DCRDR_ADDR: u32 = 0xE000_EDF8;
pub const DEMCR_ADDR: u32 = 0xE000_EDFC;

/// FPB register addresses.
pub const FP_CTRL_ADDR: u32 = 0xE000_2000;
pub const FP_COMP_BASE: u32 = 0xE000_2008;
pub const FP_REMAP_ADDR: u32 = FP_CTRL_ADDR + 4;
pub const FP_CTRL_KEY: u32 = 1 << 1;
pub const FP_CTRL_ENABLE: u32 = 1;
pub const FP_COMP_ENABLE: u32 = 1;
pub const DEMCR_TRCENA: u32 = 1 << 24;
pub const DEMCR_VC_CORERESET: u32 = 1;
pub const DFSR_ADDR: u32 = 0xe000_ed30;
pub const DFSR_HALTED: u32 = 1;
pub const DFSR_BKPT: u32 = 1 << 1;
pub const DFSR_VCATCH: u32 = 1 << 3;
pub const AIRCR_ADDR: u32 = 0xe000_ed0c;
pub const AIRCR_VECTKEY: u32 = 0x05fa_0000;
pub const AIRCR_SYSRESETREQ: u32 = 1 << 2;
pub const AIRCR_VECTRESET: u32 = 1;
pub const AIRCR_VECTCLRACTIVE: u32 = 2;

impl CoreDebugRegs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn debug_enabled(&self) -> bool {
        self.c_debugen
    }

    /// Whether C_HALT is currently set (debugger requested halt).
    pub fn is_c_halt(&self) -> bool {
        self.c_halt
    }

    /// Read DHCSR. Status bits are derived from caller-provided state.
    /// Entering Debug state ends a sleep, so a halted core is not asleep.
    pub fn read_dhcsr(&self, halted: bool, sleeping: bool) -> u32 {
        let mut val = 0u32;
        if self.c_debugen {
            val |= dhcsr::C_DEBUGEN;
        }
        if self.c_halt {
            val |= dhcsr::C_HALT;
        }
        if self.c_step {
            val |= dhcsr::C_STEP;
        }
        if self.c_maskints {
            val |= dhcsr::C_MASKINTS;
        }
        if halted {
            val |= dhcsr::S_HALT;
        }
        if sleeping && !halted {
            val |= dhcsr::S_SLEEP;
        }
        if self.s_regrdy {
            val |= dhcsr::S_REGRDY;
        }
        val
    }

    /// Write DHCSR. Only takes effect if the debug key is correct.
    /// Returns `(halt_changed, step_requested)`.
    pub fn write_dhcsr(&mut self, value: u32) -> (bool, bool) {
        if (value & DHCSR_DBGKEY_MASK) != DHCSR_DBGKEY {
            return (false, false);
        }
        let old_halt = self.c_halt;
        self.c_debugen = value & dhcsr::C_DEBUGEN != 0;
        self.c_halt = value & dhcsr::C_HALT != 0;
        self.c_step = value & dhcsr::C_STEP != 0;
        self.c_maskints = value & dhcsr::C_MASKINTS != 0;
        (self.c_halt != old_halt, self.c_step && !self.c_halt)
    }

    /// Write DCRSR. Returns the action the caller should perform.
    pub fn write_dcrsr(&mut self, value: u32) -> DcrsrAction {
        self.dcrsr = value;
        let regsel = (value & dcrsr::REGSEL_MASK) as u16;
        self.s_regrdy = true;
        if value & dcrsr::REGWNR != 0 {
            DcrsrAction::WriteReg {
                reg: regsel,
                value: self.dcrdr,
            }
        } else {
            DcrsrAction::ReadReg { reg: regsel }
        }
    }

    pub fn read_dcrdr(&self) -> u32 {
        self.dcrdr
    }

    pub fn write_dcrdr(&mut self, value: u32) {
        self.dcrdr = value;
    }

    /// Set DCRDR after a register read (also sets S_REGRDY).
    pub fn set_dcrdr(&mut self, value: u32) {
        self.dcrdr = value;
        self.s_regrdy = true;
    }

    pub fn read_demcr(&self) -> u32 {
        self.demcr
    }

    pub fn write_demcr(&mut self, value: u32) {
        self.demcr = value;
    }
}

/// Action requested by a DCRSR write.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DcrsrAction {
    ReadReg { reg: u16 },
    WriteReg { reg: u16, value: u32 },
}

/// BP_MATCH / REPLACE field (bits `[31:30]` of FP_COMP).
/// Controls halfword-granularity breakpoints for Thumb code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BpMatch {
    #[default]
    Remap,
    LowerHalfword,
    UpperHalfword,
    BothHalfwords,
}

impl BpMatch {
    fn from_bits(val: u32) -> Self {
        match (val >> 30) & 0x3 {
            0 => BpMatch::Remap,
            1 => BpMatch::LowerHalfword,
            2 => BpMatch::UpperHalfword,
            3 => BpMatch::BothHalfwords,
            _ => unreachable!(),
        }
    }

    fn to_bits(self) -> u32 {
        match self {
            BpMatch::Remap => 0,
            BpMatch::LowerHalfword => 1 << 30,
            BpMatch::UpperHalfword => 2 << 30,
            BpMatch::BothHalfwords => 3 << 30,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct FpbComparator {
    address: u32,
    enabled: bool,
    bp_match: BpMatch,
}

/// FPB (Flash Patch and Breakpoint) unit.
///
/// `N` is the number of comparators, which varies by SoC:
/// - Cortex-M0/M0+: up to 4
/// - Cortex-M3/M4/M7: up to 8 code + 2 literal
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FpbUnit<const N: usize> {
    enabled: bool,
    #[serde(with = "crate::state::array")]
    comparators: [FpbComparator; N],
}

impl<const N: usize> Default for FpbUnit<N> {
    fn default() -> Self {
        Self {
            enabled: false,
            comparators: [FpbComparator::default(); N],
        }
    }
}

impl<const N: usize> FpbUnit<N> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_ctrl(&self) -> u32 {
        let mut val = 0u32;
        if self.enabled {
            val |= 1;
        }
        val |= (N as u32) << 4;
        val
    }

    pub fn write_ctrl(&mut self, value: u32) {
        if value & 0x02 != 0 {
            self.enabled = value & 0x01 != 0;
        }
    }

    pub fn read_comp(&self, index: usize) -> Option<u32> {
        let comp = self.comparators.get(index)?;
        let mut val = comp.address & 0x1FFF_FFFC;
        val |= comp.bp_match.to_bits();
        if comp.enabled {
            val |= 1;
        }
        Some(val)
    }

    pub fn write_comp(&mut self, index: usize, value: u32) {
        if let Some(comp) = self.comparators.get_mut(index) {
            comp.address = value & 0x1FFF_FFFC;
            comp.enabled = value & 1 != 0;
            comp.bp_match = BpMatch::from_bits(value);
        }
    }

    pub fn matches(&self, pc: u32) -> bool {
        if !self.enabled {
            return false;
        }
        let pc_word = pc & 0x1FFF_FFFC;
        let pc_halfword = (pc >> 1) & 1;
        self.comparators.iter().any(|c| {
            if !c.enabled || (c.address & 0xFFFF_FFFC) != pc_word {
                return false;
            }
            match c.bp_match {
                BpMatch::Remap => false,
                BpMatch::LowerHalfword => pc_halfword == 0,
                BpMatch::UpperHalfword => pc_halfword == 1,
                BpMatch::BothHalfwords => true,
            }
        })
    }

    pub fn breakpoint_addrs(&self) -> Vec<u32> {
        if !self.enabled {
            return Vec::new();
        }
        self.comparators
            .iter()
            .filter(|c| c.enabled && c.bp_match != BpMatch::Remap)
            .map(|c| c.address)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dhcsr_initial_state() {
        let regs = CoreDebugRegs::new();
        assert_eq!(regs.read_dhcsr(false, false), 0);
    }

    #[test]
    fn dhcsr_write_requires_key() {
        let mut regs = CoreDebugRegs::new();
        regs.write_dhcsr(dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        assert_eq!(regs.read_dhcsr(false, false), 0);

        regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        let val = regs.read_dhcsr(true, false);
        assert!(val & dhcsr::C_DEBUGEN != 0);
        assert!(val & dhcsr::C_HALT != 0);
        assert!(val & dhcsr::S_HALT != 0);
    }

    #[test]
    fn dhcsr_halt_changed_detection() {
        let mut regs = CoreDebugRegs::new();
        let (changed, _) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        assert!(changed);
        let (changed, _) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        assert!(!changed);
        let (changed, _) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN);
        assert!(changed);
    }

    #[test]
    fn dhcsr_step_detection() {
        let mut regs = CoreDebugRegs::new();
        let (_, step) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_STEP);
        assert!(step);
        let (_, step) =
            regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_STEP | dhcsr::C_HALT);
        assert!(!step);
    }

    #[test]
    fn dhcsr_status_bits() {
        let regs = CoreDebugRegs::new();
        for (halted, sleeping, expected) in [
            (false, false, 0),
            (false, true, dhcsr::S_SLEEP),
            (true, false, dhcsr::S_HALT),
            (true, true, dhcsr::S_HALT),
        ] {
            let val = regs.read_dhcsr(halted, sleeping);
            assert_eq!(val & (dhcsr::S_HALT | dhcsr::S_SLEEP), expected);
        }
    }

    #[test]
    fn dcrsr_read_register() {
        let mut regs = CoreDebugRegs::new();
        let action = regs.write_dcrsr(0x0000);
        assert_eq!(action, DcrsrAction::ReadReg { reg: 0 });
        assert!(regs.s_regrdy);
    }

    #[test]
    fn dcrsr_write_register() {
        let mut regs = CoreDebugRegs::new();
        regs.write_dcrdr(0xDEADBEEF);
        let action = regs.write_dcrsr(dcrsr::REGWNR | 5);
        assert_eq!(
            action,
            DcrsrAction::WriteReg {
                reg: 5,
                value: 0xDEADBEEF
            }
        );
    }

    #[test]
    fn dcrsr_read_result_in_dcrdr() {
        let mut regs = CoreDebugRegs::new();
        regs.set_dcrdr(42);
        assert_eq!(regs.read_dcrdr(), 42);
        assert!(regs.s_regrdy);
    }

    // FPB tests use N=4 (Cortex-M0+ configuration)
    type TestFpb = FpbUnit<4>;

    #[test]
    fn fpb_initial_state() {
        let fpb = TestFpb::new();
        let ctrl = fpb.read_ctrl();
        assert_eq!(ctrl & FP_CTRL_KEY, 0);
        assert_eq!(ctrl & 1, 0);
        assert_eq!((ctrl >> 4) & 0xF, 4);
    }

    #[test]
    fn fpb_enable_disable() {
        let mut fpb = TestFpb::new();
        fpb.write_ctrl(0x03);
        assert!(fpb.enabled);
        fpb.write_ctrl(0x02);
        assert!(!fpb.enabled);
        fpb.write_ctrl(0x03);
        assert!(fpb.enabled);
        fpb.write_ctrl(0x00); // no KEY → ignored
        assert!(fpb.enabled);
    }

    #[test]
    fn fpb_comparator_set_and_match() {
        let mut fpb = TestFpb::new();
        fpb.write_ctrl(0x03);
        fpb.write_comp(0, (3 << 30) | 0x10000100 | 1);
        assert!(fpb.matches(0x10000100));
        assert!(fpb.matches(0x10000102));
        assert!(!fpb.matches(0x10000104));
        fpb.write_comp(0, 0x10000100);
        assert!(!fpb.matches(0x10000100));
    }

    #[test]
    fn fpb_halfword_matching() {
        let mut fpb = TestFpb::new();
        fpb.write_ctrl(0x03);
        fpb.write_comp(0, (1 << 30) | 0x10000100 | 1);
        assert!(fpb.matches(0x10000100));
        assert!(!fpb.matches(0x10000102));
        fpb.write_comp(0, (2 << 30) | 0x10000100 | 1);
        assert!(!fpb.matches(0x10000100));
        assert!(fpb.matches(0x10000102));
        fpb.write_comp(0, 0x10000100 | 1);
        assert!(!fpb.matches(0x10000100));
        assert!(!fpb.matches(0x10000102));
    }

    #[test]
    fn fpb_disabled_unit_no_match() {
        let mut fpb = TestFpb::new();
        fpb.write_comp(0, (3 << 30) | 0x10000100 | 1);
        assert!(!fpb.matches(0x10000100));
    }

    #[test]
    fn fpb_read_comp_roundtrip() {
        let mut fpb = TestFpb::new();
        fpb.write_comp(0, 0x10000100 | 1);
        let val = fpb.read_comp(0).unwrap();
        assert_eq!(val & 1, 1);
        assert_eq!(val & !1, 0x10000100);
    }

    #[test]
    fn fpb_multiple_comparators() {
        let mut fpb = TestFpb::new();
        fpb.write_ctrl(0x03);
        fpb.write_comp(0, (3 << 30) | 0x10000100 | 1);
        fpb.write_comp(1, (1 << 30) | 0x10000200 | 1);
        assert!(fpb.matches(0x10000100));
        assert!(fpb.matches(0x10000200));
        assert!(!fpb.matches(0x10000300));
        assert_eq!(fpb.breakpoint_addrs().len(), 2);
    }

    #[test]
    fn fpb_out_of_range_comp() {
        let fpb = TestFpb::new();
        assert!(fpb.read_comp(4).is_none());
    }
}
