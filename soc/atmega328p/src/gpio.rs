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
#[derive(Debug, Clone)]
pub struct GpioPort {
    /// Data direction (1=output, 0=input).
    pub ddr: u8,
    /// Output register / pull-up enable.
    pub port: u8,
    /// Pin input value (external state).
    pub pin_input: u8,
    /// Host-driven inputs; released inputs sample the internal pull-up.
    pub host_drive: u8,
}

impl Default for GpioPort {
    fn default() -> Self {
        Self {
            ddr: 0,
            port: 0,
            pin_input: 0,
            host_drive: u8::MAX,
        }
    }
}

impl GpioPort {
    /// Read PINx: for output pins returns PORTx value, for input pins returns pin_input.
    ///
    /// Released input pins sample the PORT pull-up; a driven input overrides it.
    pub fn read_pin(&self) -> u8 {
        (self.port & self.ddr)
            | (((self.pin_input & self.host_drive) | (self.port & !self.host_drive)) & !self.ddr)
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
        let port = GpioPort {
            ddr: 0xFF,
            port: 0xAB,
            ..Default::default()
        };
        assert_eq!(port.read_pin(), 0xAB);
    }

    #[test]
    fn input_pin_read() {
        let port = GpioPort {
            pin_input: 0xCD,
            ..Default::default()
        };
        assert_eq!(port.read_pin(), 0xCD);
    }

    #[test]
    fn mixed_direction() {
        let port = GpioPort {
            ddr: 0x0F,
            port: 0xAB,
            pin_input: 0xCD,
            ..Default::default()
        };
        assert_eq!(port.read_pin(), 0xCB);
    }

    #[test]
    fn released_input_follows_pullup_and_driven_low_wins() {
        let mut port = GpioPort {
            port: 0b100,
            host_drive: 0,
            ..Default::default()
        };
        assert_eq!(port.read_pin() & 0b100, 0b100);
        port.host_drive = 0b100;
        assert_eq!(port.read_pin() & 0b100, 0);
        port.pin_input = 0b100;
        assert_eq!(port.read_pin() & 0b100, 0b100);
    }

    #[test]
    fn pin_toggle() {
        let mut port = GpioPort {
            port: 0x0F,
            ..Default::default()
        };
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
            let p = GpioPort { ddr, port, pin_input, ..Default::default() };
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
            let mut p = GpioPort { ddr: 0, port: port_init, pin_input: 0, ..Default::default() };
            p.write_pin(toggle);
            prop_assert_eq!(p.port, port_init ^ toggle);
        }
    }
}
