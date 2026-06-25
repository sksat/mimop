/// CPU execution mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecMode {
    Thread,
    Handler,
}

/// APSR (Application Program Status Register) flags for Cortex-M33.
///
/// Extends M0+ with Q (saturation) and GE[3:0] (SIMD/DSP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Apsr {
    pub n: bool, // Negative
    pub z: bool, // Zero
    pub c: bool, // Carry
    pub v: bool, // Overflow
    pub q: bool, // Saturation (DSP)
    pub ge: u8,  // GE[3:0] (SIMD/DSP, lower 4 bits used)
}

impl Apsr {
    /// Pack APSR flags into xPSR bits.
    ///
    /// Layout: N[31] Z[30] C[29] V[28] Q[27] — GE[19:16]
    pub fn to_xpsr_bits(self) -> u32 {
        let mut bits = 0u32;
        if self.n {
            bits |= 1 << 31;
        }
        if self.z {
            bits |= 1 << 30;
        }
        if self.c {
            bits |= 1 << 29;
        }
        if self.v {
            bits |= 1 << 28;
        }
        if self.q {
            bits |= 1 << 27;
        }
        bits |= ((self.ge & 0xF) as u32) << 16;
        bits
    }

    /// Unpack APSR flags from xPSR bits.
    pub fn from_xpsr_bits(bits: u32) -> Self {
        Self {
            n: bits & (1 << 31) != 0,
            z: bits & (1 << 30) != 0,
            c: bits & (1 << 29) != 0,
            v: bits & (1 << 28) != 0,
            q: bits & (1 << 27) != 0,
            ge: ((bits >> 16) & 0xF) as u8,
        }
    }

    /// Update N and Z flags based on a 32-bit result. C and V unchanged.
    pub fn update_nz(&mut self, result: u32) {
        self.n = result & 0x8000_0000 != 0;
        self.z = result == 0;
    }
}

/// Cortex-M33 register file.
///
/// Pure register state — no execution control. Owned by `CpuState`.
///
/// Differences from M0+:
/// - BASEPRI / FAULTMASK (ARMv8-M)
/// - CONTROL has 4 bits (nPRIV, SPSEL, FPCA, SFPA)
/// - Apsr includes Q flag and GE[3:0]
/// - ITSTATE tracks If-Then block progress
#[derive(Debug, Clone)]
pub struct Registers {
    pub r: [u32; 13], // R0-R12
    pub sp_main: u32,
    pub sp_process: u32,
    pub lr: u32,
    pub pc: u32,
    pub apsr: Apsr,
    pub primask: bool,
    pub basepri: u8,     // 8-bit priority mask (upper 4 bits used on RP2350)
    pub faultmask: bool, // masks all exceptions except NMI
    pub control: u8,     // bit 0: nPRIV, bit 1: SPSEL, bit 2: FPCA, bit 3: SFPA
    pub mode: ExecMode,
    pub it_state: u8, // ITSTATE from EPSR (bits 26:25, 15:10)
    /// IPSR exception number (ARMv8-M xPSR[8:0]). 0 = Thread mode.
    /// Updated on exception entry/return so MRS / xPSR readers see the
    /// running exception number without depending on an out-of-band hook.
    pub exception_number: u16,
    /// FPv5-SP single-precision register file S0-S31.
    ///
    /// Stored as raw `u32` bit-patterns (not `f32`) so bit-exact
    /// load/store/VMOV preserve NaN payloads and signed zero. Arithmetic
    /// converts via `f32::from_bits` / `f32::to_bits` only at the point of
    /// computation (deferred to FPU step F1+). D0-D15 are not stored
    /// separately: each Dn is the little-endian view of the pair
    /// (S[2n], S[2n+1]) (low word = even S). Helpers for the D view land
    /// with the first VFP double-handling instruction (F1+).
    pub s: [u32; 32],
    /// FPSCR — floating-point status and control register.
    ///
    /// Reset value 0 is assumed for the PoC (NZCV cleared, RMode = RN,
    /// flush-to-zero off, default-NaN off). Exact ARMv8-M FPDSCR-driven
    /// reset semantics are deferred; see KNOWN LIMITATIONS.
    pub fpscr: u32,
}

