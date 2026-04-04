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
}

impl Default for AvrCpuState {
    fn default() -> Self {
        Self {
            r: [0; 32],
            pc: 0,
            sp: 0x08FF, // Top of SRAM for ATmega328P (RAMEND)
            sreg: 0,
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
}
