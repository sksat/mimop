//! ATmega328P SPI (Serial Peripheral Interface), master and slave, section 19.
//!
//! Register addresses (data memory):
//!   SPCR = 0x4C (control:  SPIE, SPE, DORD, MSTR, CPOL, CPHA, SPR1, SPR0)
//!   SPSR = 0x4D (status:   SPIF, WCOL, ..., SPI2X)
//!   SPDR = 0x4E (data: read = receive buffer, write = shift register)
//!
//! SCK starts to run at the write to SPDR, so its first edge follows half a period
//! later, and SPIF is set with the last edge.
//!
//! SPIF is cleared by first reading SPSR (with SPIF set) and then accessing
//! SPDR. We model this with a two-step latch: reading SPSR while SPIF is set
//! arms a clear; the subsequent SPDR read or write completes it. WCOL clears
//! the same way.

mod frame;
mod host;

use crate::gpio::{AvrGpio, GpioPort, Pins};
pub(crate) use frame::Frame;
use host::{Host, Lines};
use mimop::{
    board_io::{InputError, SpiResult, SpiTransfer},
    components::spi_target::{SpiComponent, SpiLinks, SpiPort},
};
use std::collections::VecDeque;

/// SPI serial transfer complete interrupt vector (0-indexed).
/// PC = 17 * 2 = 0x22 (word address), byte address 0x44.
pub const SPI_STC_VECT: u32 = 17;

// SPCR bit positions.
const SPIE: u8 = 7; // SPI Interrupt Enable
const SPE: u8 = 6; // SPI Enable
const DORD: u8 = 5; // Data Order (1 = LSB first)
const MSTR: u8 = 4; // Master/Slave Select (1 = master)
const CPOL: u8 = 3; // Clock Polarity
const CPHA: u8 = 2; // Clock Phase
const SPR_MASK: u8 = 0x03; // SPR1:0 clock rate select

// SPSR bit positions
const SPIF: u8 = 7; // SPI Interrupt Flag
const WCOL: u8 = 6; // Write Collision Flag
const SPI2X: u8 = 0; // Double SPI Speed

/// SCK divisor for each SPR1:0 value, without SPI2X.
const SPR_DIVISOR: [u32; 4] = [4, 16, 64, 128];

// Pins on port B.
const SS: u8 = 1 << 2;
const MOSI: u8 = 1 << 3;
const MISO: u8 = 1 << 4;
const SCK: u8 = 1 << 5;

/// ATmega328P SPI peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrSpi {
    /// SPCR: SPIE, SPE, DORD, MSTR, CPOL, CPHA, SPR1:0
    spcr: u8,
    /// SPSR: SPIF, WCOL, SPI2X (only these bits are writable/observable).
    spsr: u8,
    /// Receive buffer: what an SPDR read returns.
    rx_buf: u8,
    /// Shift register, in wire order.
    shift: u8,
    /// What a master transfers.
    frame: Option<Frame>,
    /// The level of MOSI between frames.
    mosi: bool,
    slave: Slave,
    /// Components on the pins. Keys are linear pin numbers.
    pub(crate) port: SpiPort,
    host: Option<Box<Host>>,
    results: VecDeque<SpiResult>,
    clock: u32,
    /// Whether a "read SPSR (SPIF set)" has armed an SPIF clear pending an
    /// SPDR access.
    spif_clear_armed: bool,
    /// Whether a "read SPSR (WCOL set)" has armed a WCOL clear pending an
    /// SPDR access.
    wcol_clear_armed: bool,
}

/// What the slave knows about the byte that the master clocks.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Slave {
    selected: bool,
    /// The level of SCK at the last look.
    sck: bool,
    received: u8,
    bits: u8,
    /// The bit of the shift register on MISO.
    shown: u8,
}

impl Default for AvrSpi {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrSpi {
    pub fn reset(&mut self) {
        *self = Self {
            port: std::mem::take(&mut self.port),
            host: self.host.take(),
            results: std::mem::take(&mut self.results),
            clock: self.clock,
            ..Self::new()
        };
    }

    /// When a master frame ends or an external master moves its lines.
    pub fn next_event_in(&self) -> u64 {
        let frame = self.frame.as_ref().map_or(u64::MAX, Frame::left);
        frame.min(self.host.as_ref().map_or(u64::MAX, |h| h.next_edge_in()))
    }

    /// When a pin changes.
    pub(crate) fn next_pin_event(&self, live: bool) -> u64 {
        let frame = self.frame.as_ref().filter(|_| live);
        let frame = frame.map_or(u64::MAX, Frame::next_edge_in);
        frame.min(self.host.as_ref().map_or(u64::MAX, |h| h.next_edge_in()))
    }