impl Default for Registers {
    fn default() -> Self {
        Self {
            r: [0; 13],
            sp_main: 0,
            sp_process: 0,
            lr: 0,
            pc: 0,
            apsr: Apsr::default(),
            primask: false,
            basepri: 0,
            faultmask: false,
            control: 0,
            mode: ExecMode::Thread,
            it_state: 0,
            exception_number: 0,
            s: [0; 32],
            fpscr: 0,
        }
    }
}

impl Registers {
    /// Get the active stack pointer value.
    pub fn sp(&self) -> u32 {
        if self.mode == ExecMode::Handler || self.control & 0x02 == 0 {
            self.sp_main
        } else {
            self.sp_process
        }
    }

    /// Set the active stack pointer value.
    pub fn set_sp(&mut self, value: u32) {
        if self.mode == ExecMode::Handler || self.control & 0x02 == 0 {
            self.sp_main = value;
        } else {
            self.sp_process = value;
        }
    }

    /// Read a register by number (0-15).
    /// R13 = SP (active), R14 = LR, R15 = PC.
    pub fn read_reg(&self, reg: u8) -> u32 {
        match reg {
            0..=12 => self.r[reg as usize],
            13 => self.sp(),
            14 => self.lr,
            15 => self.pc,
            _ => panic!("invalid register number: {}", reg),
        }
    }

    /// Write a register by number (0-15).
    pub fn write_reg(&mut self, reg: u8, value: u32) {
        match reg {
            0..=12 => self.r[reg as usize] = value,
            13 => self.set_sp(value),
            14 => self.lr = value,
            15 => self.pc = value,
            _ => panic!("invalid register number: {}", reg),
        }
    }

    /// Architectural PC value: current instruction address + 4.
    pub fn architectural_pc(&self) -> u32 {
        self.pc.wrapping_add(4)
    }

    /// Base address for PC-relative loads (LDR Rd, [PC, #imm]).
    pub fn literal_base_pc(&self) -> u32 {
        self.architectural_pc() & !3
    }

    /// Pack xPSR for exception stacking.
    ///
    /// Layout:
    ///   [31:28] NZCV
    ///   [27]    Q
    ///   [26:25] ITSTATE[1:0]
    ///   [24]    T (always 1 in Thumb)
    ///   [19:16] GE[3:0]
    ///   [15:10] ITSTATE[7:2]
    ///   [8:0]   exception number (not tracked in R-1)
    pub fn xpsr(&self) -> u32 {
        let mut v = self.apsr.to_xpsr_bits();
        v |= 1 << 24; // T bit always set
        // Pack ITSTATE: bits [1:0] → xPSR[26:25], bits [7:2] → xPSR[15:10]
        let it = self.it_state as u32;
        v |= (it & 0x03) << 25; // ITSTATE[1:0] → bits 26:25
        v |= ((it >> 2) & 0x3F) << 10; // ITSTATE[7:2] → bits 15:10
        v |= (self.exception_number as u32) & 0x1FF; // IPSR[8:0]
        v
    }

    /// Restore APSR and ITSTATE from xPSR value (exception unstacking).
    pub fn restore_xpsr(&mut self, xpsr: u32) {
        self.apsr = Apsr::from_xpsr_bits(xpsr);
        // Unpack ITSTATE: xPSR[26:25] → bits [1:0], xPSR[15:10] → bits [7:2]
        let it_lo = (xpsr >> 25) & 0x03;
        let it_hi = (xpsr >> 10) & 0x3F;
        self.it_state = ((it_hi << 2) | it_lo) as u8;
        // Unpack IPSR — restored from stack frame so nested-return preserves
        // the outer exception number.
        self.exception_number = (xpsr & 0x1FF) as u16;
    }
}

// --- board::Registers trait implementation ---

const REG_NAMES: [&str; 13] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12",
];

