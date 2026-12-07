//! ATmega328P SPI (Serial Peripheral Interface), master and slave.
//!
//! Register addresses (data memory):
//!   SPCR = 0x4C (control:  SPIE, SPE, DORD, MSTR, CPOL, CPHA, SPR1, SPR0)
//!   SPSR = 0x4D (status:   SPIF, WCOL, ..., SPI2X)
//!   SPDR = 0x4E (data: read = receive buffer, write = start transfer)
//!
//! These live in the low I/O space (0x4C-0x4E maps to I/O addresses
//! 0x2C-0x2E), so they are reachable via both IN/OUT and LDS/STS.
//!
//! Transfer model (virtual time):
//!   SCK frequency = F_CPU / divisor, where divisor is selected by SPR1:0 as
//!   {4, 16, 64, 128} and halved when SPI2X (double speed) is set, yielding
//!   effective divisors {2, 8, 32, 64}. An 8-bit transfer takes 8 SCK periods,
//!   i.e. `8 * sck_divisor` system clocks. Only the master generates SCK; in
//!   master mode, writing SPDR begins a transfer. On completion the shifted-in
//!   byte is latched into the receive buffer, SPIF is set, and (if SPIE) the
//!   SPI_STC interrupt fires.
//!
//! MISO injection (determinism):
//!   The byte shifted in from the wire (MISO in master mode, MOSI in slave
//!   mode) is supplied by `set_miso()` / `set_mosi()` from the test harness.
//!   In loopback mode (`set_loopback(true)`) the transmitted byte is returned
//!   as the received byte, which lets device-independent tests exercise the
//!   transfer engine without an external peripheral.
//!
//! SPIF/WCOL clear semantics (hardware quirk):
//!   SPIF is cleared by first reading SPSR (with SPIF set) and then accessing
//!   SPDR. We model this with a two-step latch: reading SPSR while SPIF is set
//!   arms a clear; the subsequent SPDR read or write completes it. WCOL clears
//!   the same way. A write to SPDR while a transfer is already in progress sets
//!   WCOL (write collision) and is otherwise ignored.

/// SPI serial transfer complete interrupt vector (0-indexed).
/// PC = 17 * 2 = 0x22 (word address), byte address 0x44.
pub const SPI_STC_VECT: u32 = 17;

// SPCR bit positions.
//
// DORD/CPOL/CPHA select the wire-level data order and clock mode. This model
// transfers whole bytes at the FIFO level (the shifted-in byte is injected, not
// reconstructed bit-by-bit), so these bits do not affect the received value;
// they are documented here and remain observable via the SPCR register, but the
// transfer engine does not act on them. The `#[allow(dead_code)]` records that
// they are part of the real register layout rather than accidental dead code.
const SPIE: u8 = 7; // SPI Interrupt Enable
const SPE: u8 = 6; // SPI Enable
#[allow(dead_code)]
const DORD: u8 = 5; // Data Order (1 = LSB first)
const MSTR: u8 = 4; // Master/Slave Select (1 = master)
#[allow(dead_code)]
const CPOL: u8 = 3; // Clock Polarity
#[allow(dead_code)]
const CPHA: u8 = 2; // Clock Phase
const SPR_MASK: u8 = 0x03; // SPR1:0 clock rate select

// SPSR bit positions
const SPIF: u8 = 7; // SPI Interrupt Flag
const WCOL: u8 = 6; // Write Collision Flag
const SPI2X: u8 = 0; // Double SPI Speed

/// Base SCK divisor for each SPR1:0 value (before the SPI2X halving).
const SPR_DIVISOR: [u32; 4] = [4, 16, 64, 128];

/// Number of bits per SPI transfer (always 8 on ATmega328P).
const TRANSFER_BITS: u32 = 8;

/// ATmega328P SPI peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrSpi {
    /// SPCR: SPIE, SPE, DORD, MSTR, CPOL, CPHA, SPR1:0
    spcr: u8,
    /// SPSR: SPIF, WCOL, SPI2X (only these bits are writable/observable).
    spsr: u8,
    /// Receive buffer: what an SPDR read returns.
    rx_buf: u8,
    /// Byte currently being shifted out (latched at transfer start).
    shift_out: u8,
    /// Byte that will be shifted in from the wire when the transfer completes.
    /// In master mode this is the MISO input; in slave mode it is MOSI.
    wire_in: u8,
    /// Loopback mode: received byte equals the transmitted byte.
    loopback: bool,
    /// System-clock countdown until the in-progress transfer completes.
    /// 0 means no transfer in progress.
    transfer_countdown: u32,
    /// Whether a "read SPSR (SPIF set)" has armed an SPIF clear pending an
    /// SPDR access.
    spif_clear_armed: bool,
    /// Whether a "read SPSR (WCOL set)" has armed a WCOL clear pending an
    /// SPDR access.
    wcol_clear_armed: bool,
}

