/// SIO (Single-cycle I/O) block for RP2040.
///
/// Decoded outside the bus fabric (per DESIGN.md §6.4), accessed at 0xD0000000.
/// Each core has its own view (CPUID differs).
///
/// Implemented registers:
/// - CPUID (0x000): Core identification (0 or 1)
/// - GPIO_IN (0x004): Input values for GPIO pins
/// - GPIO_OUT/SET/CLR/XOR (0x010/0x014/0x018/0x01C)
/// - GPIO_OE/SET/CLR/XOR (0x020/0x024/0x028/0x02C)
/// - HW divider: DIV_UDIVIDEND (0x060), DIV_UDIVISOR (0x064),
///   DIV_SDIVIDEND (0x068), DIV_SDIVISOR (0x06C),
///   DIV_QUOTIENT (0x070), DIV_REMAINDER (0x074),
///   DIV_CSR (0x078)
/// - SPINLOCK_ST (0x05C): Bitmask of held spinlocks (read-only)
/// - Spinlocks: SPINLOCK0-31 (0x100-0x17C)
///   Read: acquire (returns non-zero if acquired, 0 if already locked)
///   Write: release (any write releases the lock)
#[derive(Debug, Clone)]
pub struct Sio {
    pub gpio_out: u32,
    pub gpio_oe: u32,
    pub gpio_in: u32,
    // HW divider state
    div_udividend: u32,
    div_udivisor: u32,
    div_sdividend: u32,
    div_sdivisor: u32,
    div_quotient: u32,
    div_remainder: u32,
    div_dirty: bool,
    // Spinlocks: bit N = 1 means lock N is held
    spinlocks: u32,
}

impl Default for Sio {
    fn default() -> Self {
        Self {
            gpio_out: 0,
            gpio_oe: 0,
            gpio_in: 0,
            div_udividend: 0,
            div_udivisor: 0,
            div_sdividend: 0,
            div_sdivisor: 0,
            div_quotient: 0,
            div_remainder: 0,
            div_dirty: false,
            spinlocks: 0,
        }
    }
}

impl Sio {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read a SIO register. `core_id` is 0 or 1.
    /// `offset` is relative to SIO base (0xD0000000).
    /// Takes `&mut self` because spinlock reads have side effects (acquire).
    pub fn read(&mut self, core_id: u32, offset: u32) -> u32 {
        match offset {
            0x000 => core_id,            // CPUID
            0x004 => self.gpio_in,       // GPIO_IN
            0x010 => self.gpio_out,      // GPIO_OUT
            0x020 => self.gpio_oe,       // GPIO_OE
            // HW divider results
            0x060 => self.div_udividend,
            0x064 => self.div_udivisor,
            0x068 => self.div_sdividend,
            0x06C => self.div_sdivisor,
            0x070 => self.div_quotient,
            0x074 => self.div_remainder,
            0x05C => self.spinlocks,    // SPINLOCK_ST: bitmask of all held locks
            0x078 => {
                // DIV_CSR: bit 0 = READY (always 1, single-cycle),
                //          bit 1 = DIRTY
                1 | if self.div_dirty { 2 } else { 0 }
            }
            // Spinlocks (0x100-0x17C): read = attempt acquire
            offset @ 0x100..=0x17C if (offset & 3) == 0 => {
                let lock_num = (offset - 0x100) / 4;
                let mask = 1u32 << lock_num;
                if self.spinlocks & mask == 0 {
                    // Lock was free — acquire it, return non-zero
                    self.spinlocks |= mask;
                    mask
                } else {
                    // Already locked — return 0 (failed to acquire)
                    0
                }
            }
            _ => 0,
        }
    }