impl essiun_core::board::Registers for Registers {
    fn get(&self, name: &str) -> Option<essiun_core::board::RegValue> {
        use essiun_core::board::RegValue;
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "sp" | "r13" => Some(RegValue::U32(self.sp())),
            "lr" | "r14" => Some(RegValue::U32(self.lr)),
            "pc" | "r15" => Some(RegValue::U32(self.pc)),
            "xpsr" => Some(RegValue::U32(self.xpsr())),
            _ => {
                let idx = name.strip_prefix('r')?.parse::<usize>().ok()?;
                if idx < 13 {
                    Some(RegValue::U32(self.r[idx]))
                } else {
                    None
                }
            }
        }
    }

    fn iter_entries(&self) -> Vec<essiun_core::board::RegEntry> {
        use essiun_core::board::{RegEntry, RegValue};
        let mut entries = Vec::with_capacity(17);
        for (i, name) in REG_NAMES.iter().enumerate() {
            entries.push(RegEntry {
                name,
                value: RegValue::U32(self.r[i]),
            });
        }
        entries.push(RegEntry {
            name: "sp",
            value: RegValue::U32(self.sp()),
        });
        entries.push(RegEntry {
            name: "lr",
            value: RegValue::U32(self.lr),
        });
        entries.push(RegEntry {
            name: "pc",
            value: RegValue::U32(self.pc),
        });
        entries.push(RegEntry {
            name: "xpsr",
            value: RegValue::U32(self.xpsr()),
        });
        entries
    }

    fn arch_name(&self) -> &'static str {
        "ARM"
    }

    fn pc_byte_addr(&self) -> u32 {
        self.pc
    }
}

/// Cortex-M33 CPU state.
///
/// Contains the register file plus execution control state.
#[derive(Debug, Clone, Default)]
pub struct CpuState {
    /// Register file.
    pub reg: Registers,
    /// Set by WFE instruction, consumed by system-level handler.
    pub wfe_requested: bool,
    /// Set by SEV instruction, consumed by system-level handler.
    pub sev_requested: bool,
}

impl std::ops::Deref for CpuState {
    type Target = Registers;
    fn deref(&self) -> &Registers {
        &self.reg
    }
}

impl std::ops::DerefMut for CpuState {
    fn deref_mut(&mut self) -> &mut Registers {
        &mut self.reg
    }
}

// ---------------------------------------------------------------------------
// CpuSnapshot impl for PropertyCheck evaluation (runner-only)
// ---------------------------------------------------------------------------

impl essiun_core::isa_spec::CpuSnapshot for CpuState {
    fn pc_byte_addr(&self) -> u64 {
        self.reg.pc as u64
    }

    fn gpr(&self, index: usize) -> Option<u64> {
        if index < 13 {
            Some(self.reg.r[index] as u64)
        } else if index == 14 {
            Some(self.reg.lr as u64)
        } else {
            None
        }
    }

    fn flag(&self, id: u8) -> Option<bool> {
        match id {
            0 => Some(self.reg.apsr.n),
            1 => Some(self.reg.apsr.z),
            2 => Some(self.reg.apsr.c),
            3 => Some(self.reg.apsr.v),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state() {
        let s = CpuState::default();
        assert_eq!(s.pc, 0);
        assert_eq!(s.sp(), 0);
        assert_eq!(s.mode, ExecMode::Thread);
        assert!(!s.primask);
        assert_eq!(s.basepri, 0);
        assert!(!s.faultmask);
        assert_eq!(s.it_state, 0);
    }

    #[test]
    fn sp_uses_msp_in_thread_default() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        assert_eq!(s.sp(), 0x20040000);
    }

    #[test]
    fn sp_uses_psp_when_spsel_set() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        s.reg.control = 0x02;
        assert_eq!(s.sp(), 0x20030000);
    }

