//! ATmega328P External Interrupts (INT0/INT1) and Pin Change Interrupts (PCINT0/1/2).
//!
//! ## External interrupts (INT0/INT1)
//!
//! Two dedicated pin-level interrupt sources connected to PD2 (INT0) and PD3
//! (INT1). The trigger mode for each is independently configured by ISC bits
//! in EICRA:
//!   00 — low level
//!   01 — any logical change (either edge)
//!   10 — falling edge
//!   11 — rising edge
//!
//! The level-triggered mode (00) keeps the request asserted while the pin is
//! held low; the IRQ re-pends after the ISR returns if the pin is still low.
//! The edge-triggered modes latch a single event into EIFR (write-1-to-clear,
//! also auto-cleared on ISR entry).
//!
//! ## Pin change interrupts (PCINT0/1/2)
//!
//! One interrupt per port (PCINT0 → PORTB, PCINT1 → PORTC[0..6], PCINT2 →
//! PORTD). PCMSKx selects which pins on that port can generate a request, and
//! PCICR.PCIEx enables the per-port interrupt. *Any* enabled pin toggling
//! sets the corresponding PCIFx flag (write-1-to-clear, also auto-cleared on
//! ISR entry). There is a single PCINTx vector per port; firmware compares
//! the previous and current port snapshots to determine which pin changed.
//!
//! Register addresses (data memory):
//!   EICRA  = 0x69 (ISC10/ISC11 in bits 3:2, ISC00/ISC01 in bits 1:0)
//!   EIMSK  = 0x3D (INT1 bit1, INT0 bit0)
//!   EIFR   = 0x3C (INTF1 bit1, INTF0 bit0; write-1-to-clear)
//!   PCICR  = 0x68 (PCIE2 bit2, PCIE1 bit1, PCIE0 bit0)
//!   PCIFR  = 0x3B (PCIF2/PCIF1/PCIF0; write-1-to-clear)
//!   PCMSK0 = 0x6B (PORTB pin mask, PCINT0..7)
//!   PCMSK1 = 0x6C (PORTC pin mask, PCINT8..14 — bit 7 reserved)
//!   PCMSK2 = 0x6D (PORTD pin mask, PCINT16..23)

/// External interrupt vector numbers (0-indexed; word PC = N*2).
pub const INT0_VECT: u32 = 1;
pub const INT1_VECT: u32 = 2;
pub const PCINT0_VECT: u32 = 3;
pub const PCINT1_VECT: u32 = 4;
pub const PCINT2_VECT: u32 = 5;

/// Trigger mode for an external interrupt source (ISC encoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IscMode {
    /// 00 — low level generates an interrupt request while held.
    LowLevel,
    /// 01 — any logical change (either edge).
    AnyEdge,
    /// 10 — falling edge only.
    FallingEdge,
    /// 11 — rising edge only.
    RisingEdge,
}

impl IscMode {
    pub fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            0 => IscMode::LowLevel,
            1 => IscMode::AnyEdge,
            2 => IscMode::FallingEdge,
            _ => IscMode::RisingEdge,
        }
    }
}

/// Identifies which external interrupt port a snapshot belongs to.
///
/// The numeric values match the PCMSK/PCIE index (0=PORTB, 1=PORTC, 2=PORTD)
/// so the same enum drives PCINT bookkeeping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Port {
    B = 0,
    C = 1,
    D = 2,
}

/// External interrupt controller for the ATmega328P (INT0/INT1 + PCINT0..2).
///
/// The controller does not own pin state. Each cycle the system layer calls
/// [`AvrExtInt::observe_ports`] with the live PINB/PINC/PIND values and the
/// controller diffs them against its previous snapshot to detect edges /
/// pin-changes.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrExtInt {
    // External interrupts (INT0/INT1)
    eicra: u8,
    eimsk: u8,
    eifr: u8,
    /// Low-level requests, which have no flag.
    low: u8,

    // Pin change interrupts (PCINT0/1/2)
    pcicr: u8,
    pcifr: u8,
    pcmsk0: u8,
    pcmsk1: u8,
    pcmsk2: u8,

    /// Previous PINB/PINC/PIND snapshot; `None` until the first observation.
    /// Held as `Option` so the very first sample does not synthesise spurious
    /// edges for whatever the reset-state pin levels happen to be.
    prev_pins: Option<[u8; 3]>,
    /// When the first and the last of the changes on their way set each PCIFx.
    changes: [Option<(u64, u64)>; 3],
    /// When the next of `changes` sets its flag.
    next_flag: u64,
}