    /// True when clocking cannot change this peripheral.
    pub fn tick_idle(&self) -> bool {
        self.frame.is_none() && self.host.is_none()
    }

    /// Advance `n` clocks. `live` is false while the clock of the SPI stands still,
    /// which an external master does not notice. Returns whether SPIF was set.
    pub fn advance(&mut self, mut n: u64, portb: &GpioPort, live: bool) -> bool {
        let mut event = false;
        while n > 0 && (self.host.is_some() || live && self.frame.is_some()) {
            let frame = self.frame.as_ref().filter(|_| live).map(Frame::left);
            let host = self.host.as_ref().map(|host| host.next_edge_in());
            let step = frame.into_iter().chain(host).fold(n, u64::min);
            n -= step;
            if live
                && let Some(frame) = &mut self.frame
                && let Some(byte) = frame.advance(step, portb.level() & MISO != 0)
            {
                self.mosi = frame.output();
                self.frame = None;
                self.receive(byte);
                event = true;
            }
            let miso = (live && portb.ddr & MISO != 0)
                .then(|| self.miso())
                .flatten();
            if let Some(host) = &mut self.host
                && host.advance(step, miso)
            {
                let lines = host.lines();
                if host.finished()
                    && let Some(host) = self.host.take()
                {
                    self.results.push_back(host.into_result());
                }
                event |= live && self.observe(lines, portb.ddr & SS == 0);
            }
        }
        event
    }

    #[cfg(test)]
    pub(crate) fn tick(&mut self) -> bool {
        self.advance(1, &GpioPort::default(), true)
    }

    /// Make the components answer the current frame with this byte.
    #[cfg(test)]
    pub(crate) fn answer(&mut self, byte: u8) {
        self.frame.as_mut().expect("a frame").answer(byte);
    }

    pub fn new() -> Self {
        Self {
            spcr: 0,
            spsr: 0,
            rx_buf: 0,
            shift: 0,
            frame: None,
            mosi: false,
            slave: Slave::default(),
            port: SpiPort::default(),
            host: None,
            results: VecDeque::new(),
            clock: 16_000_000,
            spif_clear_armed: false,
            wcol_clear_armed: false,
        }
    }

    pub(crate) fn set_clock(&mut self, hz: u32) {
        self.clock = hz;
        if let Some(host) = &mut self.host {
            host.set_clock(hz);
        }
    }

    /// Whether the SPI peripheral is enabled (SPE set).
    pub fn is_enabled(&self) -> bool {
        self.spcr & (1 << SPE) != 0
    }

    /// Whether the SPI is configured as master (MSTR set).
    pub fn is_master(&self) -> bool {
        self.spcr & (1 << MSTR) != 0
    }

    /// Whether a master transfer is currently in progress.
    pub fn is_transferring(&self) -> bool {
        self.frame.is_some()
    }

    fn cpha(&self) -> bool {
        self.spcr & (1 << CPHA) != 0
    }

    fn cpol(&self) -> bool {
        self.spcr & (1 << CPOL) != 0
    }

    /// Convert between the data register and the wire.
    fn ordered(&self, byte: u8) -> u8 {
        if self.spcr & (1 << DORD) != 0 {
            byte.reverse_bits()
        } else {
            byte
        }
    }

    /// System clocks for half a period of SCK, honoring SPI2X.
    fn half_period(&self) -> u32 {
        let divisor = SPR_DIVISOR[(self.spcr & SPR_MASK) as usize];
        divisor / 2 >> (self.spsr & (1 << SPI2X))
    }

    fn start_frame(&mut self) {
        let mut driven = false;
        let reply =
            self.port
                .exchange_routed(self.shift.into(), 8, |_, value| value, |_| driven = true);
        // Components without a route have no pin to report.
        driven |= !self.port.has_routes() && !self.port.is_empty();
        let reply = driven.then_some(reply as u8);
        self.frame = Some(Frame::new(
            self.shift,
            reply,
            self.half_period(),
            self.cpha(),
        ));
    }

    fn receive(&mut self, byte: u8) {
        self.shift = byte;
        self.rx_buf = self.ordered(byte);
        self.spsr |= 1 << SPIF;
    }

    /// Whether the SPI has to see each change of the pins.
    pub(crate) fn uses_pins(&self) -> bool {
        self.is_enabled() || self.port.has_routes()
    }