    #[test]
    fn sp_uses_msp_in_handler_regardless_of_spsel() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        s.reg.control = 0x02;
        s.reg.mode = ExecMode::Handler;
        assert_eq!(s.sp(), 0x20040000);
    }

    #[test]
    fn read_write_reg() {
        let mut s = CpuState::default();
        s.write_reg(0, 42);
        assert_eq!(s.read_reg(0), 42);
        s.write_reg(12, 0xFF);
        assert_eq!(s.read_reg(12), 0xFF);
        s.write_reg(13, 0x20040000);
        assert_eq!(s.read_reg(13), 0x20040000);
        s.write_reg(14, 0xDEAD);
        assert_eq!(s.read_reg(14), 0xDEAD);
        s.write_reg(15, 0x1000);
        assert_eq!(s.read_reg(15), 0x1000);
    }

    #[test]
    fn architectural_pc_is_plus_4() {
        let mut s = CpuState::default();
        s.reg.pc = 0x20000000;
        assert_eq!(s.architectural_pc(), 0x20000004);
    }

    #[test]
    fn xpsr_nzcv_q_ge_roundtrip() {
        let mut s = CpuState::default();
        s.reg.apsr = Apsr {
            n: true,
            z: false,
            c: true,
            v: false,
            q: true,
            ge: 0b1010,
        };
        let xpsr = s.xpsr();
        assert_ne!(xpsr & (1 << 31), 0); // N
        assert_eq!(xpsr & (1 << 30), 0); // Z
        assert_ne!(xpsr & (1 << 29), 0); // C
        assert_eq!(xpsr & (1 << 28), 0); // V
        assert_ne!(xpsr & (1 << 27), 0); // Q
        assert_ne!(xpsr & (1 << 24), 0); // T
        assert_eq!((xpsr >> 16) & 0xF, 0b1010); // GE

        s.reg.apsr = Apsr::default();
        s.restore_xpsr(xpsr);
        assert!(s.apsr.n);
        assert!(!s.apsr.z);
        assert!(s.apsr.c);
        assert!(!s.apsr.v);
        assert!(s.apsr.q);
        assert_eq!(s.apsr.ge, 0b1010);
    }

    #[test]
    fn xpsr_itstate_roundtrip() {
        let mut s = CpuState::default();

        // Test with non-zero low bits: ITSTATE = 0b10110111
        // bits[1:0]=0b11 → xPSR[26:25], bits[7:2]=0b101101 → xPSR[15:10]
        s.reg.it_state = 0b1011_0111;
        let xpsr = s.xpsr();

        let it_lo = (xpsr >> 25) & 0x03;
        let it_hi = (xpsr >> 10) & 0x3F;
        assert_eq!(it_lo, 0b11);
        assert_eq!(it_hi, 0b101101);

        s.reg.it_state = 0;
        s.restore_xpsr(xpsr);
        assert_eq!(s.it_state, 0b1011_0111);

        // Also test with all bits set
        s.reg.it_state = 0xFF;
        let xpsr2 = s.xpsr();
        s.reg.it_state = 0;
        s.restore_xpsr(xpsr2);
        assert_eq!(s.it_state, 0xFF);
    }

    #[test]
    fn fpu_register_file_defaults_to_zero() {
        let s = CpuState::default();
        // S0-S31 all reset to 0.
        assert_eq!(s.reg.s, [0u32; 32]);
        // FPSCR resets to 0 (PoC assumption).
        assert_eq!(s.reg.fpscr, 0);
    }

    #[test]
    fn fpu_registers_hold_raw_bit_patterns() {
        let mut s = CpuState::default();
        // Bit-exact storage must preserve NaN payloads and signed zero
        // (no f32 round-trip that could canonicalise NaNs or -0.0).
        s.reg.s[0] = 0x7FC0_0001; // a signalling/payload-bearing NaN pattern
        s.reg.s[1] = 0x8000_0000; // -0.0
        s.reg.s[31] = 0xDEAD_BEEF;
        s.reg.fpscr = 1 << 31; // FPSCR.N set
        assert_eq!(s.reg.s[0], 0x7FC0_0001);
        assert_eq!(s.reg.s[1], 0x8000_0000);
        assert_eq!(s.reg.s[31], 0xDEAD_BEEF);
        assert_eq!(s.reg.fpscr, 1 << 31);
    }

    #[test]
    fn apsr_update_nz() {
        let mut apsr = Apsr {
            c: true,
            q: true,
            ..Default::default()
        };
        apsr.update_nz(0);
        assert!(apsr.z);
        assert!(!apsr.n);
        assert!(apsr.c); // unchanged
        assert!(apsr.q); // unchanged

        apsr.update_nz(0x80000000);
        assert!(!apsr.z);
        assert!(apsr.n);
    }
}