/// Clocks from a pin change to PCIFx (figure 13-1).
const PCINT_DELAY: u64 = 3;

impl Default for AvrExtInt {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrExtInt {
    pub(crate) fn enabled(&self, int: u8) -> bool {
        self.eimsk & (1 << int) != 0
    }
    /// Whether a change on a pin of this port can set a flag.
    pub(crate) fn watches_port(&self, port: usize) -> bool {
        [self.pcmsk0, self.pcmsk1, self.pcmsk2][port] != 0
    }
    pub(crate) fn any_pending(&self) -> bool {
        ((self.eifr | self.low) & self.eimsk & 3) | (self.pcifr & self.pcicr & 7) != 0
    }

    pub fn reset(&mut self, pinb: u8, pinc: u8, pind: u8) {
        *self = Self::new();
        self.prime_pins(pinb, pinc, pind);
    }
    /// Side-effect-free check of everything observe_ports can change,
    /// including the previous-pin snapshot and low-level INT flags.
    pub fn observation_would_change(&self, pinb: u8, pinc: u8, pind: u8) -> bool {
        if self.prev_pins != Some([pinb, pinc, pind]) {
            return true;
        }
        for (idx, bit) in [(0u8, 2u8), (1, 3)] {
            if matches!(self.isc_mode(idx), IscMode::LowLevel)
                && (self.low & (1 << idx) != 0) != (pind & (1 << bit) == 0)
            {
                return true;
            }
        }
        false
    }
    pub const fn new() -> Self {
        Self {
            eicra: 0,
            eimsk: 0,
            eifr: 0,
            low: 0,
            pcicr: 0,
            pcifr: 0,
            pcmsk0: 0,
            pcmsk1: 0,
            pcmsk2: 0,
            prev_pins: None,
            changes: [None; 3],
            next_flag: u64::MAX,
        }
    }

    /// The next time at which a pin change sets its flag.
    #[inline]
    pub(crate) fn next_flag(&self) -> u64 {
        self.next_flag
    }

    fn settle(&mut self, now: u64) {
        for (port, change) in self.changes.iter_mut().enumerate() {
            if let Some((first, last)) = *change
                && first <= now
            {
                self.pcifr |= 1 << port;
                *change = (last > now).then_some((last, last));
            }
        }
        self.update_next_flag();
    }

    fn update_next_flag(&mut self) {
        let firsts = self.changes.iter().flatten().map(|&(first, _)| first);
        self.next_flag = firsts.min().unwrap_or(u64::MAX);
    }

    /// Initialise the previous-pins snapshot without raising any events.
    /// Useful in tests that want a known baseline before driving transitions.
    pub fn prime_pins(&mut self, pinb: u8, pinc: u8, pind: u8) {
        self.prev_pins = Some([pinb, pinc, pind]);
        // Level-triggered INT0/INT1 reflect the current pin level immediately.
        self.update_level_flags(pind);
    }

    /// Show the current pin levels of PORTB/PORTC/PORTD and let every flag settle.
    pub fn observe_ports(&mut self, pinb: u8, pinc: u8, pind: u8) {
        self.sample([pinb, pinc, pind], true, 0);
        self.settle(u64::MAX);
    }
    pub(crate) fn level_mode(&self, idx: u8) -> bool {
        matches!(self.isc_mode(idx), IscMode::LowLevel)
    }
    /// Sample PINB, PINC and PIND. Without `clocked`, the I/O clock stands still: INT0 and INT1
    /// do not see edges, and pin changes wake the chip asynchronously.
    #[inline(always)]
    pub(crate) fn sample(&mut self, curr: [u8; 3], clocked: bool, now: u64) {
        let quiet = if clocked { now } else { u64::MAX - 1 };
        if self.prev_pins != Some(curr) || self.next_flag <= quiet {
            self.observe_change(curr, clocked, now);
        }
    }