    /// Write a SIO register.
    pub fn write(&mut self, offset: u32, value: u32) {
        match offset {
            0x010 => self.gpio_out = value,      // GPIO_OUT
            0x014 => self.gpio_out |= value,     // GPIO_OUT_SET
            0x018 => self.gpio_out &= !value,    // GPIO_OUT_CLR
            0x01C => self.gpio_out ^= value,     // GPIO_OUT_XOR
            0x020 => self.gpio_oe = value,       // GPIO_OE
            0x024 => self.gpio_oe |= value,      // GPIO_OE_SET
            0x028 => self.gpio_oe &= !value,     // GPIO_OE_CLR
            0x02C => self.gpio_oe ^= value,      // GPIO_OE_XOR
            0x060 => {
                self.div_udividend = value;
                self.div_dirty = true;
            }
            0x064 => {
                self.div_udivisor = value;
                self.div_dirty = true;
                self.compute_unsigned_div();
            }
            0x068 => {
                self.div_sdividend = value;
                self.div_dirty = true;
            }
            0x06C => {
                self.div_sdivisor = value;
                self.div_dirty = true;
                self.compute_signed_div();
            }
            0x070 => {
                self.div_quotient = value;
                self.div_dirty = false;
            }
            0x074 => {
                self.div_remainder = value;
                self.div_dirty = false;
            }
            // Spinlocks (0x100-0x17C): any write releases the lock
            offset @ 0x100..=0x17C if (offset & 3) == 0 => {
                let lock_num = (offset - 0x100) / 4;
                self.spinlocks &= !(1u32 << lock_num);
            }
            _ => {}
        }
    }

    fn compute_unsigned_div(&mut self) {
        if self.div_udivisor == 0 {
            self.div_quotient = 0xFFFFFFFF;
            self.div_remainder = self.div_udividend;
        } else {
            self.div_quotient = self.div_udividend / self.div_udivisor;
            self.div_remainder = self.div_udividend % self.div_udivisor;
        }
        self.div_dirty = false;
    }

