//! RP2350 SIO (single-cycle IO) — Phase R-2 vertical slice.
//!
//! Implements CPUID and the GPIO lo/hi banks. The RP2350 register layout
//! interleaves lo/hi pairs (datasheet §3.1.11), so the SET/CLR/XOR
//! offsets differ from RP2040:
//!
//! | offset | lo register   | offset | hi register      |
//! |--------|---------------|--------|------------------|
//! | 0x000  | CPUID         |        |                  |
//! | 0x004  | GPIO_IN       | 0x008  | GPIO_HI_IN       |
//! | 0x010  | GPIO_OUT      | 0x014  | GPIO_HI_OUT      |
//! | 0x018  | GPIO_OUT_SET  | 0x01C  | GPIO_HI_OUT_SET  |
//! | 0x020  | GPIO_OUT_CLR  | 0x024  | GPIO_HI_OUT_CLR  |
//! | 0x028  | GPIO_OUT_XOR  | 0x02C  | GPIO_HI_OUT_XOR  |
//! | 0x030  | GPIO_OE       | 0x034  | GPIO_HI_OE       |
//! | 0x038  | GPIO_OE_SET   | 0x03C  | GPIO_HI_OE_SET   |
//! | 0x040  | GPIO_OE_CLR   | 0x044  | GPIO_HI_OE_CLR   |
//! | 0x048  | GPIO_OE_XOR   | 0x04C  | GPIO_HI_OE_XOR   |
//!
//! The hi bank windows GPIO32-47 plus the QSPI/USB pins. Inter-core FIFO,
//! spinlocks, doorbells and TMDS arrive with multicore support (the M33
//! has hardware divide, so RP2040's SIO divider has no RP2350 counterpart).

use essiun_rp_common::gpio::GpioState;

/// Side effect of an SIO register write that the system loop must act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SioWriteEffect {
    None,
    /// A GPIO out/oe register changed — re-resolve pin state.
    GpioDirty,
}

/// RP2350 SIO block (Phase R-2 subset).
#[derive(Debug, Default)]
pub struct Sio {
    /// GPIO0-31.
    pub gpio: GpioState,
    /// GPIO32-47 + QSPI/USB pins (hi bank window).
    pub gpio_hi: GpioState,
}

impl Sio {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read an SIO register. Reads have no side effects in the R-2 subset.
    pub fn read(&self, core_id: u32, offset: u32) -> u32 {
        match offset {
            0x000 => core_id,           // CPUID
            0x004 => self.gpio.input(), // GPIO_IN
            0x008 => self.gpio_hi.input(),
            0x010 => self.gpio.out(), // GPIO_OUT
            0x014 => self.gpio_hi.out(),
            0x030 => self.gpio.oe(), // GPIO_OE
            0x034 => self.gpio_hi.oe(),
            _ => 0,
        }
    }

    /// Write an SIO register.
    pub fn write(&mut self, _core_id: u32, offset: u32, value: u32) -> SioWriteEffect {
        match offset {
            0x010 => self.gpio.set_out(value),
            0x014 => self.gpio_hi.set_out(value),
            0x018 => self.gpio.set_out_bits(value),
            0x01C => self.gpio_hi.set_out_bits(value),
            0x020 => self.gpio.clr_out_bits(value),
            0x024 => self.gpio_hi.clr_out_bits(value),
            0x028 => self.gpio.xor_out_bits(value),
            0x02C => self.gpio_hi.xor_out_bits(value),
            0x030 => self.gpio.set_oe(value),
            0x034 => self.gpio_hi.set_oe(value),
            0x038 => self.gpio.set_oe_bits(value),
            0x03C => self.gpio_hi.set_oe_bits(value),
            0x040 => self.gpio.clr_oe_bits(value),
            0x044 => self.gpio_hi.clr_oe_bits(value),
            0x048 => self.gpio.xor_oe_bits(value),
            0x04C => self.gpio_hi.xor_oe_bits(value),
            _ => return SioWriteEffect::None,
        }
        SioWriteEffect::GpioDirty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpuid_returns_core_id() {
        let sio = Sio::new();
        assert_eq!(sio.read(0, 0x000), 0);
        assert_eq!(sio.read(1, 0x000), 1);
    }

    #[test]
    fn out_set_clr_xor_lo_bank() {
        let mut sio = Sio::new();
        assert_eq!(sio.write(0, 0x018, 1 << 25), SioWriteEffect::GpioDirty);
        assert_eq!(sio.read(0, 0x010), 1 << 25);
        sio.write(0, 0x028, 1 << 25); // XOR off
        assert_eq!(sio.read(0, 0x010), 0);
        sio.write(0, 0x018, 0b11);
        sio.write(0, 0x020, 0b01); // CLR bit0
        assert_eq!(sio.read(0, 0x010), 0b10);
    }

    #[test]
    fn oe_registers_use_rp2350_offsets() {
        let mut sio = Sio::new();
        // 0x038 is OE_SET on RP2350 (0x024 on RP2040).
        sio.write(0, 0x038, 1 << 25);
        assert_eq!(sio.read(0, 0x030), 1 << 25);
        assert!(sio.gpio.pin_oe(25));
        // RP2040's OE_SET offset (0x024) is GPIO_HI_OUT_CLR here.
        let mut sio2 = Sio::new();
        sio2.write(0, 0x024, 1 << 25);
        assert_eq!(sio2.read(0, 0x030), 0, "0x024 must not touch lo OE");
    }

    #[test]
    fn hi_bank_is_independent() {
        let mut sio = Sio::new();
        sio.write(0, 0x01C, 1); // GPIO_HI_OUT_SET bit0 (= GPIO32)
        assert_eq!(sio.read(0, 0x014), 1);
        assert_eq!(sio.read(0, 0x010), 0, "lo bank untouched");
    }
}