    #[inline(never)]
    fn observe_change(&mut self, curr: [u8; 3], clocked: bool, now: u64) {
        let pind = curr[2];
        if self.next_flag != u64::MAX {
            self.settle(if clocked { now } else { u64::MAX });
        }
        let prev = match self.prev_pins {
            Some(p) => p,
            None => {
                // First observation: just initialise the snapshot.
                self.prev_pins = Some(curr);
                self.update_level_flags(pind);
                return;
            }
        };

        if curr == prev {
            return;
        }
        for (idx, pin_bit) in [(0u8, 2u8), (1u8, 3u8)] {
            let mask = 1 << pin_bit;
            let was_high = prev[2] & mask != 0;
            let now_high = pind & mask != 0;
            let mode = self.isc_mode(idx);
            let edge_event = match mode {
                IscMode::LowLevel => false, // level handled below
                IscMode::AnyEdge => was_high != now_high,
                IscMode::FallingEdge => was_high && !now_high,
                IscMode::RisingEdge => !was_high && now_high,
            };
            if clocked && edge_event {
                self.eifr |= 1 << idx;
            }
        }
        // Level-triggered sources track the current level continuously.
        self.update_level_flags(pind);

        let masks = [self.pcmsk0, self.pcmsk1, self.pcmsk2];
        // PORTC only has 7 pins (PC0..PC6); PCINT15 (bit 7) is reserved.
        let port_masks = [0xFFu8, 0x7F, 0xFF];
        for port_idx in 0..3 {
            let changed =
                (curr[port_idx] ^ prev[port_idx]) & masks[port_idx] & port_masks[port_idx];
            if changed != 0 && clocked {
                let due = now + PCINT_DELAY;
                let first = self.changes[port_idx].map_or(due, |(first, _)| first);
                self.changes[port_idx] = Some((first, due));
            } else if changed != 0 {
                self.pcifr |= 1 << port_idx;
            }
        }

        self.prev_pins = Some(curr);
        self.update_next_flag();
    }

    /// A low-level interrupt requests for as long as its pin is low. INTFx stays
    /// clear in this mode (section 13.2.3).
    fn update_level_flags(&mut self, pind: u8) {
        let levels = u8::from(self.eicra & 3 == 0) | (u8::from(self.eicra & 12 == 0) << 1);
        self.eifr &= !levels;
        self.low = (!pind >> 2) & levels;
    }

    /// Trigger mode for INT0 (idx=0) or INT1 (idx=1).
    fn isc_mode(&self, idx: u8) -> IscMode {
        let shift = idx * 2;
        IscMode::from_bits(self.eicra >> shift)
    }

    /// Returns true if INTF0 && EIMSK.INT0 (i.e. a pending INT0 interrupt).
    pub fn int0_pending(&self) -> bool {
        (self.eifr | self.low) & self.eimsk & 0b01 != 0
    }

    /// Returns true if INTF1 && EIMSK.INT1.
    pub fn int1_pending(&self) -> bool {
        (self.eifr | self.low) & self.eimsk & 0b10 != 0
    }

    /// Returns true if PCIFx && PCICR.PCIEx for port x (0=B,1=C,2=D).
    pub fn pcint_pending(&self, port_idx: usize) -> bool {
        if port_idx >= 3 {
            return false;
        }
        let mask = 1u8 << port_idx;
        self.pcifr & self.pcicr & mask != 0
    }

    /// Clear INTFx on ISR entry. `idx` is 0 (INT0) or 1 (INT1).
    pub fn clear_intf(&mut self, idx: u8) {
        self.eifr &= !(1 << idx);
    }