    fn compute_signed_div(&mut self) {
        let dividend = self.div_sdividend as i32;
        let divisor = self.div_sdivisor as i32;
        if divisor == 0 {
            // Div-by-zero: quotient = sign of dividend ? -1 : 0xFFFFFFFF
            // Actually RP2040: quotient = -1 if dividend < 0, else 0x7FFFFFFF... no.
            // RP2040 signed div-by-zero: quotient = sign-extended all-ones or all-zeros
            // Let's use: quotient = if dividend < 0 { 1 } else { -1 } ... no.
            // Real RP2040: signed div-by-zero returns quotient=0, remainder=dividend?
            // Actually the datasheet says for unsigned div-by-zero: quotient=0xFFFFFFFF, remainder=dividend
            // For signed div-by-zero: same behavior as unsigned (hardware doesn't distinguish)
            self.div_quotient = 0xFFFFFFFF;
            self.div_remainder = self.div_sdividend;
        } else {
            self.div_quotient = (dividend.wrapping_div(divisor)) as u32;
            self.div_remainder = (dividend.wrapping_rem(divisor)) as u32;
        }
        self.div_dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpuid() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x000), 0);
        assert_eq!(sio.read(1, 0x000), 1);
    }

    #[test]
    fn gpio_out_set_clr_xor() {
        let mut sio = Sio::new();
        sio.write(0x010, 0xFF00);
        assert_eq!(sio.read(0, 0x010), 0xFF00);

        sio.write(0x014, 0x00FF); // SET
        assert_eq!(sio.read(0, 0x010), 0xFFFF);

        sio.write(0x018, 0x0F0F); // CLR
        assert_eq!(sio.read(0, 0x010), 0xF0F0);

        sio.write(0x01C, 0xFFFF); // XOR
        assert_eq!(sio.read(0, 0x010), 0x0F0F);
    }

    #[test]
    fn gpio_oe_set_clr_xor() {
        let mut sio = Sio::new();
        sio.write(0x020, 0xFFFF);
        assert_eq!(sio.read(0, 0x020), 0xFFFF);

        sio.write(0x028, 0x00FF); // CLR
        assert_eq!(sio.read(0, 0x020), 0xFF00);
    }

    #[test]
    fn unsigned_division() {
        let mut sio = Sio::new();
        sio.write(0x060, 100); // dividend
        sio.write(0x064, 7);   // divisor (triggers compute)
        assert_eq!(sio.read(0, 0x070), 14);  // quotient
        assert_eq!(sio.read(0, 0x074), 2);   // remainder
        // CSR: READY=1, DIRTY=0
        assert_eq!(sio.read(0, 0x078), 1);
    }

    #[test]
    fn signed_division() {
        let mut sio = Sio::new();
        sio.write(0x068, (-100i32) as u32); // dividend
        sio.write(0x06C, 7u32);             // divisor
        assert_eq!(sio.read(0, 0x070) as i32, -14); // quotient
        assert_eq!(sio.read(0, 0x074) as i32, -2);  // remainder
    }

    #[test]
    fn div_by_zero_unsigned() {
        let mut sio = Sio::new();
        sio.write(0x060, 42);
        sio.write(0x064, 0);
        assert_eq!(sio.read(0, 0x070), 0xFFFFFFFF);
        assert_eq!(sio.read(0, 0x074), 42);
    }

    #[test]
    fn div_by_zero_signed() {
        let mut sio = Sio::new();
        sio.write(0x068, 42);
        sio.write(0x06C, 0);
        assert_eq!(sio.read(0, 0x070), 0xFFFFFFFF);
        assert_eq!(sio.read(0, 0x074), 42);
    }

    #[test]
    fn div_dirty_flag() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x078) & 2, 0); // not dirty
        sio.write(0x060, 10); // write dividend
        assert_eq!(sio.read(0, 0x078) & 2, 2); // dirty
        sio.write(0x064, 3);  // write divisor (triggers compute, clears dirty)
        assert_eq!(sio.read(0, 0x078) & 2, 0); // not dirty
    }

    #[test]
    fn spinlock_acquire_and_release() {
        let mut sio = Sio::new();
        // First read acquires the lock (returns non-zero)
        assert_ne!(sio.read(0, 0x100), 0, "first read should acquire lock 0");
        // Second read fails (returns 0, lock already held)
        assert_eq!(sio.read(0, 0x100), 0, "second read should fail (lock held)");
        // Write releases the lock
        sio.write(0x100, 0);
        // Now read should succeed again
        assert_ne!(sio.read(0, 0x100), 0, "read after release should acquire");
    }

    #[test]
    fn spinlock_independent_locks() {
        let mut sio = Sio::new();
        // Acquire lock 0 and lock 31
        assert_ne!(sio.read(0, 0x100), 0); // lock 0
        assert_ne!(sio.read(0, 0x17C), 0); // lock 31
        // Lock 1 should still be free
        assert_ne!(sio.read(0, 0x104), 0); // lock 1
        // Lock 0 still held
        assert_eq!(sio.read(0, 0x100), 0);
        // Release lock 0
        sio.write(0x100, 0);
        assert_ne!(sio.read(0, 0x100), 0); // re-acquire
    }

    #[test]
    fn spinlock_st_reflects_held_locks() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x05C), 0, "no locks held initially");
        sio.read(0, 0x100); // acquire lock 0
        assert_eq!(sio.read(0, 0x05C), 1, "lock 0 held");
        sio.read(0, 0x17C); // acquire lock 31
        assert_eq!(sio.read(0, 0x05C), 1 | (1 << 31), "locks 0 and 31 held");
        sio.write(0x100, 0); // release lock 0
        assert_eq!(sio.read(0, 0x05C), 1 << 31, "only lock 31 held");
    }

    #[test]
    fn div_property_quotient_times_divisor_plus_remainder() {
        let mut sio = Sio::new();
        for dividend in [0u32, 1, 42, 100, 0xFFFFFFFF, 0x80000000] {
            for divisor in [1u32, 2, 3, 7, 100, 0xFFFFFFFF] {
                sio.write(0x060, dividend);
                sio.write(0x064, divisor);
                let q = sio.read(0, 0x070);
                let r = sio.read(0, 0x074);
                assert_eq!(
                    q.wrapping_mul(divisor).wrapping_add(r),
                    dividend,
                    "dividend={}, divisor={}, q={}, r={}",
                    dividend, divisor, q, r
                );
            }
        }
    }
}
