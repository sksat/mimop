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

/// What a peripheral does to the pins of a port (section 14.3). Pairs hold a mask and its levels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Pins {
    /// Pins that leave DDR, and whether they are outputs.
    pub(crate) direction: (u8, u8),
    /// Pins that leave PORT. They need DDR or `direction` to drive.
    pub(crate) output: (u8, u8),
    /// What components and hosts outside the chip drive.
    pub(crate) wires: (u8, u8),
}

/// A single GPIO port (8 pins).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GpioPort {
    /// The clock output holds its pin low for the other functions.
    clko: bool,
    /// Data direction (1=output, 0=input).
    ddr: u8,
    /// Output register / pull-up enable.
    port: u8,
    /// Pin input value (external state).
    pin_input: u8,
    /// Host-driven inputs; released inputs sample the internal pull-up.
    host_drive: u8,
    effective_input: u8,
    /// Compare outputs of the timers.
    pub(crate) override_mask: u8,
    override_level: u8,
    serial: Pins,
    driven: u8,
    /// MCUCR.PUD switches all pull-ups off.
    pull_ups_off: bool,
    /// Pins that serve as clock or reset pins. Their DDR, PORT and PIN bits read 0 (section 14.3).
    dedicated: u8,
    /// PIN bits that read 0, because DIDR or the use of the pin disables the digital input.
    input_off: u8,
    /// Pins that the chip drives, and the level of all pins. Every step reads them,
    /// so they are kept up to date by [`GpioPort::refresh`].
    outputs: u8,
    level: u8,
    /// PINx: `level` without `input_off`.
    pin: u8,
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
            override_level: 0,
            serial: Pins::default(),
            driven: 0,
            pull_ups_off: false,
            dedicated: 0,
            input_off: 0,
            outputs: 0,
            level: 0,
            pin: 0,
        }
    }
}

impl GpioPort {
    pub fn reset(&mut self) {
        *self = Self {
            pin_input: self.pin_input,
            host_drive: self.host_drive,
            dedicated: self.dedicated,
            input_off: self.dedicated,
            ..Self::default()
        };
        self.refresh_input();
    }
    /// Read PINx: for output pins returns the driven level, for input pins returns pin_input.
    ///
    /// Released input pins sample the PORT pull-up; a driven input overrides it.
    #[inline(always)]
    pub fn read_pin(&self) -> u8 {
        self.pin
    }

    /// The level of the pins, which the digital input does not limit.
    #[inline(always)]
    pub(crate) fn level(&self) -> u8 {
        self.level
    }

    /// The pins that the chip drives.
    #[inline(always)]
    pub(crate) fn outputs(&self) -> u8 {
        self.outputs
    }

    fn refresh(&mut self) {
        let (mask, direction) = self.serial.direction;
        self.outputs = self.ddr & !mask | direction;
        self.level = (self.driven & self.outputs) | (self.effective_input & !self.outputs);
        self.pin = self.level & !self.input_off;
    }

    /// Of these pins, those that the chip or something outside pulls low.
    pub(crate) fn driven_low(&self, pins: u8) -> u8 {
        pins & !self.level() & (self.outputs() | self.host_drive | self.serial.wires.0)
    }

    /// Of these pins, those that something outside pulls low, apart from components and hosts
    /// of the serial interfaces.
    pub(crate) fn held_low(&self, pins: u8) -> u8 {
        pins & self.host_drive & !self.pin_input
    }

    /// Connect the serial interfaces to the pins.
    #[inline]
    pub(crate) fn connect(&mut self, pins: Pins) {
        if self.serial != pins {
            self.serial = pins;
            self.refresh_output();
            self.refresh_input();
        }
    }

    fn refresh_output(&mut self) {
        let (mask, level) = self.serial.output;
        self.driven = (self.port & !(self.override_mask | mask) | self.override_level | level)
            & !u8::from(self.clko);
        self.refresh();
    }

    fn refresh_input(&mut self) {
        let (wires, level) = self.serial.wires;
        let outside = (self.pin_input & self.host_drive) | (self.pull_ups() & !self.host_drive);
        self.effective_input = (outside & !wires | level) & !u8::from(self.clko);
        self.refresh();
    }

    /// Pins whose pull-up is on while they are inputs.
    pub(crate) fn pull_ups(&self) -> u8 {
        if self.pull_ups_off { 0 } else { self.port }
    }

    pub(crate) fn set_pull_ups_off(&mut self, off: bool) {
        self.pull_ups_off = off;
        self.refresh_input();
    }

    pub(crate) fn set_dedicated(&mut self, pins: u8) {
        self.dedicated = pins;
        self.input_off |= pins;
        self.set_ddr(self.ddr);
        self.set_port(self.port);
    }

    /// Disable the digital inputs that a DIDR register selects.
    pub(crate) fn set_didr(&mut self, pins: u8) {
        self.input_off = pins | self.dedicated;
        self.refresh();
    }

    pub(crate) fn set_clock_output(&mut self, on: bool) {
        if self.clko != on {
            self.clko = on;
            self.refresh_output();
            self.refresh_input();
        }
    }

    pub fn ddr(&self) -> u8 {
        self.ddr
    }

    pub fn set_ddr(&mut self, value: u8) {
        self.ddr = value & !self.dedicated;
        self.refresh();
    }