    /// Clear PCIFx on ISR entry.
    pub fn clear_pcif(&mut self, port_idx: usize) {
        if port_idx < 3 {
            self.pcifr &= !(1u8 << port_idx);
        }
    }

    /// Side-effect-free I/O register read (used by system sync).
    pub fn io_read_raw(&self, addr: u32) -> Option<u8> {
        match addr {
            0x3B => Some(self.pcifr),
            0x3C => Some(self.eifr),
            0x3D => Some(self.eimsk),
            0x68 => Some(self.pcicr),
            0x69 => Some(self.eicra),
            0x6B => Some(self.pcmsk0),
            0x6C => Some(self.pcmsk1),
            0x6D => Some(self.pcmsk2),
            _ => None,
        }
    }

    /// I/O register write. EIFR/PCIFR are write-1-to-clear; the others are
    /// ordinary read/write registers. Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0x3B => {
                // PCIFR: write 1 to clear
                self.pcifr &= !(value & 0b111);
                true
            }
            0x3C => {
                // EIFR: write 1 to clear (bits 0..1)
                self.eifr &= !(value & 0b11);
                true
            }
            0x3D => {
                self.eimsk = value & 0b11;
                true
            }
            0x68 => {
                self.pcicr = value & 0b111;
                true
            }
            0x69 => {
                self.eicra = value & 0x0F;
                // Re-evaluate level-triggered flags against the latched pin
                // levels: switching INT0/INT1 *into* low-level mode while the
                // pin is held low must assert the request straight away.
                if let Some(prev) = self.prev_pins {
                    self.update_level_flags(prev[2]);
                }
                true
            }
            0x6B => {
                self.pcmsk0 = value;
                true
            }
            0x6C => {
                self.pcmsk1 = value & 0x7F;
                true
            }
            0x6D => {
                self.pcmsk2 = value;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: build an AvrExtInt with the given EICRA/EIMSK and the pin
    /// snapshot primed to all-high (the reset state of pull-ups).
    fn make(eicra: u8, eimsk: u8) -> AvrExtInt {
        let mut e = AvrExtInt::new();
        e.io_write(0x69, eicra);
        e.io_write(0x3D, eimsk);
        // Prime to all-high — typical of pulled-up inputs at reset.
        e.prime_pins(0xFF, 0xFF, 0xFF);
        e
    }

    // === INT0/INT1 edge detection ===

    #[test]
    fn int0_any_edge_rising_sets_intf() {
        // ISC0=01 (any edge), INT0 enabled. PD2 goes 0 -> 1.
        let mut e = AvrExtInt::new();
        e.io_write(0x69, 0b01); // ISC0=01
        e.io_write(0x3D, 0b01); // EIMSK INT0
        e.prime_pins(0xFF, 0xFF, 0b1111_1011); // PD2 low
        e.observe_ports(0xFF, 0xFF, 0xFF); // PD2 -> high
        assert!(
            e.int0_pending(),
            "INTF0 set on rising edge in any-edge mode"
        );
        assert_eq!(e.io_read_raw(0x3C).unwrap() & 0b01, 0b01);
    }

    #[test]
    fn int0_any_edge_falling_sets_intf() {
        let mut e = make(0b01, 0b01);
        e.observe_ports(0xFF, 0xFF, 0b1111_1011); // PD2 -> low
        assert!(e.int0_pending());
    }

    #[test]
    fn int0_falling_edge_ignores_rising() {
        // ISC0=10 (falling). Start with PD2 low, then drive high → no INT.
        let mut e = AvrExtInt::new();
        e.io_write(0x69, 0b10);
        e.io_write(0x3D, 0b01);
        e.prime_pins(0xFF, 0xFF, 0b1111_1011);
        e.observe_ports(0xFF, 0xFF, 0xFF);
        assert!(
            !e.int0_pending(),
            "rising edge must not trigger falling-edge mode"
        );
        // Now drive PD2 high -> low: falling edge → INTF0 set.
        e.observe_ports(0xFF, 0xFF, 0b1111_1011);
        assert!(e.int0_pending(), "falling edge sets INTF0");
    }

    #[test]
    fn int0_rising_edge_only() {
        let mut e = make(0b11, 0b01); // ISC0=11 rising, starts high
        e.observe_ports(0xFF, 0xFF, 0b1111_1011); // PD2 -> low
        assert!(!e.int0_pending(), "falling must be ignored");
        e.observe_ports(0xFF, 0xFF, 0xFF); // PD2 -> high
        assert!(e.int0_pending(), "rising sets INTF0");
    }

    #[test]
    fn int0_low_level_persists_while_low() {
        // ISC0=00 (low level). While PD2 is low, INTF0 stays set, even
        // after a write-1-clear; once PD2 returns high it clears itself.
        let mut e = AvrExtInt::new();
        e.io_write(0x69, 0b00);
        e.io_write(0x3D, 0b01);
        e.prime_pins(0xFF, 0xFF, 0xFF);
        e.observe_ports(0xFF, 0xFF, 0b1111_1011); // PD2 low
        assert!(e.int0_pending(), "low-level: INTF0 set while held low");
        // Simulate write-1-to-clear from firmware; pin still low → re-asserts.
        e.io_write(0x3C, 0b01);
        e.observe_ports(0xFF, 0xFF, 0b1111_1011);
        assert!(e.int0_pending(), "low-level re-asserts while pin is low");
        // Release the pin: request deasserts.
        e.observe_ports(0xFF, 0xFF, 0xFF);
        assert!(
            !e.int0_pending(),
            "low-level: INTF0 clears when pin goes high"
        );
    }

    #[test]
    fn int1_independent_of_int0() {
        // INT1=any edge, INT0=any edge but disabled.
        let mut e = AvrExtInt::new();
        e.io_write(0x69, 0b0101); // ISC1=01, ISC0=01
        e.io_write(0x3D, 0b10); // only INT1 enabled
        e.prime_pins(0xFF, 0xFF, 0xFF);
        // Toggle PD3 → INT1 pending, INT0 not.
        e.observe_ports(0xFF, 0xFF, 0b1111_0111); // PD3 low
        assert!(e.int1_pending());
        assert!(!e.int0_pending(), "INT0 disabled by EIMSK");
        // Also toggle PD2; INTF0 latches but is not pending (masked).
        e.observe_ports(0xFF, 0xFF, 0b1111_0011); // PD2 also low
        assert_eq!(e.io_read_raw(0x3C).unwrap(), 0b11);
        assert!(!e.int0_pending(), "still masked");
    }

    #[test]
    fn intf_write_one_to_clear() {
        let mut e = make(0b01, 0b01);
        e.observe_ports(0xFF, 0xFF, 0b1111_1011);
        assert!(e.int0_pending());
        e.io_write(0x3C, 0b01); // write-1-clear INTF0
        assert!(!e.int0_pending());
        // Writing 0 to a bit does not clear it.
        e.observe_ports(0xFF, 0xFF, 0xFF); // edge: PD2 rising
        assert!(e.int0_pending());
        e.io_write(0x3C, 0b10); // write 1 to INTF1 only
        assert!(e.int0_pending(), "INTF0 unaffected by writing 0");
    }

    #[test]
    fn clear_intf_used_on_isr_entry() {
        let mut e = make(0b01, 0b01);
        e.observe_ports(0xFF, 0xFF, 0b1111_1011);
        assert!(e.int0_pending());
        e.clear_intf(0);
        assert!(!e.int0_pending());
    }

    // === PCINT0/1/2 ===

    #[test]
    fn pcint0_change_on_masked_pin() {
        // PCMSK0 = PB3 only. PCIE0 enabled.
        let mut e = AvrExtInt::new();
        e.io_write(0x68, 0b001); // PCICR.PCIE0
        e.io_write(0x6B, 1 << 3); // PCMSK0 bit 3
        e.prime_pins(0xFF, 0xFF, 0xFF);
        // Change PB3.
        e.observe_ports(0b1111_0111, 0xFF, 0xFF);
        assert!(e.pcint_pending(0), "PB3 change triggers PCINT0");
        // Now change PB4 (not masked) → no new event after clearing.
        e.clear_pcif(0);
        e.observe_ports(0b1110_0111, 0xFF, 0xFF); // PB4 also low
        assert!(!e.pcint_pending(0), "unmasked pin must not trigger PCIF0");
    }

    #[test]
    fn pcint_each_port_independent() {
        let mut e = AvrExtInt::new();
        e.io_write(0x68, 0b111); // all three PCIE
        e.io_write(0x6B, 0xFF); // PCMSK0 all PB pins
        e.io_write(0x6C, 0xFF); // PCMSK1 all PC (auto-masked to 0x7F)
        e.io_write(0x6D, 0xFF); // PCMSK2 all PD pins
        e.prime_pins(0xFF, 0xFF, 0xFF);

        e.observe_ports(0xFE, 0xFF, 0xFF);
        assert!(e.pcint_pending(0));
        assert!(!e.pcint_pending(1));
        assert!(!e.pcint_pending(2));

        e.clear_pcif(0);
        e.observe_ports(0xFE, 0xFE, 0xFF); // PC0 change
        assert!(!e.pcint_pending(0));
        assert!(e.pcint_pending(1));
        e.clear_pcif(1);

        e.observe_ports(0xFE, 0xFE, 0xFE); // PD0 change
        assert!(e.pcint_pending(2));
    }

    #[test]
    fn pcicr_disables_pcint() {
        let mut e = AvrExtInt::new();
        e.io_write(0x68, 0b000); // PCIE disabled
        e.io_write(0x6B, 0xFF);
        e.prime_pins(0xFF, 0xFF, 0xFF);
        e.observe_ports(0xFE, 0xFF, 0xFF);
        assert!(!e.pcint_pending(0), "PCIE0 disabled → not pending");
        // PCIFR latch still records the change.
        assert_eq!(e.io_read_raw(0x3B).unwrap() & 0b001, 0b001);
    }

    #[test]
    fn pcifr_write_one_to_clear() {
        let mut e = AvrExtInt::new();
        e.io_write(0x68, 0b001);
        e.io_write(0x6B, 0xFF);
        e.prime_pins(0xFF, 0xFF, 0xFF);
        e.observe_ports(0xFE, 0xFF, 0xFF);
        assert!(e.pcint_pending(0));
        e.io_write(0x3B, 0b001); // write-1-clear PCIF0
        assert!(!e.pcint_pending(0));
    }

    #[test]
    fn pcint1_pc7_reserved_ignored() {
        // Bit 7 of PORTC is not a real pin; even if PCMSK1 had it set, our
        // write-side masks it to 0, and a hypothetical bit-7 change must not
        // trigger PCINT1.
        let mut e = AvrExtInt::new();
        e.io_write(0x68, 0b010);
        e.io_write(0x6C, 0xFF); // gets masked to 0x7F
        e.prime_pins(0xFF, 0xFF, 0xFF);
        e.observe_ports(0xFF, 0x7F, 0xFF); // change PC7 only
        assert!(
            !e.pcint_pending(1),
            "PC7 (reserved) must not trigger PCINT1"
        );
        // But PC6 *must* fire.
        e.observe_ports(0xFF, 0x3F, 0xFF);
        assert!(e.pcint_pending(1));
    }

    #[test]
    fn no_event_on_first_observation() {
        // The very first observation must not synthesise an edge — there is no
        // previous snapshot to diff against. Otherwise SoC reset would always
        // raise spurious pin-change interrupts.
        let mut e = AvrExtInt::new();
        e.io_write(0x68, 0b001);
        e.io_write(0x6B, 0xFF);
        e.io_write(0x69, 0b01); // ISC0=any-edge
        e.io_write(0x3D, 0b01);
        e.observe_ports(0xAA, 0x55, 0xCC); // first ever observation
        assert!(!e.int0_pending());
        assert!(!e.pcint_pending(0));
    }

    #[test]
    fn switching_into_low_level_asserts_immediately() {
        // ISC0 starts as any-edge; PD2 already low; then firmware writes
        // ISC0=00 (low level). The request must assert without needing a new
        // pin transition, since the level is already low.
        let mut e = AvrExtInt::new();
        e.io_write(0x69, 0b01);
        e.io_write(0x3D, 0b01);
        e.prime_pins(0xFF, 0xFF, 0b1111_1011); // PD2 low
        assert!(!e.int0_pending(), "no edge yet");
        e.io_write(0x69, 0b00); // switch to low-level
        assert!(
            e.int0_pending(),
            "switching into low-level with pin already low must assert"
        );
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        /// Any-edge mode flags an INTF iff the watched bit toggled.
        #[test]
        fn any_edge_mode_flags_iff_bit_toggles(prev: u8, curr: u8) {
            let mut e = AvrExtInt::new();
            // ISC0=01 any edge, INT0 enabled.
            e.io_write(0x69, 0b01);
            e.io_write(0x3D, 0b01);
            e.prime_pins(0xFF, 0xFF, prev);
            // Capture pre-existing INTF0 (set by prime_pins if PD2 was low? no:
            // level mode only — any-edge doesn't pre-set). So initially clear.
            e.io_write(0x3C, 0b01); // ensure cleared
            e.observe_ports(0xFF, 0xFF, curr);
            let toggled = (prev ^ curr) & (1 << 2) != 0;
            prop_assert_eq!(e.int0_pending(), toggled);
        }

        /// In low-level mode INT0 is pending iff PD2 is low and INT0 is enabled.
        #[test]
        fn low_level_tracks_pin(pind: u8, eimsk_int0 in 0u8..=1) {
            let mut e = AvrExtInt::new();
            e.io_write(0x69, 0b00); // low-level
            e.io_write(0x3D, eimsk_int0);
            e.prime_pins(0xFF, 0xFF, 0xFF);
            e.observe_ports(0xFF, 0xFF, pind);
            let pin_low = pind & (1 << 2) == 0;
            prop_assert_eq!(e.int0_pending(), pin_low && eimsk_int0 == 1);
        }

        /// PCINT0 fires iff any masked bit on PORTB toggled.
        #[test]
        fn pcint0_iff_masked_bit_changed(prev: u8, curr: u8, mask: u8) {
            let mut e = AvrExtInt::new();
            e.io_write(0x68, 0b001);
            e.io_write(0x6B, mask);
            e.prime_pins(prev, 0xFF, 0xFF);
            e.observe_ports(curr, 0xFF, 0xFF);
            let changed_masked = (prev ^ curr) & mask != 0;
            prop_assert_eq!(e.pcint_pending(0), changed_masked);
        }
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    use proptest::prelude::*;
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        #[test]
        fn observation_predicate_matches_clone_oracle(seed in any::<u64>()) {
            let mut ext = AvrExtInt::new();
            let mut x = seed;
            let mut next = || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 };
            for addr in [0x3b, 0x3c, 0x3d, 0x68, 0x69, 0x6b, 0x6c, 0x6d] {
                ext.io_write(addr, next());
            }
            if next() & 1 != 0 { ext.observe_ports(next(), next(), next()); }
            let pins = [next(), next(), next()];
            let predicted = ext.observation_would_change(pins[0], pins[1], pins[2]);
            let mut after = ext.clone();
            after.observe_ports(pins[0], pins[1], pins[2]);
            prop_assert_eq!(predicted, after.prev_pins != ext.prev_pins || (after.eifr, after.low) != (ext.eifr, ext.low) || after.pcifr != ext.pcifr);
        }
    }
}

impl mimop::state::RestoreState for AvrExtInt {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
