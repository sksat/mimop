//! AVR CPU state for ATmega328P.
//!
//! 8-bit RISC with 32 general-purpose registers, 16-bit PC (word-addressed),
//! 16-bit SP (byte-addressed, grows downward), and 8-bit SREG.

/// SREG bit positions.
pub const SREG_C: u8 = 0; // Carry
pub const SREG_Z: u8 = 1; // Zero
pub const SREG_N: u8 = 2; // Negative
pub const SREG_V: u8 = 3; // Overflow
pub const SREG_S: u8 = 4; // Sign (N xor V)
pub const SREG_H: u8 = 5; // Half Carry
pub const SREG_T: u8 = 6; // Bit Copy Storage
pub const SREG_I: u8 = 7; // Global Interrupt Enable

/// AVR CPU state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvrCpuState {
    /// General-purpose registers R0-R31.
    pub r: [u8; 32],
    /// Program counter (word address). ATmega328P uses 14 bits (16K words).
    pub pc: u32,
    /// Stack pointer (byte address). SPH:SPL.
    pub sp: u16,
    /// Status register: I|T|H|S|V|N|Z|C (bit 7..0).
    pub sreg: u8,
    /// One-shot signal raised by the WDR (Watchdog Reset) instruction.
    /// The system layer reads and clears this after each instruction to
    /// forward the event to the watchdog peripheral.
    pub wdr_pending: bool,
}

impl Default for AvrCpuState {
    fn default() -> Self {
        Self {
            r: [0; 32],
            pc: 0,
            sp: 0x08FF, // Top of SRAM for ATmega328P (RAMEND)
            sreg: 0,
            wdr_pending: false,
        }
    }
}

impl AvrCpuState {
    pub fn new() -> Self {
        Self::default()
    }

    // --- SREG flag accessors ---

    #[inline]
    pub fn flag(&self, bit: u8) -> bool {
        (self.sreg >> bit) & 1 != 0
    }

    #[inline]
    pub fn set_flag(&mut self, bit: u8, value: bool) {
        if value {
            self.sreg |= 1 << bit;
        } else {
            self.sreg &= !(1 << bit);
        }
    }

    #[inline]
    pub fn c(&self) -> bool {
        self.flag(SREG_C)
    }
    #[inline]
    pub fn z(&self) -> bool {
        self.flag(SREG_Z)
    }
    #[inline]
    pub fn n(&self) -> bool {
        self.flag(SREG_N)
    }
    #[inline]
    pub fn v(&self) -> bool {
        self.flag(SREG_V)
    }
    #[inline]
    pub fn s(&self) -> bool {
        self.flag(SREG_S)
    }
    #[inline]
    pub fn h(&self) -> bool {
        self.flag(SREG_H)
    }
    #[inline]
    pub fn i(&self) -> bool {
        self.flag(SREG_I)
    }

    /// Read 16-bit register pair (Rd+1:Rd). `d` must be even.
    #[inline]
    pub fn reg_pair(&self, d: u8) -> u16 {
        debug_assert!(d.is_multiple_of(2) && d < 32);
        u16::from_le_bytes([self.r[d as usize], self.r[(d + 1) as usize]])
    }

    /// Write 16-bit register pair (Rd+1:Rd). `d` must be even.
    #[inline]
    pub fn set_reg_pair(&mut self, d: u8, value: u16) {
        debug_assert!(d.is_multiple_of(2) && d < 32);
        let bytes = value.to_le_bytes();
        self.r[d as usize] = bytes[0];
        self.r[(d + 1) as usize] = bytes[1];
    }

    /// X register (R27:R26).
    #[inline]
    pub fn x_reg(&self) -> u16 {
        self.reg_pair(26)
    }
    /// Y register (R29:R28).
    #[inline]
    pub fn y_reg(&self) -> u16 {
        self.reg_pair(28)
    }
    /// Z register (R31:R30).
    #[inline]
    pub fn z_reg(&self) -> u16 {
        self.reg_pair(30)
    }

    /// Set X register.
    #[inline]
    pub fn set_x_reg(&mut self, v: u16) {
        self.set_reg_pair(26, v);
    }
    /// Set Y register.
    #[inline]
    pub fn set_y_reg(&mut self, v: u16) {
        self.set_reg_pair(28, v);
    }
    /// Set Z register.
    #[inline]
    pub fn set_z_reg(&mut self, v: u16) {
        self.set_reg_pair(30, v);
    }
}

// --- board::Registers trait implementation ---

const REG_NAMES: [&str; 32] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "r13", "r14",
    "r15", "r16", "r17", "r18", "r19", "r20", "r21", "r22", "r23", "r24", "r25", "r26", "r27",
    "r28", "r29", "r30", "r31",
];