    /// Look at SS, SCK and MOSI, and show the components their pins. An SS or CS pin
    /// that nothing drives counts as high.
    pub(crate) fn observe_pins(&mut self, gpio: &AvrGpio) {
        let portb = &gpio.portb;
        let level = portb.level();
        let lines = Lines {
            ss: portb.driven_low(SS) == 0,
            sck: level & SCK != 0,
            mosi: level & MOSI != 0,
        };
        self.observe(lines, portb.ddr & SS == 0);
        if self.port.has_routes() {
            let master = self.is_enabled() && self.is_master();
            self.port.refresh_links(|_| SpiLinks {
                sck: master && portb.ddr & SCK != 0,
                mosi: master && portb.ddr & MOSI != 0,
                miso: master,
            });
            let low = gpio.driven_low();
            for i in 0..self.port.components().len() {
                if let Some(cs) = self.port.components()[i].cs {
                    self.port.set_cs_level(cs, low >> cs & 1 == 0);
                }
                if let Some(SpiComponent::St7789(display)) = self.port.component_mut(i) {
                    display.pads(gpio.pads());
                }
            }
        }
    }

    /// Returns whether SPIF was set.
    fn observe(&mut self, lines: Lines, ss_is_input: bool) -> bool {
        if !self.is_enabled() {
            return false;
        }
        let mut event = false;
        if self.is_master() {
            if lines.ss || !ss_is_input {
                return false;
            }
            // Another master selects this one (section 19.3.2).
            self.spcr &= !(1 << MSTR);
            self.frame = None;
            self.spsr |= 1 << SPIF;
            event = true;
        }
        let slave = &mut self.slave;
        if lines.ss {
            *slave = Slave::default();
            return event;
        }
        if !slave.selected {
            *slave = Slave {
                selected: true,
                sck: lines.sck,
                ..Slave::default()
            };
        }
        if slave.sck == lines.sck {
            return event;
        }
        slave.sck = lines.sck;
        let leading = lines.sck != (self.spcr & (1 << CPOL) != 0);
        if leading != (self.spcr & (1 << CPHA) != 0) {
            slave.received = slave.received << 1 | u8::from(lines.mosi);
            slave.bits += 1;
        } else {
            slave.shown = slave.bits % 8;
        }
        if !leading && slave.bits == 8 {
            let byte = slave.received;
            slave.bits = 0;
            slave.shown = 0;
            self.receive(byte);
            event = true;
        }
        event
    }

    /// The output of a selected slave.
    fn miso(&self) -> Option<bool> {
        (self.is_enabled() && !self.is_master() && self.slave.selected)
            .then(|| frame::bit(self.shift, self.slave.shown.into()))
    }

    /// Whether the slave is inside a byte, when a write to SPDR collides.
    fn slave_is_shifting(&self) -> bool {
        self.slave.selected && (self.slave.bits != 0 || self.slave.sck != self.cpol())
    }

    pub(crate) fn pins(&self) -> Pins {
        let mut pins = Pins::default();
        if self.is_enabled() && self.is_master() {
            let clock = self.frame.as_ref().is_some_and(Frame::clock);
            let mosi = self.frame.as_ref().map_or(self.mosi, Frame::output);
            let level = mask(clock != self.cpol(), SCK) | mask(mosi, MOSI);
            pins.output = (SCK | MOSI, level);
            pins.direction = (MISO, 0);
            if let Some(level) = self.frame.as_ref().and_then(Frame::reply) {
                pins.wires = (MISO, mask(level, MISO));
            }
        } else if self.is_enabled() {
            pins.direction = (SS | MOSI | SCK, 0);
            match self.miso() {
                Some(level) => pins.output = (MISO, mask(level, MISO)),
                None => pins.direction.0 |= MISO,
            }
        }
        if let Some(host) = &self.host {
            let lines = host.lines();
            pins.wires.0 |= SS | MOSI | SCK;
            pins.wires.1 |= mask(lines.ss, SS) | mask(lines.sck, SCK) | mask(lines.mosi, MOSI);
        }
        pins
    }

    /// Start a message from a master outside the chip.
    pub(crate) fn transfer(&mut self, request: SpiTransfer) -> Result<(), InputError> {
        request.validate()?;
        if request.bus != 0 {
            return Err(InputError::InvalidArgument(
                "the ATmega328P has only SPI bus 0".into(),
            ));
        }
        if request.words.iter().any(|&word| word > 0xff) {
            return Err(InputError::InvalidArgument(
                "the SPI of the ATmega328P transfers bytes".into(),
            ));
        }
        // Each level of SCK must last longer than two CPU clocks (section 19.2).
        if u64::from(request.hz) * 4 > self.clock.into() {
            return Err(InputError::InvalidArgument(format!(
                "SPI clock {} Hz: a slave takes at most a quarter of {} Hz",
                request.hz, self.clock
            )));
        }
        if self.host.is_some() {
            return Err(InputError::Unsupported("SPI bus busy".into()));
        }
        let mode = [self.cpol(), self.cpha(), self.spcr & (1 << DORD) != 0];
        self.host = Some(Box::new(Host::new(request, self.clock, mode)));
        Ok(())
    }

