//! ATmega328P GPIO ports (PORTB, PORTC, PORTD).
//!
//! Each port has three registers:
//! - DDRx: Data Direction Register (1=output, 0=input)
//! - PORTx: Output value (output mode) / pull-up enable (input mode)
//! - PINx: Input read / write-1-to-toggle PORTx
//!
//! I/O register addresses (data memory):
//! - PINB=0x23, DDRB=0x24, PORTB=0x25
//! - PINC=0x26, DDRC=0x27, PORTC=0x28
//! - PIND=0x29, DDRD=0x2A, PORTD=0x2B

/// A single GPIO port (8 pins).
#[derive(Debug, Clone, Default)]
pub struct GpioPort {
    /// Data direction (1=output, 0=input).
    pub ddr: u8,
    /// Output register / pull-up enable.
    pub port: u8,
    /// Pin input value (external state).
    pub pin_input: u8,
}

impl GpioPort {
    /// Read PINx: for output pins returns PORTx value, for input pins returns pin_input.
    ///
    /// Pull-up behavior: when DDR=0 and PORT=1, the MCU enables an internal pull-up.
    /// In our model, `pin_input` represents the resolved external state. The external
    /// circuit layer is responsible for incorporating pull-up effects when no external
    /// driver is present. `read_pin()` returns `pin_input` directly for input pins,
    /// allowing external drivers to override pull-ups.
    pub fn read_pin(&self) -> u8 {
        (self.port & self.ddr) | (self.pin_input & !self.ddr)
    }

    /// Write to PINx: toggle corresponding PORTx bits (write-1-to-toggle).
    pub fn write_pin(&mut self, value: u8) {
        self.port ^= value;
    }
}

/// All three GPIO ports on ATmega328P.
#[derive(Debug, Clone, Default)]
pub struct AvrGpio {
    pub portb: GpioPort,
    pub portc: GpioPort,
    pub portd: GpioPort,
}

impl AvrGpio {
    /// Handle I/O register read (data address 0x23-0x2B).
    pub fn io_read(&self, addr: u32) -> Option<u8> {
        match addr {
            0x23 => Some(self.portb.read_pin()),
            0x24 => Some(self.portb.ddr),
            0x25 => Some(self.portb.port),
            0x26 => Some(self.portc.read_pin()),
            0x27 => Some(self.portc.ddr),
            0x28 => Some(self.portc.port),
            0x29 => Some(self.portd.read_pin()),
            0x2A => Some(self.portd.ddr),
            0x2B => Some(self.portd.port),
            _ => None,
        }
    }

    /// Handle I/O register write (data address 0x23-0x2B).
    /// Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0x23 => {
                self.portb.write_pin(value);
                true
            }
            0x24 => {
                self.portb.ddr = value;
                true
            }
            0x25 => {
                self.portb.port = value;
                true
            }
            0x26 => {
                self.portc.write_pin(value);
                true
            }
            0x27 => {
                self.portc.ddr = value;
                true
            }
            0x28 => {
                self.portc.port = value;
                true
            }
            0x29 => {
                self.portd.write_pin(value);
                true
            }
            0x2A => {
                self.portd.ddr = value;
                true
            }
            0x2B => {
                self.portd.port = value;
                true
            }
            _ => false,
        }
    }

    /// Compute GPIO output state as a linear bitmask (PB=0-7, PC=8-14, PD=15-22).
    /// Only output-enabled pins are reflected.
    pub fn output_bitmask(&self) -> u32 {
        let pb = (self.portb.port & self.portb.ddr) as u32;
        // PORTC has only 7 pins (PC0-PC6), mask off bit 7
        let pc = ((self.portc.port & self.portc.ddr & 0x7F) as u32) << 8;
        let pd = ((self.portd.port & self.portd.ddr) as u32) << 15;
        pb | pc | pd
    }

    /// Compute GPIO output-enable bitmask (same linear mapping).
    pub fn output_enable_bitmask(&self) -> u32 {
        let pb = self.portb.ddr as u32;
        let pc = ((self.portc.ddr & 0x7F) as u32) << 8;
        let pd = (self.portd.ddr as u32) << 15;
        pb | pc | pd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_pin_read() {
        let mut port = GpioPort::default();
        port.ddr = 0xFF; // all output
        port.port = 0xAB;
        assert_eq!(port.read_pin(), 0xAB);
    }

    #[test]
    fn input_pin_read() {
        let mut port = GpioPort::default();
        port.ddr = 0x00; // all input
        port.pin_input = 0xCD;
        assert_eq!(port.read_pin(), 0xCD);
    }

    #[test]
    fn mixed_direction() {
        let mut port = GpioPort::default();
        port.ddr = 0x0F; // low nibble output, high nibble input
        port.port = 0xAB;
        port.pin_input = 0xCD;
        // Output bits: 0xAB & 0x0F = 0x0B
        // Input bits: 0xCD & 0xF0 = 0xC0
        assert_eq!(port.read_pin(), 0xCB);
    }

    #[test]
    fn pin_toggle() {
        let mut port = GpioPort::default();
        port.port = 0x0F;
        port.write_pin(0xFF);
        assert_eq!(port.port, 0xF0);
    }

    #[test]
    fn gpio_io_read_write() {
        let mut gpio = AvrGpio::default();
        gpio.io_write(0x24, 0xFF); // DDRB = all output
        gpio.io_write(0x25, 0x42); // PORTB = 0x42
        assert_eq!(gpio.io_read(0x24), Some(0xFF));
        assert_eq!(gpio.io_read(0x25), Some(0x42));
        assert_eq!(gpio.io_read(0x23), Some(0x42)); // PINB reads PORTB when output
    }

    #[test]
    fn output_bitmask() {
        let mut gpio = AvrGpio::default();
        gpio.portb.ddr = 0x20; // PB5 output
        gpio.portb.port = 0x20; // PB5 high
        assert_eq!(gpio.output_bitmask(), 0x20); // bit 5
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn pin_read_output_reflects_port(ddr: u8, port: u8, pin_input: u8) {
            let p = GpioPort { ddr, port, pin_input };
            let result = p.read_pin();
            for bit in 0..8 {
                let mask = 1 << bit;
                if ddr & mask != 0 {
                    // Output: reflects port value
                    prop_assert_eq!(result & mask, port & mask);
                } else {
                    // Input: pin_input is authoritative (pull-up handled externally)
                    prop_assert_eq!(result & mask, pin_input & mask);
                }
            }
        }

        #[test]
        fn pin_toggle_is_xor(port_init: u8, toggle: u8) {
            let mut p = GpioPort { ddr: 0, port: port_init, pin_input: 0 };
            p.write_pin(toggle);
            prop_assert_eq!(p.port, port_init ^ toggle);
        }
    }
}
