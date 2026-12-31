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
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GpioPort {
    pub(crate) clko: bool,
    /// Data direction (1=output, 0=input).
    pub ddr: u8,
    /// Output register / pull-up enable.
    port: u8,
    /// Pin input value (external state).
    pin_input: u8,
    /// Host-driven inputs; released inputs sample the internal pull-up.
    host_drive: u8,
    effective_input: u8,
    pub(crate) override_mask: u8,
    driven: u8,
}

impl Default for GpioPort {
    fn default() -> Self {
        Self {
            clko: false,
            ddr: 0,
            port: 0,
            pin_input: 0,
            host_drive: u8::MAX,
            effective_input: 0,
            override_mask: 0,
            driven: 0,
        }
    }
}

impl GpioPort {
    pub fn reset(&mut self) {
        *self = Self {
            pin_input: self.pin_input,
            host_drive: self.host_drive,
            ..Self::default()
        };
        self.refresh_input();
    }
    /// Read PINx: for output pins returns the driven level, for input pins returns pin_input.
    ///
    /// Released input pins sample the PORT pull-up; a driven input overrides it.
    pub fn read_pin(&self) -> u8 {
        (self.driven & self.ddr) | (self.effective_input & !self.ddr)
    }

    fn refresh_input(&mut self) {
        self.effective_input = ((self.pin_input & self.host_drive)
            | (self.port & !self.host_drive))
            & !u8::from(self.clko);
    }

    pub fn port(&self) -> u8 {
        self.port
    }

    pub fn pin_input(&self) -> u8 {
        self.pin_input
    }

    pub(crate) fn override_port(&mut self, mask: u8, value: u8) {
        self.override_mask = mask;
        self.driven = ((value & mask) | (self.port & !mask)) & !u8::from(self.clko);
    }
    pub fn set_port(&mut self, value: u8) {
        self.driven = ((self.driven & self.override_mask) | (value & !self.override_mask))
            & !u8::from(self.clko);
        self.port = value;
        self.refresh_input();
    }

    pub fn set_pin_input(&mut self, value: u8) {
        self.pin_input = value;
        self.refresh_input();
    }

    pub fn set_host_input(&mut self, drive: u8, level: u8) {
        self.host_drive = drive;
        self.pin_input = level;
        self.refresh_input();
    }

    /// Write to PINx: toggle corresponding PORTx bits (write-1-to-toggle).
    pub fn write_pin(&mut self, value: u8) {
        self.set_port(self.port ^ value);
    }
}

/// All three GPIO ports on ATmega328P.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AvrGpio {
    pub portb: GpioPort,
    pub portc: GpioPort,
    pub portd: GpioPort,
}

impl AvrGpio {
    pub fn reset(&mut self) {
        self.portb.reset();
        self.portc.reset();
        self.portd.reset();
    }
    /// Handle I/O register read (data address 0x23-0x2B).
    pub fn io_read(&self, addr: u32) -> Option<u8> {
        match addr {
            0x23 => Some(self.portb.read_pin()),
            0x24 => Some(self.portb.ddr),
            0x25 => Some(self.portb.port()),
            0x26 => Some(self.portc.read_pin()),
            0x27 => Some(self.portc.ddr),
            0x28 => Some(self.portc.port()),
            0x29 => Some(self.portd.read_pin()),
            0x2A => Some(self.portd.ddr),
            0x2B => Some(self.portd.port()),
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
                self.portb.set_port(value);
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
                self.portc.set_port(value);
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
                self.portd.set_port(value);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn pads(&self) -> u64 {
        self.portb.read_pin() as u64
            | ((self.portc.read_pin() as u64 & 127) << 8)
            | ((self.portd.read_pin() as u64) << 15)
    }
    /// Compute GPIO output state as a linear bitmask (PB=0-7, PC=8-14, PD=15-22).
    /// Only output-enabled pins are reflected.
    pub fn output_bitmask(&self) -> u32 {
        let pb = (self.portb.read_pin() & self.portb.ddr) as u32;
        // PORTC has only 7 pins (PC0-PC6), mask off bit 7
        let pc = ((self.portc.port() & self.portc.ddr & 0x7F) as u32) << 8;
        let pd = ((self.portd.read_pin() & self.portd.ddr) as u32) << 15;
        pb | pc | pd
    }

    /// Compute GPIO output-enable bitmask (same linear mapping).
    pub fn output_enable_bitmask(&self) -> u32 {
        let pb = u32::from(self.portb.ddr) | u32::from(self.portb.clko);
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
            driven: 0xAB,
            ..Default::default()
        };
        assert_eq!(port.read_pin(), 0xAB);
    }

    #[test]
    fn input_pin_read() {
        let mut port = GpioPort::default();
        port.set_pin_input(0xCD);
        assert_eq!(port.read_pin(), 0xCD);
    }

    #[test]
    fn mixed_direction() {
        let mut port = GpioPort {
            ddr: 0x0F,
            ..Default::default()
        };
        port.set_port(0xAB);
        port.set_pin_input(0xCD);
        assert_eq!(port.read_pin(), 0xCB);
    }

    #[test]
    fn released_input_follows_pullup_and_driven_low_wins() {
        let mut port = GpioPort::default();
        port.set_port(0b100);
        port.set_host_input(0, 0);
        assert_eq!(port.read_pin() & 0b100, 0b100);
        port.set_host_input(0b100, 0);
        assert_eq!(port.read_pin() & 0b100, 0);
        port.set_pin_input(0b100);
        assert_eq!(port.read_pin() & 0b100, 0b100);
    }

    #[test]
    fn port_write_and_toggle_refresh_released_input() {
        let mut gpio = AvrGpio::default();
        gpio.portb.set_host_input(0, 0);
        gpio.io_write(0x25, 0b100);
        assert_eq!(gpio.io_read(0x23), Some(0b100));
        gpio.io_write(0x23, 0b100);
        assert_eq!(gpio.io_read(0x23), Some(0));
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
        gpio.portb.set_port(0x20); // PB5 high
        assert_eq!(gpio.output_bitmask(), 0x20); // bit 5
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn pin_read_matches_pullup_merge_after_updates(
            ddr: u8, initial_port: u8, written_port: u8,
            toggle: u8, drive: u8, level: u8,
        ) {
            let mut p = GpioPort { ddr, ..Default::default() };
            p.set_port(initial_port);
            p.set_host_input(drive, level);
            p.set_port(written_port);
            p.write_pin(toggle);
            let port = written_port ^ toggle;
            let expected = (port & ddr)
                | (((level & drive) | (port & !drive)) & !ddr);
            prop_assert_eq!(p.read_pin(), expected);
        }

        #[test]
        fn pin_read_output_reflects_port(ddr: u8, port: u8, pin_input: u8) {
            let mut p = GpioPort { ddr, ..Default::default() };
            p.set_port(port);
            p.set_pin_input(pin_input);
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

impl mimop::state::RestoreState for AvrGpio {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