    pub(crate) fn take_result(&mut self) -> Option<SpiResult> {
        self.results.pop_front()
    }

    /// Whether an SPI transfer-complete interrupt is pending (SPIF && SPIE).
    pub fn pending_irq(&self) -> bool {
        self.spsr & (1 << SPIF) != 0 && self.spcr & (1 << SPIE) != 0
    }

    /// Clear the SPI interrupt flag (called on interrupt entry).
    ///
    /// Hardware also clears SPIF when the ISR accesses SPDR, but entering the
    /// vector is itself an accepted clear point in this model. This keeps the
    /// system-level interrupt bookkeeping symmetric with the other peripherals.
    pub fn clear_irq(&mut self) {
        self.spsr &= !(1 << SPIF);
        self.spif_clear_armed = false;
    }

    /// Read-only register read without side effects (for system sync snapshots).
    /// Does not arm the SPIF/WCOL clear latch.
    pub fn io_read_raw(&self, addr: u32) -> Option<u8> {
        match addr {
            0x4C => Some(self.spcr),
            0x4D => Some(self.spsr),
            0x4E => Some(self.rx_buf),
            _ => None,
        }
    }

    /// The SPSR value an SPSR read currently observes (no side effects).
    /// Mirrors [`crate::adc::AvrAdc::observable_result`]: the system bus sync
    /// snapshots this *before* instruction execution so the SPIF/WCOL clear
    /// latch is armed from the value the CPU actually read, not a value a
    /// transfer completing during the post-execute ticks may have changed.
    pub fn observable_status(&self) -> u8 {
        self.spsr
    }

    /// Arm the SPIF/WCOL clear latch from an explicit, pre-execution SPSR value.
    ///
    /// Reading SPSR while SPIF (or WCOL) is set arms a clear that completes on
    /// the next SPDR access. The arming decision must be based on the SPSR value
    /// the CPU read for *this* instruction. If a transfer completes during the
    /// ticks of the very instruction that reads SPSR, the live `self.spsr` gains
    /// SPIF *after* the read; arming from the live value would let the following
    /// SPDR access clear that freshly-set SPIF — making polling/fixed-delay
    /// firmware miss the completion flag. Arming from the snapshot avoids this.
    pub fn arm_clear_latch(&mut self, spsr_snapshot: u8) {
        if spsr_snapshot & (1 << SPIF) != 0 {
            self.spif_clear_armed = true;
        }
        if spsr_snapshot & (1 << WCOL) != 0 {
            self.wcol_clear_armed = true;
        }
    }

    /// Apply a pending SPIF/WCOL clear that was armed by an SPSR read.
    /// Called when SPDR is accessed (read or written) after SPSR was read.
    fn complete_pending_clear(&mut self) {
        if self.spif_clear_armed {
            self.spsr &= !(1 << SPIF);
            self.spif_clear_armed = false;
        }
        if self.wcol_clear_armed {
            self.spsr &= !(1 << WCOL);
            self.wcol_clear_armed = false;
        }
    }

    /// Handle an I/O register read with side effects.
    ///
    /// Reading SPSR while SPIF (or WCOL) is set arms a clear that completes on
    /// the next SPDR access. Reading SPDR completes any armed clear.
    pub fn io_read(&mut self, addr: u32) -> Option<u8> {
        match addr {
            0x4C => Some(self.spcr),
            0x4D => {
                let value = self.spsr;
                // Arm the read-then-access clear sequence for SPIF/WCOL.
                if value & (1 << SPIF) != 0 {
                    self.spif_clear_armed = true;
                }
                if value & (1 << WCOL) != 0 {
                    self.wcol_clear_armed = true;
                }
                Some(value)
            }
            0x4E => {
                let value = self.rx_buf;
                self.complete_pending_clear();
                Some(value)
            }
            _ => None,
        }
    }

    /// Handle an I/O register write. Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0x4C => {
                let changed = self.spcr ^ value;
                self.spcr = value;
                if changed & (1 << SPE | 1 << MSTR) != 0 {
                    self.frame = None;
                }
                if changed & (1 << SPE | 1 << MSTR | 1 << CPOL | 1 << CPHA) != 0 {
                    self.slave = Slave::default();
                }
                true
            }
            0x4D => {
                // SPIF and WCOL are read-only (hardware-cleared); only SPI2X is
                // writable. Preserve the status flags, accept SPI2X.
                let preserved = self.spsr & ((1 << SPIF) | (1 << WCOL));
                self.spsr = preserved | (value & (1 << SPI2X));
                true
            }
            0x4E => {
                let collides = self.is_transferring() || self.slave_is_shifting();
                if collides {
                    self.spsr |= 1 << WCOL;
                }
                self.complete_pending_clear();
                if !collides {
                    self.shift = self.ordered(value);
                    if self.is_enabled() && self.is_master() {
                        self.start_frame();
                    }
                }
                true
            }
            _ => false,
        }
    }
}

