//! ARM CoreSight debug register emulation (Phase G-4).
//!
//! Emulates the CoreDebug registers that probe-rs accesses via the
//! AHB-AP memory interface:
//! - DHCSR (0xE000_EDF0): Debug Halt Control and Status Register
//! - DCRSR (0xE000_EDF4): Debug Core Register Selector Register
//! - DCRDR (0xE000_EDF8): Debug Core Register Data Register
//! - DEMCR (0xE000_EDFC): Debug Exception and Monitor Control Register
//!
//! Also emulates FPB (Flash Patch and Breakpoint unit):
//! - FP_CTRL (0xE000_2000): Flash Patch Control Register
//! - FP_COMP0..N (0xE000_2008..): Flash Patch Comparator Registers
//!
//! These registers bridge between the ARM debug protocol (used by probe-rs)
//! and our DebugTarget internal API.

/// CoreDebug register state for a single core.
///
/// Implements the DHCSR/DCRSR/DCRDR protocol that probe-rs uses to
/// read/write CPU registers and control halt/resume/step.
#[derive(Debug, Default)]
pub struct CoreDebugRegs {
    /// DHCSR writable bits: C_DEBUGEN, C_HALT, C_STEP, C_MASKINTS.
    /// Read-only status bits (S_HALT, S_REGRDY, etc.) are derived from emulator state.
    c_debugen: bool,
    c_halt: bool,
    c_step: bool,
    c_maskints: bool,

    /// DCRSR: last written register selector.
    dcrsr: u32,

    /// DCRDR: data register for register read/write.
    dcrdr: u32,

    /// DEMCR: Debug Exception and Monitor Control Register.
    /// Key bits: VC_CORERESET (bit 0), TRCENA (bit 24).
    demcr: u32,

    /// S_REGRDY: set after a register read/write via DCRSR/DCRDR.
    s_regrdy: bool,
}

/// DHCSR write key (must be in bits [31:16] for writes to take effect).
const DHCSR_DBGKEY: u32 = 0xA05F_0000;
const DHCSR_DBGKEY_MASK: u32 = 0xFFFF_0000;

/// DHCSR bit definitions.
pub mod dhcsr {
    // Write bits (bits [3:0])
    pub const C_DEBUGEN: u32 = 1 << 0;
    pub const C_HALT: u32 = 1 << 1;
    pub const C_STEP: u32 = 1 << 2;
    pub const C_MASKINTS: u32 = 1 << 3;

    // Read-only status bits
    pub const S_REGRDY: u32 = 1 << 16;
    pub const S_HALT: u32 = 1 << 17;
    pub const S_SLEEP: u32 = 1 << 18;
    pub const S_LOCKUP: u32 = 1 << 19;
    pub const S_RETIRE_ST: u32 = 1 << 24;
    pub const S_RESET_ST: u32 = 1 << 25;
}

/// DCRSR bit definitions.
pub mod dcrsr {
    pub const REGWNR: u32 = 1 << 16; // 0=read, 1=write
    /// REGSEL field: bits [4:0] on ARMv6-M/ARMv7-M (5 bits, max 31).
    /// Note: ARMv8-M extends this to bits [6:0], but Cortex-M0+ is ARMv6-M.
    pub const REGSEL_MASK: u32 = 0x1F;
}

/// CoreDebug register addresses (PPB offsets from 0xE000_0000).
pub const DHCSR_ADDR: u32 = 0xE000_EDF0;
pub const DCRSR_ADDR: u32 = 0xE000_EDF4;
pub const DCRDR_ADDR: u32 = 0xE000_EDF8;
pub const DEMCR_ADDR: u32 = 0xE000_EDFC;

/// FPB register addresses.
pub const FP_CTRL_ADDR: u32 = 0xE000_2000;
pub const FP_COMP_BASE: u32 = 0xE000_2008;

/// Number of FPB comparators (Cortex-M0+ supports up to 4).
pub const FP_NUM_COMP: usize = 4;

impl CoreDebugRegs {
    pub fn new() -> Self {
        Self {
            c_debugen: false,
            c_halt: false,
            c_step: false,
            c_maskints: false,
            dcrsr: 0,
            dcrdr: 0,
            demcr: 0,
            s_regrdy: false,
        }
    }

    /// Read DHCSR. Returns the combined control + status bits.
    ///
    /// `halted`: whether the core is currently halted (from DebugTarget).
    /// `sleeping`: whether the core is in WFE/WFI sleep.
    pub fn read_dhcsr(&self, halted: bool, sleeping: bool) -> u32 {
        let mut val = 0u32;
        // Writable control bits (readable too)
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
        // Read-only status bits
        if halted {
            val |= dhcsr::S_HALT;
        }
        if sleeping {
            val |= dhcsr::S_SLEEP;
        }
        if self.s_regrdy {
            val |= dhcsr::S_REGRDY;
        }
        val
    }

