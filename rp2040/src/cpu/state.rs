/// CPU execution mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecMode {
    Thread,
    Handler,
}

/// APSR (Application Program Status Register) flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Apsr {
    pub n: bool, // Negative
    pub z: bool, // Zero
    pub c: bool, // Carry
    pub v: bool, // Overflow
}

impl Apsr {
    /// Pack APSR flags into the upper bits of xPSR (bits [31:28]).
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
        bits
    }

    /// Unpack APSR flags from xPSR bits.
    pub fn from_xpsr_bits(bits: u32) -> Self {
        Self {
            n: bits & (1 << 31) != 0,
            z: bits & (1 << 30) != 0,
            c: bits & (1 << 29) != 0,
            v: bits & (1 << 28) != 0,
        }
    }

    /// Update N and Z flags based on a 32-bit result. C and V unchanged.
    pub fn update_nz(&mut self, result: u32) {
        self.n = result & 0x80000000 != 0;
        self.z = result == 0;
    }
}

/// Cortex-M0+ CPU register state.
///
/// Register layout:
/// - `r[0..=12]`: General-purpose registers R0-R12
/// - SP is stored separately as MSP/PSP; `sp()` returns the active one
/// - `lr`: Link Register (R14)
/// - `pc`: Program Counter (R15) — stores current instruction address
#[derive(Debug, Clone)]
pub struct CpuState {
    pub r: [u32; 13], // R0-R12
    pub sp_main: u32,
    pub sp_process: u32,
    pub lr: u32,
    pub pc: u32,
    pub apsr: Apsr,
    pub primask: bool,
    pub control: u8, // bit 0: nPRIV, bit 1: SPSEL
    pub mode: ExecMode,
    /// Set by WFE instruction, consumed by system-level handler.
    pub wfe_requested: bool,
    /// Set by SEV instruction, consumed by system-level handler.
    pub sev_requested: bool,
}

impl Default for CpuState {
    fn default() -> Self {
        Self {
            r: [0; 13],
            sp_main: 0,
            sp_process: 0,
            lr: 0,
            pc: 0,
            apsr: Apsr::default(),
            primask: false,
            control: 0,
            mode: ExecMode::Thread,
            wfe_requested: false,
            sev_requested: false,
        }
    }
}

impl CpuState {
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
    /// Note: When reading PC during instruction execution, the architectural
    /// value is `pc + 4`. Use `architectural_pc()` for that.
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
    /// Writing R15 updates PC (caller must handle Thumb bit if needed).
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
    /// This is what ARM defines as the "PC" value when read during execution.
    pub fn architectural_pc(&self) -> u32 {
        self.pc.wrapping_add(4)
    }

    /// Base address for PC-relative loads (LDR Rd, [PC, #imm]).
    /// Equals `architectural_pc() & !3` (word-aligned).
    pub fn literal_base_pc(&self) -> u32 {
        self.architectural_pc() & !3
    }

    /// Pack xPSR for exception stacking.
    /// Bits [31:28] = NZCV, bit [24] = T (Thumb, always 1 on M0+).
    pub fn xpsr(&self) -> u32 {
        self.apsr.to_xpsr_bits() | (1 << 24) // T bit always set
    }

    /// Restore APSR from xPSR value (exception unstacking).
    pub fn restore_xpsr(&mut self, xpsr: u32) {
        self.apsr = Apsr::from_xpsr_bits(xpsr);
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
    }

    // Thread mode defaults to MSP (SPSEL=0)
    #[test]
    fn sp_uses_msp_in_thread_default() {
        let s = CpuState {
            sp_main: 0x20040000,
            sp_process: 0x20030000,
            ..Default::default()
        };
        assert_eq!(s.sp(), 0x20040000);
    }

    // Thread mode with SPSEL=1 uses PSP
    #[test]
    fn sp_uses_psp_when_spsel_set() {
        let s = CpuState {
            sp_main: 0x20040000,
            sp_process: 0x20030000,
            control: 0x02, // SPSEL=1
            ..Default::default()
        };
        assert_eq!(s.sp(), 0x20030000);
    }

    // Handler mode always uses MSP, even when SPSEL=1
    #[test]
    fn sp_uses_msp_in_handler_regardless_of_spsel() {
        let s = CpuState {
            sp_main: 0x20040000,
            sp_process: 0x20030000,
            control: 0x02, // SPSEL=1
            mode: ExecMode::Handler,
            ..Default::default()
        };
        assert_eq!(s.sp(), 0x20040000);
    }

    // read_reg/write_reg cover R0-R12, SP(R13), LR(R14), PC(R15)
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

    // architectural_pc() = current PC + 4 (ARMv6-M reads PC as instruction address + 4)
    #[test]
    fn architectural_pc_is_plus_4() {
        let s = CpuState {
            pc: 0x20000000,
            ..Default::default()
        };
        assert_eq!(s.architectural_pc(), 0x20000004);
    }

    // LDR literal uses (PC+4) & ~3 as base: halfword-aligned PC still yields word-aligned base
    #[test]
    fn literal_base_pc_is_word_aligned() {
        let s = CpuState {
            pc: 0x20000002,
            ..Default::default()
        };
        assert_eq!(s.literal_base_pc(), 0x20000004); // (0x20000006) & !3 = 0x20000004
    }

    // xpsr() packs APSR flags + T-bit; restore_xpsr() unpacks them back
    #[test]
    fn xpsr_roundtrip() {
        let mut s = CpuState {
            apsr: Apsr {
                n: true,
                z: false,
                c: true,
                v: false,
            },
            ..Default::default()
        };
        let xpsr = s.xpsr();
        assert_eq!(xpsr & (1 << 31), 1 << 31); // N
        assert_eq!(xpsr & (1 << 30), 0); // Z
        assert_eq!(xpsr & (1 << 29), 1 << 29); // C
        assert_eq!(xpsr & (1 << 28), 0); // V
        assert_eq!(xpsr & (1 << 24), 1 << 24); // T

        // Clear APSR then restore from packed xPSR — flags should be recovered
        s.apsr = Apsr::default();
        s.restore_xpsr(xpsr);
        assert!(s.apsr.n);
        assert!(!s.apsr.z);
        assert!(s.apsr.c);
        assert!(!s.apsr.v);
    }

    // update_nz sets N/Z from result value, but must preserve C and V
    #[test]
    fn apsr_update_nz() {
        let mut apsr = Apsr {
            c: true,
            ..Default::default()
        };
        apsr.update_nz(0);
        assert!(apsr.z);
        assert!(!apsr.n);
        assert!(apsr.c); // preserved

        apsr.update_nz(0x80000000);
        assert!(!apsr.z);
        assert!(apsr.n);
        assert!(apsr.c); // still preserved
    }
}