impl essiun_core::board::Registers for AvrCpuState {
    fn get(&self, name: &str) -> Option<essiun_core::board::RegValue> {
        use essiun_core::board::RegValue;
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "sp" => Some(RegValue::U16(self.sp)),
            "sreg" => Some(RegValue::U8(self.sreg)),
            "pc" => Some(RegValue::U32(self.pc * 2)), // byte address
            _ => {
                let idx = name.strip_prefix('r')?.parse::<usize>().ok()?;
                if idx < 32 {
                    Some(RegValue::U8(self.r[idx]))
                } else {
                    None
                }
            }
        }
    }

    fn iter_entries(&self) -> Vec<essiun_core::board::RegEntry> {
        use essiun_core::board::{RegEntry, RegValue};
        let mut entries = Vec::with_capacity(35);
        for (i, name) in REG_NAMES.iter().enumerate() {
            entries.push(RegEntry {
                name,
                value: RegValue::U8(self.r[i]),
            });
        }
        entries.push(RegEntry {
            name: "sp",
            value: RegValue::U16(self.sp),
        });
        entries.push(RegEntry {
            name: "sreg",
            value: RegValue::U8(self.sreg),
        });
        entries.push(RegEntry {
            name: "pc",
            value: RegValue::U32(self.pc * 2),
        });
        entries
    }

    fn arch_name(&self) -> &'static str {
        "AVR"
    }

    fn pc_byte_addr(&self) -> u32 {
        self.pc * 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state() {
        let cpu = AvrCpuState::new();
        assert_eq!(cpu.r, [0; 32]);
        assert_eq!(cpu.pc, 0);
        assert_eq!(cpu.sp, 0x08FF);
        assert_eq!(cpu.sreg, 0);
    }

    #[test]
    fn flag_accessors() {
        let mut cpu = AvrCpuState::new();
        assert!(!cpu.c());
        cpu.set_flag(SREG_C, true);
        assert!(cpu.c());
        assert_eq!(cpu.sreg, 0x01);

        cpu.set_flag(SREG_I, true);
        assert!(cpu.i());
        assert_eq!(cpu.sreg, 0x81);

        cpu.set_flag(SREG_C, false);
        assert!(!cpu.c());
        assert_eq!(cpu.sreg, 0x80);
    }

    #[test]
    fn reg_pair_round_trip() {
        let mut cpu = AvrCpuState::new();
        cpu.set_reg_pair(24, 0xBEEF);
        assert_eq!(cpu.reg_pair(24), 0xBEEF);
        assert_eq!(cpu.r[24], 0xEF); // low byte
        assert_eq!(cpu.r[25], 0xBE); // high byte
    }

    #[test]
    fn xyz_registers() {
        let mut cpu = AvrCpuState::new();
        cpu.set_x_reg(0x1234);
        cpu.set_y_reg(0x5678);
        cpu.set_z_reg(0x9ABC);
        assert_eq!(cpu.x_reg(), 0x1234);
        assert_eq!(cpu.y_reg(), 0x5678);
        assert_eq!(cpu.z_reg(), 0x9ABC);
    }

    // --- board::Registers trait tests ---

    fn sample_cpu() -> AvrCpuState {
        let mut cpu = AvrCpuState::new();
        cpu.r[0] = 0xFF;
        cpu.r[26] = 0x10; // XL
        cpu.r[27] = 0x01; // XH
        cpu.pc = 0x0100; // word address
        cpu.sreg = 0b0100_0010; // Z + V
        cpu
    }

    #[test]
    fn trait_get_gpr_u8() {
        use essiun_core::board::{RegValue, Registers};
        let cpu = sample_cpu();
        assert_eq!(cpu.get("r0"), Some(RegValue::U8(0xFF)));
        assert_eq!(cpu.get("r31"), Some(RegValue::U8(0)));
        assert_eq!(cpu.get("R0"), Some(RegValue::U8(0xFF)));
    }

    #[test]
    fn trait_get_sp_u16() {
        use essiun_core::board::{RegValue, Registers};
        let cpu = sample_cpu();
        assert_eq!(cpu.get("sp"), Some(RegValue::U16(0x08FF)));
    }

    #[test]
    fn trait_get_pc_byte_addr() {
        use essiun_core::board::{RegValue, Registers};
        let cpu = sample_cpu();
        assert_eq!(cpu.get("pc"), Some(RegValue::U32(0x0200)));
    }

    #[test]
    fn trait_get_sreg() {
        use essiun_core::board::{RegValue, Registers};
        let cpu = sample_cpu();
        assert_eq!(cpu.get("sreg"), Some(RegValue::U8(0b0100_0010)));
    }

    #[test]
    fn trait_get_unknown() {
        use essiun_core::board::Registers;
        let cpu = sample_cpu();
        assert_eq!(cpu.get("lr"), None);
        assert_eq!(cpu.get("x0"), None);
        assert_eq!(cpu.get("r32"), None);
    }

    #[test]
    fn trait_iter_count() {
        use essiun_core::board::Registers;
        let cpu = sample_cpu();
        assert_eq!(cpu.iter_entries().len(), 35);
    }

    #[test]
    fn trait_pc_byte_addr() {
        use essiun_core::board::Registers;
        let cpu = sample_cpu();
        assert_eq!(cpu.pc_byte_addr(), 0x0200);
    }

    #[test]
    fn trait_arch_name() {
        use essiun_core::board::Registers;
        let cpu = sample_cpu();
        assert_eq!(cpu.arch_name(), "AVR");
    }
}