    /// Write DHCSR. Only takes effect if the debug key is correct.
    ///
    /// Returns `(halt_changed, step_requested)`:
    /// - `halt_changed`: C_HALT bit was modified (caller should halt/resume core)
    /// - `step_requested`: C_STEP was set (caller should single-step)
    pub fn write_dhcsr(&mut self, value: u32) -> (bool, bool) {
        if (value & DHCSR_DBGKEY_MASK) != DHCSR_DBGKEY {
            return (false, false); // Invalid key — ignore write
        }
        let old_halt = self.c_halt;
        self.c_debugen = value & dhcsr::C_DEBUGEN != 0;
        self.c_halt = value & dhcsr::C_HALT != 0;
        self.c_step = value & dhcsr::C_STEP != 0;
        self.c_maskints = value & dhcsr::C_MASKINTS != 0;

        let halt_changed = self.c_halt != old_halt;
        let step_requested = self.c_step && !self.c_halt;
        (halt_changed, step_requested)
    }

    /// Write DCRSR (register selector). Triggers a register read or write.
    ///
    /// Returns `DcrsrAction` describing what the caller should do.
    pub fn write_dcrsr(&mut self, value: u32) -> DcrsrAction {
        self.dcrsr = value;
        let regsel = (value & dcrsr::REGSEL_MASK) as u16;
        if value & dcrsr::REGWNR != 0 {
            // Write: caller should write self.dcrdr to the selected register
            self.s_regrdy = true;
            DcrsrAction::WriteReg {
                reg: regsel,
                value: self.dcrdr,
            }
        } else {
            // Read: caller should read the register and store in self.dcrdr
            self.s_regrdy = true;
            DcrsrAction::ReadReg { reg: regsel }
        }
    }

    /// Read DCRDR.
    pub fn read_dcrdr(&self) -> u32 {
        self.dcrdr
    }

    /// Write DCRDR (data register).
    pub fn write_dcrdr(&mut self, value: u32) {
        self.dcrdr = value;
    }

    /// Set DCRDR (called by system after register read).
    pub fn set_dcrdr(&mut self, value: u32) {
        self.dcrdr = value;
        self.s_regrdy = true;
    }

    /// Read DEMCR.
    pub fn read_demcr(&self) -> u32 {
        self.demcr
    }

    /// Write DEMCR.
    pub fn write_demcr(&mut self, value: u32) {
        self.demcr = value;
    }
}

/// Action requested by a DCRSR write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DcrsrAction {
    /// Read the given register and store result via `set_dcrdr`.
    ReadReg { reg: u16 },
    /// Write `value` to the given register.
    WriteReg { reg: u16, value: u32 },
}

/// FPB (Flash Patch and Breakpoint) unit state.
#[derive(Debug, Default)]
pub struct FpbUnit {
    /// FP_CTRL: enable bit (bit 0) and REV/NUM fields.
    enabled: bool,
    /// Comparator registers (address + enable).
    comparators: [FpbComparator; FP_NUM_COMP],
}

/// BP_MATCH / REPLACE field (bits [31:30] of FP_COMP / BP_COMP).
/// Controls which halfword of a word-aligned address triggers the breakpoint.
/// This is critical for Thumb (16-bit) instruction breakpoints.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BpMatch {
    /// 0b00: Remap only (not a breakpoint). Treated as no match for breakpoints.
    #[default]
    Remap,
    /// 0b01: Break on lower halfword (address bit[1] = 0).
    LowerHalfword,
    /// 0b10: Break on upper halfword (address bit[1] = 1).
    UpperHalfword,
    /// 0b11: Break on both halfwords (full word).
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

#[derive(Debug, Clone, Copy, Default)]
struct FpbComparator {
    /// The breakpoint address (bits [28:2], word-aligned).
    address: u32,
    /// Whether this comparator is enabled (bit 0).
    enabled: bool,
    /// BP_MATCH / REPLACE field (bits [31:30]): halfword selection.
    bp_match: BpMatch,
}

impl FpbUnit {
    pub fn new() -> Self {
        Self {
            enabled: false,
            comparators: [FpbComparator::default(); FP_NUM_COMP],
        }
    }

    /// Read FP_CTRL register.
    pub fn read_ctrl(&self) -> u32 {
        let mut val = 0u32;
        if self.enabled {
            val |= 1; // ENABLE bit
        }
        // NUM_CODE in bits [7:4] (number of comparators)
        val |= (FP_NUM_COMP as u32) << 4;
        // REV field (revision 0)
        val
    }