impl Default for AvrSpi {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrSpi {
    pub fn reset(&mut self) {
        *self = Self {
            wire_in: self.wire_in,
            loopback: self.loopback,
            ..Self::new()
        };
    }
    /// The transfer completion sets SPIF.
    pub fn next_event_in(&self) -> u64 {
        if self.transfer_countdown == 0 {
            u64::MAX
        } else {
            u64::from(self.transfer_countdown)
        }
    }
    /// True when clocking cannot change this peripheral.
    pub fn tick_idle(&self) -> bool {
        self.transfer_countdown == 0
    }

    /// Advance exactly `n` clocks, OR-ing completion events.
    pub fn advance(&mut self, n: u64) -> bool {
        if self.tick_idle() {
            return false;
        }
        let mut event = false;
        for _ in 0..n {
            event |= self.tick();
        }
        event
    }

    pub fn new() -> Self {
        Self {
            spcr: 0,
            spsr: 0,
            rx_buf: 0,
            shift_out: 0,
            wire_in: 0,
            loopback: false,
            transfer_countdown: 0,
            spif_clear_armed: false,
            wcol_clear_armed: false,
        }
    }

    /// Inject the byte the master will shift in over MISO on the next transfer.
    pub fn set_miso(&mut self, byte: u8) {
        self.wire_in = byte;
    }

    /// Inject the byte the slave will shift in over MOSI on the next transfer.
    /// (Alias of [`Self::set_miso`] — both name the byte arriving from the wire.)
    pub fn set_mosi(&mut self, byte: u8) {
        self.wire_in = byte;
    }

    /// Enable or disable loopback (received byte == transmitted byte).
    /// Useful for device-independent transfer-engine tests.
    pub fn set_loopback(&mut self, on: bool) {
        self.loopback = on;
    }

    /// Whether the SPI peripheral is enabled (SPE set).
    pub fn is_enabled(&self) -> bool {
        self.spcr & (1 << SPE) != 0
    }

    /// Whether the SPI is configured as master (MSTR set).
    pub fn is_master(&self) -> bool {
        self.spcr & (1 << MSTR) != 0
    }

    /// Whether a transfer is currently in progress.
    pub fn is_transferring(&self) -> bool {
        self.transfer_countdown > 0
    }

    /// Current SCK divisor (system clocks per SCK period), honoring SPI2X.
    fn sck_divisor(&self) -> u32 {
        let base = SPR_DIVISOR[(self.spcr & SPR_MASK) as usize];
        if self.spsr & (1 << SPI2X) != 0 {
            (base / 2).max(1)
        } else {
            base
        }
    }

    /// Number of system clocks for one 8-bit transfer at the current rate.
    pub fn transfer_cycles(&self) -> u32 {
        TRANSFER_BITS * self.sck_divisor()
    }

    /// Begin a master transfer of `byte`.
    fn start_transfer(&mut self, byte: u8) {
        self.shift_out = byte;
        self.transfer_countdown = self.transfer_cycles();
    }

    /// Advance the SPI by one system clock cycle.
    /// Returns true if a transfer completed on this tick.
    pub fn tick(&mut self) -> bool {
        if !self.is_enabled() {
            // Disabling SPI aborts any in-progress transfer.
            self.transfer_countdown = 0;
            return false;
        }
        if self.transfer_countdown == 0 {
            return false;
        }
        self.transfer_countdown -= 1;
        if self.transfer_countdown == 0 {
            // Transfer complete: latch the shifted-in byte and set SPIF.
            self.rx_buf = if self.loopback {
                self.shift_out
            } else {
                self.wire_in
            };
            self.spsr |= 1 << SPIF;
            true
        } else {
            false
        }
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
                self.spcr = value;
                // Disabling SPI aborts any in-progress transfer.
                if value & (1 << SPE) == 0 {
                    self.transfer_countdown = 0;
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
                // SPDR write.
                if self.is_transferring() {
                    // Write collision: flag it and ignore the write. The data
                    // already in transit is unaffected.
                    self.spsr |= 1 << WCOL;
                    self.complete_pending_clear();
                    return true;
                }
                // Any SPDR access also completes a pending SPIF clear.
                self.complete_pending_clear();
                // In master mode an SPDR write starts a transfer. In slave mode
                // the write only loads the byte to be shifted out when the
                // master clocks the bus; we model slave transfers as driven by
                // an explicit clock injection (see `slave_clock_byte`).
                if self.is_enabled() && self.is_master() {
                    self.start_transfer(value);
                } else {
                    self.shift_out = value;
                }
                true
            }
            _ => false,
        }
    }