    pub fn port(&self) -> u8 {
        self.port
    }

    pub fn pin_input(&self) -> u8 {
        self.pin_input
    }

    pub(crate) fn override_port(&mut self, mask: u8, value: u8) {
        self.override_mask = mask;
        self.override_level = value & mask;
        self.refresh_output();
    }
    pub fn set_port(&mut self, value: u8) {
        self.port = value & !self.dedicated;
        self.refresh_output();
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
    /// When software last wrote a port, and what PINB, PINC and PIND read before.
    written: (u64, [u8; 3]),
}

impl AvrGpio {
    pub fn reset(&mut self) {
        self.portb.reset();
        self.portc.reset();
        self.portd.reset();
    }
    pub(crate) fn read_pins(&self) -> [u8; 3] {
        [&self.portb, &self.portc, &self.portd].map(GpioPort::read_pin)
    }
    /// Note that software wrote a port at `now`.
    pub(crate) fn note_write(&mut self, before: [u8; 3], now: u64) {
        self.written = (now, before);
    }
    /// PINB, PINC and PIND as an instruction reads them in the clock that starts at `now`. The
    /// synchronizer shows what software wrote one clock late (section 14.2.4).
    pub(crate) fn synchronized(&self, now: u64) -> [u8; 3] {
        // No instruction ends at 0.
        if now != 0 && self.written.0 == now {
            self.written.1
        } else {
            self.read_pins()
        }
    }
    pub(crate) fn set_pull_ups_off(&mut self, off: bool) {
        for port in [&mut self.portb, &mut self.portc, &mut self.portd] {
            port.set_pull_ups_off(off);
        }
    }
    /// Handle I/O register read (data address 0x23-0x2B).
    pub fn io_read(&self, addr: u32) -> Option<u8> {
        match addr {
            0x23 => Some(self.portb.read_pin()),
            0x24 => Some(self.portb.ddr()),
            0x25 => Some(self.portb.port()),
            0x26 => Some(self.portc.read_pin()),
            0x27 => Some(self.portc.ddr()),
            0x28 => Some(self.portc.port()),
            0x29 => Some(self.portd.read_pin()),
            0x2A => Some(self.portd.ddr()),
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
                self.portb.set_ddr(value);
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
                self.portc.set_ddr(value);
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
                self.portd.set_ddr(value);
                true
            }
            0x2B => {
                self.portd.set_port(value);
                true
            }
            _ => false,
        }
    }

    /// Pins that the chip or something outside pulls low.
    pub(crate) fn driven_low(&self) -> u64 {
        u64::from(self.portb.driven_low(0xff))
            | u64::from(self.portc.driven_low(0x7f)) << 8
            | u64::from(self.portd.driven_low(0xff)) << 15
    }

    pub(crate) fn pads(&self) -> u64 {
        self.portb.level() as u64
            | ((self.portc.level() as u64 & 127) << 8)
            | ((self.portd.level() as u64) << 15)
    }
    /// Compute GPIO output state as a linear bitmask (PB=0-7, PC=8-14, PD=15-22).
    /// Only output-enabled pins are reflected.
    pub fn output_bitmask(&self) -> u32 {
        self.pads() as u32 & self.output_enable_bitmask()
    }

    /// Compute GPIO output-enable bitmask (same linear mapping).
    pub fn output_enable_bitmask(&self) -> u32 {
        let pb = u32::from(self.portb.outputs()) | u32::from(self.portb.clko);
        let pc = u32::from(self.portc.outputs() & 0x7f) << 8;
        let pd = u32::from(self.portd.outputs()) << 15;
        pb | pc | pd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_pin_read() {
        let mut port = GpioPort::default();
        port.set_ddr(0xFF);
        port.set_port(0xAB);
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
        let mut port = GpioPort::default();
        port.set_ddr(0x0F);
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
    fn serial_pins_override_direction_level_and_host_input() {
        let mut port = GpioPort::default();
        port.set_host_input(0, 0);
        port.set_ddr(0b0011);
        port.set_port(0b0100);
        port.connect(Pins {
            direction: (0b1001, 0b1000),
            output: (0b1010, 0b0010),
            wires: (0b0101, 0b0001),
        });
        assert_eq!(port.outputs(), 0b1010);
        // The wire wins over the pull-up of bit 2.
        assert_eq!(port.read_pin(), 0b0011);
        assert_eq!(port.driven_low(0xff), 0b1100);
        port.connect(Pins::default());
        assert_eq!(port.read_pin(), 0b0100);
        // Bits 2 and 3 are inputs that nothing drives.
        assert_eq!(port.driven_low(0xff), 0b0011);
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
        gpio.portb.set_ddr(0x20); // PB5 output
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
            let mut p = GpioPort::default();
            p.set_ddr(ddr);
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
            let mut p = GpioPort::default();
            p.set_ddr(ddr);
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
        for port in [&self.portb, &self.portc, &self.portd] {
            let Pins {
                direction,
                output,
                wires,
            } = port.serial;
            if [
                direction,
                output,
                wires,
                (port.override_mask, port.override_level),
            ]
            .iter()
            .any(|(mask, level)| level & !mask != 0)
            {
                return Err(mimop::state::StateError::InvalidState("GPIO pins".into()));
            }
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