fn mask(level: bool, pin: u8) -> u8 {
    if level { pin } else { 0 }
}

impl mimop::state::RestoreState for AvrSpi {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        self.port.validate_restored()?;
        if self.frame.as_ref().is_some_and(|f| !f.is_valid())
            || self.frame.is_some() && !(self.is_enabled() && self.is_master())
            || self.host.as_ref().is_some_and(|h| !h.is_valid())
            || self.results.iter().any(|r| r.bus != 0)
            || self.slave.bits > 8
            || self.slave.shown > 7
            || self.clock == 0
        {
            return Err(mimop::state::StateError::InvalidState(
                "ATmega328P SPI".into(),
            ));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: an enabled master with the given SPR1:0 rate and optional SPI2X.
    fn master(spr: u8, double: bool) -> AvrSpi {
        let mut spi = AvrSpi::new();
        spi.io_write(0x4C, (1 << SPE) | (1 << MSTR) | (spr & SPR_MASK));
        if double {
            spi.io_write(0x4D, 1 << SPI2X);
        }
        spi
    }

    /// Run `tick()` until a transfer completes, returning the cycle count.
    /// Panics if it does not complete within `max` cycles.
    fn run_until_done(spi: &mut AvrSpi, max: u32) -> u32 {
        for cycles in 1..=max {
            if spi.tick() {
                return cycles;
            }
        }
        panic!("transfer did not complete within {} cycles", max);
    }

    #[test]
    fn disabled_by_default() {
        let mut spi = AvrSpi::new();
        spi.io_write(0x4E, 0xAA); // SPDR write with SPE=0
        assert!(!spi.is_transferring(), "no transfer without SPE");
        assert!(!spi.tick());
    }

    #[test]
    fn master_write_starts_transfer() {
        let mut spi = master(0, false); // /4
        spi.io_write(0x4E, 0xC3); // start transfer of 0xC3
        spi.answer(0x5A);
        assert!(spi.is_transferring());
        run_until_done(&mut spi, 8 * 4 + 4);
        assert!(
            spi.io_read_raw(0x4D).unwrap() & (1 << SPIF) != 0,
            "SPIF set"
        );
        assert_eq!(spi.io_read_raw(0x4E), Some(0x5A), "received MISO byte");
    }

    #[test]
    fn transfer_time_8_sck_periods_div4() {
        let mut spi = master(0, false); // /4
        spi.io_write(0x4E, 0x00);
        let cycles = run_until_done(&mut spi, 1000);
        assert_eq!(cycles, 8 * 4, "8 SCK periods * /4");
    }

    #[test]
    fn spr_selects_divisor() {
        for (spr, div) in [(0u8, 4u32), (1, 16), (2, 64), (3, 128)] {
            let mut spi = master(spr, false);
            spi.io_write(0x4E, 0x00);
            let cycles = run_until_done(&mut spi, 8 * 128 + 8);
            assert_eq!(cycles, 8 * div, "SPR={} → /{}", spr, div);
        }
    }

    #[test]
    fn spi2x_halves_transfer_time() {
        // /4 base with SPI2X → effective /2.
        let mut spi = master(0, true);
        spi.io_write(0x4E, 0x00);
        let cycles = run_until_done(&mut spi, 100);
        assert_eq!(cycles, 8 * 2, "SPI2X halves the /4 divisor to /2");
    }

    #[test]
    fn config_bits_are_observable() {
        // DORD, CPOL, CPHA round-trip through SPCR.
        let mut spi = AvrSpi::new();
        let v = (1 << SPE) | (1 << MSTR) | (1 << DORD) | (1 << CPOL) | (1 << CPHA);
        spi.io_write(0x4C, v);
        assert_eq!(spi.io_read_raw(0x4C), Some(v));
        assert!(spi.is_enabled());
        assert!(spi.is_master());
    }

    #[test]
    fn spif_clear_requires_spsr_read_then_spdr_access() {
        let mut spi = master(0, false);
        spi.io_write(0x4E, 0x00);
        run_until_done(&mut spi, 100);
        assert!(spi.io_read(0x4D).unwrap() & (1 << SPIF) != 0, "SPIF set");

        // Read SPSR (SPIF set) — arms the clear but does not clear yet.
        let _ = spi.io_read(0x4D);
        assert!(
            spi.io_read_raw(0x4D).unwrap() & (1 << SPIF) != 0,
            "SPIF still set after SPSR read alone"
        );

        // Access SPDR (read) — now SPIF clears.
        let _ = spi.io_read(0x4E);
        assert_eq!(
            spi.io_read_raw(0x4D).unwrap() & (1 << SPIF),
            0,
            "SPIF cleared after SPSR read then SPDR access"
        );
    }

    #[test]
    fn spif_not_cleared_by_spdr_access_alone() {
        // Accessing SPDR without first reading SPSR must NOT clear SPIF.
        let mut spi = master(0, false);
        spi.io_write(0x4E, 0x00);
        run_until_done(&mut spi, 100);
        assert!(spi.io_read_raw(0x4D).unwrap() & (1 << SPIF) != 0);
        // Read SPDR without reading SPSR first.
        let _ = spi.io_read(0x4E);
        assert!(
            spi.io_read_raw(0x4D).unwrap() & (1 << SPIF) != 0,
            "SPIF preserved when SPDR accessed without SPSR read"
        );
    }

    #[test]
    fn write_collision_sets_wcol() {
        // Writing SPDR mid-transfer sets WCOL and does not disturb the transfer.
        let mut spi = master(3, false); // /128, long transfer
        spi.io_write(0x4E, 0xAB); // first byte
        spi.answer(0x77);
        for _ in 0..10 {
            assert!(!spi.tick());
        }
        assert!(spi.is_transferring());
        spi.io_write(0x4E, 0xCD); // collision
        assert!(
            spi.io_read_raw(0x4D).unwrap() & (1 << WCOL) != 0,
            "WCOL set on mid-transfer write"
        );
        // Original transfer completes with the original MISO byte.
        run_until_done(&mut spi, 8 * 128 + 8);
        assert_eq!(spi.io_read_raw(0x4E), Some(0x77), "original transfer kept");
    }

    #[test]
    fn wcol_clear_requires_spsr_read_then_spdr_access() {
        let mut spi = master(3, false); // /128
        spi.io_write(0x4E, 0xAB);
        for _ in 0..10 {
            spi.tick();
        }
        spi.io_write(0x4E, 0xCD); // collision sets WCOL
        assert!(spi.io_read_raw(0x4D).unwrap() & (1 << WCOL) != 0);
        // Finish the transfer so we can freely access SPDR.
        run_until_done(&mut spi, 8 * 128 + 8);

        // Read SPSR (WCOL set) then access SPDR clears WCOL.
        let _ = spi.io_read(0x4D);
        let _ = spi.io_read(0x4E);
        assert_eq!(
            spi.io_read_raw(0x4D).unwrap() & (1 << WCOL),
            0,
            "WCOL cleared by SPSR-read then SPDR access"
        );
    }

    #[test]
    fn interrupt_pending_when_spie_and_spif() {
        let mut spi = AvrSpi::new();
        spi.io_write(0x4C, (1 << SPE) | (1 << MSTR) | (1 << SPIE)); // /4 + SPIE
        spi.io_write(0x4E, 0x00);
        assert!(!spi.pending_irq(), "no IRQ before completion");
        run_until_done(&mut spi, 100);
        assert!(spi.pending_irq(), "IRQ pending after completion");
        spi.clear_irq();
        assert!(!spi.pending_irq(), "IRQ cleared");
    }

    #[test]
    fn interrupt_not_pending_without_spie() {
        let mut spi = master(0, false); // SPIE not set
        spi.io_write(0x4E, 0x00);
        run_until_done(&mut spi, 100);
        assert!(!spi.pending_irq(), "no IRQ without SPIE");
    }

    #[test]
    fn disabling_aborts_transfer() {
        let mut spi = master(3, false);
        spi.io_write(0x4E, 0x00);
        assert!(spi.is_transferring());
        spi.io_write(0x4C, 0x00); // clear SPE
        assert!(!spi.is_transferring(), "transfer aborted on disable");
        assert!(!spi.tick());
    }

    #[test]
    fn slave_write_does_not_start_a_clocked_transfer() {
        // Writing SPDR in slave mode must NOT spin the transfer engine; the
        // slave only moves data when the master clocks it.
        let mut spi = AvrSpi::new();
        spi.io_write(0x4C, 1 << SPE); // slave
        spi.io_write(0x4E, 0x55);
        assert!(
            !spi.is_transferring(),
            "slave write does not start a transfer"
        );
        assert!(!spi.tick());
    }

    #[test]
    fn spdr_write_in_slave_master_disabled_does_not_transfer() {
        let mut spi = AvrSpi::new();
        // MSTR set but SPE clear: not enabled, no transfer.
        spi.io_write(0x4C, 1 << MSTR);
        spi.io_write(0x4E, 0x99);
        assert!(!spi.is_transferring());
    }

    use crate::gpio::AvrGpio;
    use proptest::prelude::*;

    /// A chip whose SPI pins have been set up, and the levels seen on them.
    struct Bench {
        spi: AvrSpi,
        gpio: AvrGpio,
        /// Changes of SS, MOSI, MISO and SCK.
        trace: Vec<(u64, u8)>,
        now: u64,
    }
    impl Bench {
        fn new(spcr: u8, ddr: u8) -> Self {
            let mut bench = Self {
                spi: AvrSpi::new(),
                gpio: AvrGpio::default(),
                trace: vec![],
                now: 0,
            };
            bench.gpio.portb.set_host_input(0, 0);
            bench.gpio.portb.set_ddr(ddr);
            bench.spi.io_write(0x4c, spcr);
            bench.connect();
            bench
        }
        fn connect(&mut self) {
            self.gpio.portb.connect(self.spi.pins());
            self.spi.observe_pins(&self.gpio);
            self.gpio.portb.connect(self.spi.pins());
        }
        fn run(&mut self, clocks: u64) {
            for _ in 0..clocks {
                self.spi.advance(1, &self.gpio.portb, true);
                self.connect();
                self.now += 1;
                let pins = self.gpio.portb.level() & (SS | MOSI | MISO | SCK);
                if self.trace.last().is_none_or(|&(_, last)| last != pins) {
                    self.trace.push((self.now, pins));
                }
            }
        }
        fn drive(&mut self, pins: u8, level: u8) {
            self.gpio.portb.set_host_input(pins, level);
            self.connect();
        }
        fn flag(&self, bit: u8) -> bool {
            self.spi.spsr & (1 << bit) != 0
        }
    }

    const MASTER: u8 = 1 << SPE | 1 << MSTR;

    #[test]
    fn a_master_shows_each_mode_on_its_pins() {
        for mode in 0..4u8 {
            let mut bench = Bench::new(MASTER | mode << CPHA | 1, MOSI | SCK | SS);
            let idle = mask(mode & 2 != 0, SCK);
            assert_eq!(bench.gpio.portb.level() & SCK, idle);
            bench.spi.io_write(0x4e, 0b1010_0011);
            bench.spi.answer(0b0101_1100);
            bench.connect();
            let (mut sent, mut received) = (0, 0);
            let mut sck = idle != 0;
            for clock in 1..=8 * 16 {
                let before = bench.gpio.portb.level();
                bench.run(1);
                let now = bench.gpio.portb.level() & SCK != 0;
                if now != sck {
                    assert_eq!(clock % 8, 0, "half a period of fosc/16");
                    // Figure 19-3 and figure 19-4: modes 0 and 3 sample the rising edge.
                    if now == matches!(mode, 0 | 3) {
                        sent = sent << 1 | u8::from(before & MOSI != 0);
                        received = received << 1 | u8::from(before & MISO != 0);
                    }
                    sck = now;
                }
            }
            assert_eq!((sent, received), (0b1010_0011, 0b0101_1100), "mode {mode}");
            assert_eq!(bench.gpio.portb.level() & SCK, idle);
            assert!(bench.flag(SPIF));
            assert_eq!(bench.spi.io_read_raw(0x4e), Some(0b0101_1100));
        }
    }

    #[test]
    fn dord_reverses_the_byte_on_the_wire() {
        let mut bench = Bench::new(MASTER | 1 << DORD, MOSI | SCK | SS);
        bench
            .spi
            .port
            .attach(mimop::components::spi_target::SpiComponent::echo(), None);
        for (send, expected) in [(0x01, 0), (0x00, 0x01)] {
            bench.spi.io_write(0x4e, send);
            assert_eq!(bench.spi.frame.unwrap().output(), send == 1);
            bench.run(32);
            assert_eq!(bench.spi.io_read_raw(0x4e), Some(expected));
        }
    }

    #[test]
    fn the_input_pin_answers_without_a_component() {
        let mut bench = Bench::new(MASTER, MOSI | SCK | SS);
        bench.spi.io_write(0x4e, 0);
        // The fourth bit is sampled after 14 clocks.
        bench.run(13);
        bench.drive(MISO, MISO);
        bench.run(19);
        assert_eq!(bench.spi.io_read_raw(0x4e), Some(0x1f));
    }

    #[test]
    fn a_low_ss_input_ends_master_mode() {
        for output in [false, true] {
            let mut bench = Bench::new(MASTER, MOSI | SCK | mask(output, SS));
            bench.spi.io_write(0x4e, 0x55);
            bench.run(5);
            bench.drive(SS, 0);
            assert_eq!(bench.spi.is_master(), output);
            assert_eq!(bench.flag(SPIF), !output);
            assert_eq!(bench.spi.is_transferring(), output);
        }
    }

    #[test]
    fn a_slave_exchanges_bytes_in_each_mode() {
        for mode in 0..8u8 {
            let mut bench = Bench::new(1 << SPE | mode << CPHA & 0x0c | mode >> 2 << DORD, MISO);
            bench.spi.io_write(0x4e, 0x96);
            let request = SpiTransfer {
                bus: 0,
                words: vec![0x35, 0x0f, 0xf1],
                hz: 1_000_000,
            };
            bench.spi.transfer(request.clone()).unwrap();
            assert!(bench.spi.transfer(request).is_err(), "busy");
            bench.connect();
            assert_eq!(bench.gpio.portb.level() & SS, 0);
            // Half a period, 16 edges.
            bench.run(8 + 15 * 8 - 1);
            assert!(!bench.flag(SPIF), "mode {mode}");
            bench.spi.io_write(0x4e, 0x11);
            assert!(bench.flag(WCOL));
            bench.run(1);
            assert!(bench.flag(SPIF), "mode {mode}");
            assert_eq!(bench.spi.io_read_raw(0x4e), Some(0x35));
            bench.spi.io_write(0x4e, 0x42);
            bench.run(2 * 128);
            assert_eq!(bench.spi.io_read_raw(0x4e), Some(0xf1));
            bench.run(8);
            assert!(!bench.spi.slave.selected);
            // The shift register still holds what came in, unless SPDR was written.
            let words = vec![Some(0x96), Some(0x42), Some(0x0f)];
            assert_eq!(bench.spi.take_result().unwrap().words, words);
        }
    }

    #[test]
    fn a_slave_answers_only_through_an_output() {
        for (spcr, ddr) in [(1 << SPE, 0), (0, MISO)] {
            let mut bench = Bench::new(spcr, ddr);
            let words = vec![1];
            bench
                .spi
                .transfer(SpiTransfer {
                    bus: 0,
                    words,
                    hz: 4_000_000,
                })
                .unwrap();
            bench.connect();
            bench.run(18 * 2);
            assert_eq!(bench.spi.take_result().unwrap().words, [None]);
        }
        let too_fast = SpiTransfer {
            bus: 0,
            words: vec![1],
            hz: 4_000_001,
        };
        assert!(AvrSpi::new().transfer(too_fast).is_err());
    }

    #[test]
    fn ss_resets_the_bit_counter_of_a_slave() {
        let mut bench = Bench::new(1 << SPE, MISO);
        let clock = |bench: &mut Bench, bits: u32| {
            for _ in 0..bits {
                bench.drive(SS | SCK | MOSI, SCK | MOSI);
                bench.drive(SS | SCK | MOSI, MOSI);
            }
        };
        bench.drive(SS | SCK | MOSI, 0);
        clock(&mut bench, 5);
        assert_eq!(bench.gpio.portb.outputs() & MISO, MISO);
        bench.drive(SS, SS);
        assert_eq!(bench.gpio.portb.outputs() & MISO, 0, "passive");
        bench.drive(SS | SCK | MOSI, 0);
        clock(&mut bench, 7);
        assert!(!bench.flag(SPIF));
        clock(&mut bench, 1);
        assert!(bench.flag(SPIF));
        assert_eq!(bench.spi.io_read_raw(0x4e), Some(0xff));
    }

    proptest! {
        /// How a run is cut must not matter.
        #[test]
        fn prop_slices_do_not_matter(
            spcr in any::<u8>(),
            ddr in any::<u8>(),
            byte in any::<u8>(),
            host in proptest::option::of((1_000u32..4_000_000, proptest::collection::vec(0u16..256, 1..4))),
            slices in proptest::collection::vec(1u64..200, 1..30),
        ) {
            let start = || {
                let mut bench = Bench::new(spcr, ddr);
                bench.spi.io_write(0x4e, byte);
                if let Some((hz, words)) = host.clone() {
                    bench.spi.transfer(SpiTransfer { bus: 0, words, hz }).unwrap();
                }
                bench.connect();
                bench
            };
            let (mut single, mut sliced) = (start(), start());
            for n in slices {
                single.run(n);
                sliced.spi.advance(n, &sliced.gpio.portb, true);
                sliced.connect();
                prop_assert_eq!(format!("{:?}", single.spi), format!("{:?}", sliced.spi));
                prop_assert_eq!(single.gpio.portb.level(), sliced.gpio.portb.level());
            }
        }
    }
}