    /// Drive a slave-mode transfer: the external master clocks in `mosi` and
    /// clocks out the byte previously loaded into SPDR. Completes immediately
    /// (FIFO-level model) by latching the received byte and setting SPIF.
    ///
    /// Returns the byte the slave shifts out (its loaded SPDR), or None if the
    /// SPI is not enabled in slave mode.
    pub fn slave_clock_byte(&mut self, mosi: u8) -> Option<u8> {
        if !self.is_enabled() || self.is_master() {
            return None;
        }
        let out = self.shift_out;
        self.rx_buf = if self.loopback { self.shift_out } else { mosi };
        self.spsr |= 1 << SPIF;
        Some(out)
    }
}

impl essiun_core::state::RestoreState for AvrSpi {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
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
        spi.set_miso(0x5A);
        spi.io_write(0x4E, 0xC3); // start transfer of 0xC3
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
    fn loopback_returns_transmitted_byte() {
        let mut spi = master(0, false);
        spi.set_loopback(true);
        spi.io_write(0x4E, 0x42);
        run_until_done(&mut spi, 100);
        assert_eq!(spi.io_read_raw(0x4E), Some(0x42), "loopback echoes TX byte");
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
        spi.set_miso(0x11);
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
        spi.set_miso(0x77);
        spi.io_write(0x4E, 0xAB); // first byte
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
    fn slave_clock_returns_loaded_byte_and_receives_mosi() {
        // Slave mode: load SPDR, then the master clocks a byte in.
        let mut spi = AvrSpi::new();
        spi.io_write(0x4C, 1 << SPE); // SPE, MSTR=0 (slave)
        spi.io_write(0x4E, 0x3C); // load byte to shift out
        // A master clocks in 0x81.
        let shifted_out = spi.slave_clock_byte(0x81);
        assert_eq!(shifted_out, Some(0x3C), "slave shifts out its loaded byte");
        assert_eq!(
            spi.io_read_raw(0x4E),
            Some(0x81),
            "slave received MOSI byte"
        );
        assert!(
            spi.io_read_raw(0x4D).unwrap() & (1 << SPIF) != 0,
            "SPIF set"
        );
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

    // === Property-based tests ===
    use proptest::prelude::*;

    proptest! {
        /// A master loopback transfer always returns the transmitted byte and
        /// takes exactly 8 * divisor cycles, for any rate and SPI2X setting.
        #[test]
        fn prop_loopback_roundtrip_and_timing(
            tx in 0u8..=255,
            spr in 0u8..4,
            double in any::<bool>(),
        ) {
            let mut spi = master(spr, double);
            spi.set_loopback(true);
            spi.io_write(0x4E, tx);
            let expected = {
                let base = SPR_DIVISOR[spr as usize];
                let div = if double { (base / 2).max(1) } else { base };
                8 * div
            };
            let cycles = run_until_done(&mut spi, 8 * 128 + 8);
            prop_assert_eq!(cycles, expected);
            prop_assert_eq!(spi.io_read_raw(0x4E), Some(tx));
        }

        /// In non-loopback master mode, the received byte always equals the
        /// injected MISO byte regardless of the transmitted byte.
        #[test]
        fn prop_master_receives_injected_miso(tx in 0u8..=255, miso in 0u8..=255) {
            let mut spi = master(0, false);
            spi.set_miso(miso);
            spi.io_write(0x4E, tx);
            run_until_done(&mut spi, 8 * 4 + 8);
            prop_assert_eq!(spi.io_read_raw(0x4E), Some(miso));
        }
    }
}