    /// Write FP_CTRL register.
    pub fn write_ctrl(&mut self, value: u32) {
        // KEY bit (bit 1) must be 1 to write ENABLE
        if value & 0x02 != 0 {
            self.enabled = value & 0x01 != 0;
        }
    }

    /// Read a comparator register (index 0-based).
    /// Returns bits [31:30]=BP_MATCH, [28:2]=COMP address, [0]=ENABLE.
    pub fn read_comp(&self, index: usize) -> Option<u32> {
        let comp = self.comparators.get(index)?;
        let mut val = comp.address & 0x1FFF_FFFC; // bits [28:2]
        val |= comp.bp_match.to_bits(); // bits [31:30]
        if comp.enabled {
            val |= 1; // ENABLE bit
        }
        Some(val)
    }

    /// Write a comparator register.
    /// Bits [31:30]=BP_MATCH, [28:2]=COMP address, [0]=ENABLE.
    pub fn write_comp(&mut self, index: usize, value: u32) {
        if let Some(comp) = self.comparators.get_mut(index) {
            comp.address = value & 0x1FFF_FFFC;
            comp.enabled = value & 1 != 0;
            comp.bp_match = BpMatch::from_bits(value);
        }
    }

    /// Check if any enabled comparator matches the given PC address.
    /// Respects BP_MATCH field for halfword-granularity matching.
    pub fn matches(&self, pc: u32) -> bool {
        if !self.enabled {
            return false;
        }
        let pc_word = pc & 0x1FFF_FFFC; // word-aligned
        let pc_halfword = (pc >> 1) & 1; // 0=lower, 1=upper

        self.comparators.iter().any(|c| {
            if !c.enabled || (c.address & 0x1FFF_FFFC) != pc_word {
                return false;
            }
            match c.bp_match {
                BpMatch::Remap => false, // Not a breakpoint
                BpMatch::LowerHalfword => pc_halfword == 0,
                BpMatch::UpperHalfword => pc_halfword == 1,
                BpMatch::BothHalfwords => true,
            }
        })
    }

    /// Get all enabled breakpoint addresses (word-aligned).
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // --- DHCSR tests ---

    #[test]
    fn dhcsr_initial_state() {
        let regs = CoreDebugRegs::new();
        let val = regs.read_dhcsr(false, false);
        assert_eq!(val, 0, "initial DHCSR should be 0");
    }

    #[test]
    fn dhcsr_write_requires_key() {
        let mut regs = CoreDebugRegs::new();
        // Write without key — should be ignored
        regs.write_dhcsr(dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        assert_eq!(
            regs.read_dhcsr(false, false),
            0,
            "write without key should be ignored"
        );

        // Write with correct key
        regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        let val = regs.read_dhcsr(true, false);
        assert!(val & dhcsr::C_DEBUGEN != 0);
        assert!(val & dhcsr::C_HALT != 0);
        assert!(val & dhcsr::S_HALT != 0); // S_HALT reflects halted parameter
    }

    #[test]
    fn dhcsr_halt_changed_detection() {
        let mut regs = CoreDebugRegs::new();
        let (changed, _) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        assert!(changed, "halt should be detected as changed");

        let (changed, _) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        assert!(!changed, "same value should not be detected as changed");

        let (changed, _) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN);
        assert!(changed, "clearing halt should be detected as changed");
    }

    #[test]
    fn dhcsr_step_detection() {
        let mut regs = CoreDebugRegs::new();
        // Step without halt: should report step_requested
        let (_, step) = regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_STEP);
        assert!(step, "step without halt should request step");

        // Step with halt: should NOT report step (halt takes precedence)
        let (_, step) =
            regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN | dhcsr::C_STEP | dhcsr::C_HALT);
        assert!(!step, "step with halt should not request step");
    }

    #[test]
    fn dhcsr_status_bits() {
        let regs = CoreDebugRegs::new();
        // halted + sleeping
        let val = regs.read_dhcsr(true, true);
        assert!(val & dhcsr::S_HALT != 0);
        assert!(val & dhcsr::S_SLEEP != 0);

        // not halted, not sleeping
        let val = regs.read_dhcsr(false, false);
        assert!(val & dhcsr::S_HALT == 0);
        assert!(val & dhcsr::S_SLEEP == 0);
    }

    // --- DCRSR/DCRDR register access protocol ---

    #[test]
    fn dcrsr_read_register() {
        let mut regs = CoreDebugRegs::new();

        // Trigger register read (REGSEL=0, REGWnR=0 → read)
        let action = regs.write_dcrsr(0x0000); // Read R0
        assert_eq!(action, DcrsrAction::ReadReg { reg: 0 });
        assert!(regs.s_regrdy, "S_REGRDY should be set after DCRSR write");
    }

    #[test]
    fn dcrsr_write_register() {
        let mut regs = CoreDebugRegs::new();

        // Set data to write
        regs.write_dcrdr(0xDEADBEEF);

        // Trigger register write (REGSEL=5, REGWnR=1 → write)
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

        // Simulate: system reads R3=42, stores in DCRDR
        regs.set_dcrdr(42);
        assert_eq!(regs.read_dcrdr(), 42);
        assert!(regs.s_regrdy);
    }

    // --- FPB tests ---

    #[test]
    fn fpb_initial_state() {
        let fpb = FpbUnit::new();
        let ctrl = fpb.read_ctrl();
        assert_eq!(ctrl & 1, 0, "FPB should start disabled");
        assert_eq!((ctrl >> 4) & 0xF, FP_NUM_COMP as u32);
    }

    #[test]
    fn fpb_enable_disable() {
        let mut fpb = FpbUnit::new();

        // Enable (KEY bit must be set)
        fpb.write_ctrl(0x03); // KEY=1, ENABLE=1
        assert!(fpb.enabled);

        // Disable
        fpb.write_ctrl(0x02); // KEY=1, ENABLE=0
        assert!(!fpb.enabled);

        // Write without KEY — should not change
        fpb.write_ctrl(0x03);
        assert!(fpb.enabled);
        fpb.write_ctrl(0x00); // KEY=0 → ignored
        assert!(fpb.enabled);
    }

    #[test]
    fn fpb_comparator_set_and_match() {
        let mut fpb = FpbUnit::new();
        fpb.write_ctrl(0x03); // Enable FPB

        // Set comparator: addr=0x10000100, BP_MATCH=0b11 (both halfwords), ENABLE=1
        fpb.write_comp(0, (3 << 30) | 0x10000100 | 1);
        assert!(fpb.matches(0x10000100)); // lower halfword
        assert!(fpb.matches(0x10000102)); // upper halfword
        assert!(!fpb.matches(0x10000104)); // different word

        // Disable comparator → no match
        fpb.write_comp(0, 0x10000100); // ENABLE=0
        assert!(!fpb.matches(0x10000100));
    }

    #[test]
    fn fpb_halfword_matching() {
        let mut fpb = FpbUnit::new();
        fpb.write_ctrl(0x03);

        // Lower halfword only (BP_MATCH=0b01)
        fpb.write_comp(0, (1 << 30) | 0x10000100 | 1);
        assert!(fpb.matches(0x10000100)); // lower: match
        assert!(!fpb.matches(0x10000102)); // upper: no match

        // Upper halfword only (BP_MATCH=0b10)
        fpb.write_comp(0, (2 << 30) | 0x10000100 | 1);
        assert!(!fpb.matches(0x10000100)); // lower: no match
        assert!(fpb.matches(0x10000102)); // upper: match

        // Remap mode (BP_MATCH=0b00) → no breakpoint
        fpb.write_comp(0, 0x10000100 | 1); // bits [31:30] = 0 → Remap
        assert!(!fpb.matches(0x10000100));
        assert!(!fpb.matches(0x10000102));
    }

    #[test]
    fn fpb_disabled_unit_no_match() {
        let mut fpb = FpbUnit::new();
        // Set comparator with BP_MATCH=both, but don't enable FPB unit
        fpb.write_comp(0, (3 << 30) | 0x10000100 | 1);
        assert!(
            !fpb.matches(0x10000100),
            "disabled FPB unit should not match"
        );
    }

    #[test]
    fn fpb_read_comp_roundtrip() {
        let mut fpb = FpbUnit::new();
        // Use address within FPB range (bits [28:2], so max 0x1FFF_FFFC)
        fpb.write_comp(0, 0x10000100 | 1);
        let val = fpb.read_comp(0).unwrap();
        assert_eq!(val & 1, 1, "ENABLE bit should be set");
        assert_eq!(val & !1, 0x10000100, "address should be preserved");
    }

    #[test]
    fn fpb_multiple_comparators() {
        let mut fpb = FpbUnit::new();
        fpb.write_ctrl(0x03);
        fpb.write_comp(0, (3 << 30) | 0x10000100 | 1); // both halfwords
        fpb.write_comp(1, (1 << 30) | 0x10000200 | 1); // lower halfword

        assert!(fpb.matches(0x10000100));
        assert!(fpb.matches(0x10000200));
        assert!(!fpb.matches(0x10000300));

        let addrs = fpb.breakpoint_addrs();
        assert_eq!(addrs.len(), 2);
    }

    #[test]
    fn fpb_out_of_range_comp() {
        let fpb = FpbUnit::new();
        assert!(fpb.read_comp(FP_NUM_COMP).is_none());
    }
}
