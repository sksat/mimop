//! ATmega328P EEPROM (1 KiB nonvolatile data memory).
//!
//! Register addresses (data memory):
//!   EECR  = 0x3F (control:  EERE, EEPE, EEMPE, EERIE, `EEPM[5:4]`)
//!   EEDR  = 0x40 (data)
//!   EEARL = 0x41 (address low)
//!   EEARH = 0x42 (address high — only bits 1:0 are valid for 1 KiB)
//!
//! Operation (virtual time):
//!   Read: firmware sets EEAR, then sets EERE=1. The CPU halts for 4 system
//!   clocks while the EEPROM cell is sensed; the value is latched into EEDR
//!   and EERE is cleared automatically. This module exposes the CPU-stall
//!   cost via [`AvrEeprom::take_pending_cpu_stall_cycles`], which the system
//!   layer drains after each instruction to advance virtual time.
//!
//!   Write: firmware loads EEAR and EEDR, then writes EEMPE=1 (with EEPE=0).
//!   EEMPE arms the write for a 4-cycle window; within that window, a SEPARATE
//!   subsequent write of EEPE=1 begins the program/erase cycle. Per the
//!   datasheet, EEMPE and EEPE set in the SAME EECR write are NOT a valid
//!   start sequence — EEPE is ignored, only EEMPE arms (so a follow-up
//!   EEPE-only write within the window is still honored). Outside the window
//!   the EEPE write is ignored and EEMPE has auto-cleared. While a program/
//!   erase is in progress EEPE reads back as 1; on completion the EEPROM cell
//!   holds the new value, EEPE auto-clears, and the EE_READY interrupt fires
//!   (if EERIE is set).
//!
//!   `EEPM[5:4]` selects the program/erase mode:
//!     00 — atomic erase + write (default; what `avr-libc eeprom_write_byte`
//!          uses).
//!     01 — erase only (cell → 0xFF).
//!     10 — write only (clears bits to 0; assumes the cell was pre-erased).
//!     11 — reserved.
//!
//! Table 8-1 gives typical durations at nominal oscillator frequency.
//!
//! EE_READY interrupt:
//!   EE_READY fires whenever EEPE=0 and EERIE=1 — i.e. it is level-triggered on
//!   "EEPROM is idle and the firmware wants to be told". This matches the real
//!   hardware behavior: the ISR is expected to either clear EERIE or start a
//!   new write to deassert the IRQ, otherwise it would fire forever.
use crate::system::clock::ProgrammingClock;

/// EE_READY interrupt vector (0-indexed). Word address = 22 * 2 = 0x2C,
/// byte address 0x58.
pub const EE_READY_VECT: u32 = 22;

// EECR bit positions.
const EERE: u8 = 0; // EEPROM Read Enable
const EEPE: u8 = 1; // EEPROM Program Enable (program/erase in progress)
const EEMPE: u8 = 2; // EEPROM Master Program Enable (4-cycle write arming)
const EERIE: u8 = 3; // EE_READY interrupt enable
const EEPM_MASK: u8 = 0x30; // EEPM[5:4] program mode
const EEPM_SHIFT: u8 = 4;

// Only the bits documented above are writable / observable from firmware.
// Bits 6 and 7 are reserved on ATmega328P and read as 0.
const EECR_MASK: u8 = (1 << EERE) | (1 << EEPE) | (1 << EEMPE) | (1 << EERIE) | EEPM_MASK;

/// 4-cycle arming window for EEMPE before it auto-clears.
const EEMPE_WINDOW_CYCLES: u8 = 4;

/// CPU stall when EEPE starts a write (section 8.6.3).
const WRITE_STALL_CYCLES: u8 = 2;

/// CPU stall imposed by an EEPROM read (system clocks).
pub const READ_STALL_CYCLES: u8 = 4;

/// Atomic write at 16 MHz (Table 8-1).
pub const DEFAULT_WRITE_CYCLES: u32 = 54_400;

/// EEPROM size in bytes (ATmega328P).
pub const EEPROM_SIZE: usize = 1024;

/// 10-bit address mask (1 KiB).
const EE_ADDR_MASK: u16 = (EEPROM_SIZE as u16) - 1;

/// `EEPM[5:4]` program mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EepromMode {
    /// 00: erase-then-write (atomic, default).
    EraseAndWrite,
    /// 01: erase only (cell → 0xFF).
    EraseOnly,
    /// 10: write only (AND with the existing cell — only clears bits).
    WriteOnly,
    /// 11: reserved.
    Reserved,
}

impl EepromMode {
    fn from_eecr(eecr: u8) -> Self {
        match (eecr & EEPM_MASK) >> EEPM_SHIFT {
            0 => Self::EraseAndWrite,
            1 => Self::EraseOnly,
            2 => Self::WriteOnly,
            _ => Self::Reserved,
        }
    }
}

/// In-progress program/erase operation.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct PendingWrite {
    addr: u16,
    data: u8,
    mode: EepromMode,
    /// System clocks remaining until completion. When this reaches zero the
    /// cell is updated and EEPE auto-clears.
    cycles_remaining: u32,
}

/// ATmega328P EEPROM peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrEeprom {
    /// Nonvolatile cells. Reset value is 0xFF (erased).
    cells: Vec<u8>,
    /// EECR (only the bits in [`EECR_MASK`] are meaningful).
    eecr: u8,
    /// EEDR (data register). Loaded with the read value on a read completion
    /// and used as the source byte for a write.
    eedr: u8,
    /// 16-bit EEAR (EEARH:EEARL). Only bits 9:0 are honored for accesses.
    eear: u16,
    /// Countdown of the EEMPE 4-cycle arming window. Zero means disarmed.
    eempe_countdown: u8,
    /// In-progress program/erase (if any).
    pending: Option<PendingWrite>,
    /// Program/erase duration (system clocks). Configurable for test speed.
    write_cycles: u32,
    timing: ProgrammingClock,
    /// CPU stall cycles owed to the system layer from the most recent read.
    /// Drained by [`take_pending_cpu_stall_cycles`] after instruction execution.
    pending_cpu_stall: u8,
}

impl Default for AvrEeprom {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrEeprom {
    pub(crate) fn valid_saved_state(&self) -> bool {
        self.cells.len() == EEPROM_SIZE
            && self.timing.valid()
            && self.eear < EEPROM_SIZE as u16
            && self
                .pending
                .is_none_or(|write| (write.addr as usize) < EEPROM_SIZE)
    }
    pub(crate) fn retime(&mut self, timing: ProgrammingClock) {
        let old = std::mem::replace(&mut self.timing, timing);
        if let Some(w) = &mut self.pending {
            w.cycles_remaining = timing.rescale(w.cycles_remaining.into(), old) as u32;
        }
    }
    pub fn reset(&mut self) {
        let pending = self.pending;
        *self = Self {
            cells: std::mem::take(&mut self.cells),
            eear: self.eear,
            pending,
            write_cycles: self.write_cycles,
            timing: self.timing,
            ..Self::new()
        };
        if let Some(write) = pending {
            self.eecr = (1 << EEPE) | ((write.mode as u8) << EEPM_SHIFT);
        }
    }
    /// Write completion can make EE_READY pending. EEMPE aging is visible
    /// only to a subsequent I/O instruction, which ends the CPU window.
    pub fn next_event_in(&self) -> u64 {
        self.pending
            .map_or(u64::MAX, |write| u64::from(write.cycles_remaining.max(1)))
    }
    /// True when clocking cannot change this peripheral.
    pub fn tick_idle(&self) -> bool {
        self.pending.is_none() && self.eempe_countdown == 0
    }

    /// Advance exactly `n` clocks, OR-ing completion events.
    #[inline]
    pub fn advance(&mut self, n: u64) -> bool {
        !self.tick_idle() && self.advance_active(n)
    }
    #[inline(never)]
    fn advance_active(&mut self, n: u64) -> bool {
        let mut event = false;
        for _ in 0..n {
            event |= self.tick();
        }
        event
    }

    /// Create a new EEPROM with all cells erased (0xFF).
    pub fn new() -> Self {
        Self {
            cells: vec![0xFF; EEPROM_SIZE],
            eecr: 0,
            eedr: 0,
            eear: 0,
            eempe_countdown: 0,
            pending: None,
            write_cycles: DEFAULT_WRITE_CYCLES,
            timing: ProgrammingClock::default(),
            pending_cpu_stall: 0,
        }
    }

    /// Configure the program/erase duration in system clocks. Must be > 0.
    pub fn set_write_cycles(&mut self, cycles: u32) {
        assert!(cycles > 0, "EEPROM write cycles must be > 0");
        self.write_cycles = cycles;
    }

    /// Read a cell directly (test helper / debug API; no virtual-time cost).
    pub fn cell(&self, addr: u16) -> u8 {
        self.cells[(addr & EE_ADDR_MASK) as usize]
    }

    /// Pre-load a cell (test fixture).
    pub fn set_cell(&mut self, addr: u16, value: u8) {
        self.cells[(addr & EE_ADDR_MASK) as usize] = value;
    }

    /// Whether a program/erase is currently in progress (EEPE=1).
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Take and clear the pending CPU stall (in system clocks) owed from a
    /// recent EERE=1 write. The system layer calls this after the instruction
    /// that performed the EERE write so the bus can charge those extra
    /// virtual-time cycles to it.
    pub fn take_pending_cpu_stall_cycles(&mut self) -> u8 {
        let s = self.pending_cpu_stall;
        self.pending_cpu_stall = 0;
        s
    }

    /// Advance the EEPROM by one system clock cycle.
    /// Returns true if a program/erase completed on this tick.
    pub fn tick(&mut self) -> bool {
        // Drain the EEMPE arming window.
        if self.eempe_countdown > 0 {
            self.eempe_countdown -= 1;
            if self.eempe_countdown == 0 {
                self.eecr &= !(1 << EEMPE);
            }
        }

        let mut completed = false;
        if let Some(ref mut pw) = self.pending {
            pw.cycles_remaining -= 1;
            if pw.cycles_remaining == 0 {
                let addr = (pw.addr & EE_ADDR_MASK) as usize;
                let new_val = match pw.mode {
                    EepromMode::EraseAndWrite => pw.data,
                    EepromMode::EraseOnly => 0xFF,
                    // Write-only AND-merges (only clears bits). This matches
                    // the AVR flash-cell physics: program lowers bits to 0.
                    EepromMode::WriteOnly => self.cells[addr] & pw.data,
                    // Reserved: behave as no-op on the cell but still settle
                    // the timing/flags so firmware doesn't deadlock.
                    EepromMode::Reserved => self.cells[addr],
                };
                self.cells[addr] = new_val;
                self.pending = None;
                self.eecr &= !(1 << EEPE);
                completed = true;
            }
        }
        completed
    }

    /// EE_READY is level-triggered on (EEPE == 0 && EERIE == 1).
    pub fn pending_irq(&self) -> bool {
        self.eecr & (1 << EEPE) == 0 && self.eecr & (1 << EERIE) != 0
    }

    /// Side-effect-free register read for system snapshot.
    pub fn io_read_raw(&self, addr: u32) -> Option<u8> {
        match addr {
            0x3F => Some(self.eecr & EECR_MASK),
            0x40 => Some(self.eedr),
            0x41 => Some((self.eear & 0xFF) as u8),
            // Only bits 1:0 are valid for 1 KiB; the rest read as zero.
            0x42 => Some(((self.eear >> 8) & 0x03) as u8),
            _ => None,
        }
    }

    /// Register read with side effects (currently identical to raw read —
    /// EEPROM reads don't latch like ADCL/ADCH).
    pub fn io_read(&mut self, addr: u32) -> Option<u8> {
        self.io_read_raw(addr)
    }

    /// Handle an I/O register write. Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0x3F => {
                self.handle_eecr_write(value);
                true
            }
            0x40 => {
                // EEDR is freely writable until a program cycle starts; once
                // started, the value was latched into `pending` so further
                // EEDR writes don't disturb the in-flight cycle.
                self.eedr = value;
                true
            }
            // EEAR cannot change while a write is in progress (section 8.6.3).
            0x41 | 0x42 if self.is_busy() => true,
            0x41 => {
                self.eear = (self.eear & 0xFF00) | value as u16;
                true
            }
            0x42 => {
                // Only bits 1:0 of EEARH are wired to the cell array.
                self.eear = (self.eear & 0x00FF) | (((value as u16) & 0x03) << 8);
                true
            }
            _ => false,
        }
    }

    fn handle_eecr_write(&mut self, value: u8) {
        let value = value & EECR_MASK;

        // EEPM bits update freely as long as no program cycle is in progress.
        // The real hardware locks EEPM while EEPE is set; we mirror that.
        let new_eepm = if self.is_busy() {
            self.eecr & EEPM_MASK
        } else {
            value & EEPM_MASK
        };

        // EERIE updates freely.
        let new_eerie = value & (1 << EERIE);

        // EEMPE handling: writing 1 (with EEPE=0) arms the 4-cycle window.
        // Writing 0 does NOT immediately clear EEMPE if the window is open —
        // the window must elapse on its own (per the datasheet "EEMPE will be
        // cleared by hardware four clock cycles after it is written").
        // However, when the firmware writes EEPE=1 alongside (the canonical
        // pattern), that bit is what we sample for the start decision.
        let writing_eempe = value & (1 << EEMPE) != 0;
        let writing_eepe = value & (1 << EEPE) != 0;
        let writing_eere = value & (1 << EERE) != 0;

        // Start from the current EECR but keep EEPE controlled by the engine.
        let mut new_eecr = (self.eecr & ((1 << EEPE) | (1 << EERE))) & !EEPM_MASK;
        new_eecr |= new_eepm;
        new_eecr |= new_eerie;
        // Preserve current EEMPE; we re-derive it below.
        new_eecr &= !(1 << EEMPE);

        // Snapshot whether EEMPE was already armed by a PRIOR write (i.e. the
        // 4-cycle window from an earlier EECR write is still active). This —
        // and only this — is what gates an EEPE-start. Arming and starting in
        // the SAME write is not a valid sequence per the datasheet: EEMPE must
        // be set in one write, then EEPE in a different write within 4 cycles.
        let previously_armed = self.eempe_countdown > 0;

        // EEMPE arming: only honored when no program cycle is in progress.
        // The window is a 4-cycle countdown that ticks each system clock; we
        // set EEMPE=1 and (re)start the countdown.
        if writing_eempe && !self.is_busy() {
            self.eempe_countdown = EEMPE_WINDOW_CYCLES;
            new_eecr |= 1 << EEMPE;
        } else if self.eempe_countdown > 0 {
            // Window still open from a previous write — keep EEMPE set.
            new_eecr |= 1 << EEMPE;
        }

        // EEPE write: starts a program cycle iff EEMPE was armed by a PRIOR
        // write (the 4-cycle countdown is currently active) and no cycle is
        // already in progress. Writing EEMPE and EEPE in the same EECR store
        // does NOT start a cycle — that arming bit only takes effect for a
        // future write. The arming write itself (EEMPE=1 with EEPE=0) of
        // course also does not start a cycle.
        let eempe_armed = previously_armed;
        if writing_eepe && eempe_armed && !self.is_busy() {
            self.pending = Some(PendingWrite {
                addr: self.eear & EE_ADDR_MASK,
                data: self.eedr,
                // Use `new_eepm` directly: it already holds the post-write EEPM
                // bits in their EEPM_MASK positions. ORing with `self.eecr`
                // would leak stale EEPM bits and pick the wrong mode when the
                // firmware switches EEPM (e.g. arming with 01, then EEPE with
                // 00) between arming and the actual program write.
                mode: EepromMode::from_eecr(new_eepm),
                cycles_remaining: if self.write_cycles == DEFAULT_WRITE_CYCLES {
                    let us = if new_eepm == 0 { 3400 } else { 1800 };
                    self.timing.rescale(16 * us, ProgrammingClock::default()) as u32
                } else {
                    self.write_cycles
                },
            });
            new_eecr |= 1 << EEPE;
            self.pending_cpu_stall = self.pending_cpu_stall.saturating_add(WRITE_STALL_CYCLES);
            // Once a write starts, EEMPE clears (the 4-cycle window
            // effectively ends because the operation has begun).
            new_eecr &= !(1 << EEMPE);
            self.eempe_countdown = 0;
        }

        // EERE read: performs the read immediately. The CPU is stalled for
        // 4 system clocks (modeled via `pending_cpu_stall`). A read is only
        // honored when no program cycle is in progress (EEPE=0). Writing
        // EERE=1 while EEPE=1 is documented as undefined; we ignore it.
        if writing_eere && !self.is_busy() {
            let addr = (self.eear & EE_ADDR_MASK) as usize;
            self.eedr = self.cells[addr];
            self.pending_cpu_stall = self.pending_cpu_stall.saturating_add(READ_STALL_CYCLES);
            // EERE auto-clears in the same cycle the read completes.
            new_eecr &= !(1 << EERE);
        }

        self.eecr = new_eecr;
    }
}

impl mimop::state::RestoreState for AvrEeprom {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "AvrEeprom state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Tick the EEPROM `n` cycles, returning the number of completed cycles.
    fn tick_n(ee: &mut AvrEeprom, n: u32) -> u32 {
        let mut completions = 0;
        for _ in 0..n {
            if ee.tick() {
                completions += 1;
            }
        }
        completions
    }

    #[test]
    fn cells_default_to_erased() {
        let ee = AvrEeprom::new();
        for addr in 0..EEPROM_SIZE as u16 {
            assert_eq!(ee.cell(addr), 0xFF, "cell {} erased", addr);
        }
    }

    #[test]
    fn read_returns_cell_value_and_clears_eere() {
        let mut ee = AvrEeprom::new();
        ee.set_cell(0x010, 0xA5);
        ee.io_write(0x41, 0x10); // EEARL
        ee.io_write(0x42, 0x00); // EEARH
        ee.io_write(0x3F, 1 << EERE);

        assert_eq!(ee.io_read_raw(0x40), Some(0xA5), "EEDR loaded with cell");
        assert_eq!(
            ee.io_read_raw(0x3F).unwrap() & (1 << EERE),
            0,
            "EERE auto-clears in the same cycle"
        );
        assert_eq!(
            ee.take_pending_cpu_stall_cycles(),
            READ_STALL_CYCLES,
            "read stalls CPU for 4 cycles"
        );
        assert_eq!(
            ee.take_pending_cpu_stall_cycles(),
            0,
            "stall is consumed on first take"
        );
    }

    #[test]
    fn write_requires_eempe_arming_window() {
        // Writing EEPE=1 without first arming EEMPE must be ignored.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(10);
        ee.io_write(0x41, 0x00);
        ee.io_write(0x40, 0x42); // EEDR
        ee.io_write(0x3F, 1 << EEPE); // no EEMPE → ignored
        assert!(!ee.is_busy(), "write must not start without EEMPE armed");
        tick_n(&mut ee, 20);
        assert_eq!(ee.cell(0), 0xFF, "cell unchanged");
    }

    #[test]
    fn canonical_write_sequence_programs_cell() {
        // Canonical avr-libc sequence: load EEAR / EEDR, write EEMPE, then
        // immediately write EEPE (within the 4-cycle window).
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(10);
        ee.io_write(0x41, 0x05);
        ee.io_write(0x40, 0xC3);
        ee.io_write(0x3F, 1 << EEMPE); // arm
        ee.io_write(0x3F, 1 << EEPE); // start (within window)
        assert!(ee.is_busy(), "EEPE high while writing");
        assert!(
            ee.io_read_raw(0x3F).unwrap() & (1 << EEPE) != 0,
            "EEPE reads as 1 during write"
        );

        let completions = tick_n(&mut ee, 10);
        assert_eq!(
            completions, 1,
            "exactly one completion within `write_cycles`"
        );
        assert_eq!(ee.cell(0x005), 0xC3, "cell was programmed");
        assert!(!ee.is_busy(), "EEPE auto-cleared on completion");
        assert_eq!(
            ee.io_read_raw(0x3F).unwrap() & (1 << EEPE),
            0,
            "EEPE reads as 0 after completion"
        );
    }

    #[test]
    fn eempe_auto_clears_after_four_cycles() {
        // EEMPE is arming-only — it must drop on its own after 4 cycles, so a
        // late EEPE write (cycle 5+) is no longer honored.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(10);
        ee.io_write(0x3F, 1 << EEMPE);
        assert!(ee.io_read_raw(0x3F).unwrap() & (1 << EEMPE) != 0);
        tick_n(&mut ee, 4);
        assert_eq!(
            ee.io_read_raw(0x3F).unwrap() & (1 << EEMPE),
            0,
            "EEMPE cleared after 4 cycles"
        );
        // EEPE write now is ignored.
        ee.io_write(0x40, 0x77);
        ee.io_write(0x3F, 1 << EEPE);
        assert!(!ee.is_busy(), "late EEPE write must not start a cycle");
    }

    #[test]
    fn eempe_still_valid_within_window() {
        // Three cycles after arming, EEPE write is still honored.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(10);
        ee.io_write(0x40, 0x11);
        ee.io_write(0x3F, 1 << EEMPE);
        tick_n(&mut ee, 3); // still within the 4-cycle window
        assert!(ee.io_read_raw(0x3F).unwrap() & (1 << EEMPE) != 0);
        ee.io_write(0x3F, 1 << EEPE);
        assert!(ee.is_busy(), "EEPE within window starts a cycle");
        tick_n(&mut ee, 10);
        assert_eq!(ee.cell(0), 0x11);
    }

    #[test]
    fn ee_ready_interrupt_fires_when_idle_and_enabled() {
        // EE_READY is level-triggered on (EEPE=0 && EERIE=1).
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(5);
        ee.io_write(0x40, 0x55);
        ee.io_write(0x3F, 1 << EEMPE);
        // Enable EERIE alongside starting the write.
        ee.io_write(0x3F, (1 << EERIE) | (1 << EEPE));
        assert!(ee.is_busy());
        assert!(
            !ee.pending_irq(),
            "no IRQ while program cycle is in progress"
        );
        tick_n(&mut ee, 5);
        assert!(!ee.is_busy());
        assert!(
            ee.pending_irq(),
            "EE_READY level-asserted once idle with EERIE set"
        );
    }

    #[test]
    fn no_interrupt_without_eerie() {
        let mut ee = AvrEeprom::new();
        assert!(!ee.pending_irq(), "idle, EERIE=0 → no IRQ");
        ee.io_write(0x3F, 1 << EEMPE);
        ee.io_write(0x3F, 1 << EEPE);
        tick_n(&mut ee, DEFAULT_WRITE_CYCLES);
        assert!(!ee.pending_irq(), "idle after write, but EERIE still 0");
    }

    #[test]
    fn write_during_busy_is_ignored() {
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(20);
        // Start write A → cell 0 = 0x11.
        ee.io_write(0x40, 0x11);
        ee.io_write(0x3F, 1 << EEMPE);
        ee.io_write(0x3F, 1 << EEPE);
        // Attempt to start write B mid-flight → cell 1 = 0x22.
        ee.io_write(0x41, 0x01);
        ee.io_write(0x40, 0x22);
        ee.io_write(0x3F, 1 << EEMPE); // EEMPE must not arm while busy
        ee.io_write(0x3F, 1 << EEPE);
        tick_n(&mut ee, 20);
        assert_eq!(ee.cell(0), 0x11, "first write completed");
        assert_eq!(ee.cell(1), 0xFF, "second write was rejected");
    }

    #[test]
    fn address_wraps_to_10_bits() {
        // EEARH bits beyond 1:0 are masked; EEARH=0xFF only contributes 0x03.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(5);
        ee.io_write(0x41, 0xFF); // EEARL
        ee.io_write(0x42, 0xFF); // EEARH (only low 2 bits honored)
        assert_eq!(
            ee.io_read_raw(0x42),
            Some(0x03),
            "EEARH read-back masks to bits 1:0"
        );
        ee.io_write(0x40, 0x5A);
        ee.io_write(0x3F, 1 << EEMPE);
        ee.io_write(0x3F, 1 << EEPE);
        tick_n(&mut ee, 5);
        assert_eq!(ee.cell(0x3FF), 0x5A, "address masked to 10 bits (0x3FF)");
    }

    #[test]
    fn erase_only_mode_sets_cell_to_ff() {
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(5);
        ee.set_cell(0, 0x00);
        ee.io_write(0x40, 0x77); // EEDR is irrelevant for erase-only
        // EEPM=01 = erase only. Atomic arming write: EEMPE=1 with EEPM set.
        ee.io_write(0x3F, (1 << EEMPE) | (1 << EEPM_SHIFT));
        ee.io_write(0x3F, (1 << EEPE) | (1 << EEPM_SHIFT));
        tick_n(&mut ee, 5);
        assert_eq!(ee.cell(0), 0xFF, "erase-only cleared cell to 0xFF");
    }

    #[test]
    fn write_only_mode_ands_into_existing_cell() {
        // Write-only models real flash physics: it can only lower bits to 0.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(5);
        ee.set_cell(0, 0xF0);
        ee.io_write(0x40, 0xCC);
        // EEPM=10 = write only.
        ee.io_write(0x3F, (1 << EEMPE) | (2 << EEPM_SHIFT));
        ee.io_write(0x3F, (1 << EEPE) | (2 << EEPM_SHIFT));
        tick_n(&mut ee, 5);
        assert_eq!(ee.cell(0), 0xF0 & 0xCC, "write-only AND-merges with cell");
    }

    #[test]
    fn eepm_switch_from_erase_only_to_atomic_uses_new_mode() {
        // Regression: firmware that previously used EEPM=01 (erase only) and
        // then switches to EEPM=00 (atomic erase+write) before the next write
        // must see the new mode applied — not a stale OR with the old EEPM.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(5);
        // First write under EEPM=01 (erase only) to leave EEPM=01 in self.eecr.
        ee.set_cell(0, 0x00);
        ee.io_write(0x40, 0xFF); // EEDR (irrelevant for erase-only)
        ee.io_write(0x3F, (1 << EEMPE) | (1 << EEPM_SHIFT));
        ee.io_write(0x3F, (1 << EEPE) | (1 << EEPM_SHIFT));
        tick_n(&mut ee, 5);
        assert_eq!(ee.cell(0), 0xFF, "erase-only completed");

        // Now switch to EEPM=00 (atomic erase+write) and program a real byte.
        ee.io_write(0x41, 0x01);
        ee.io_write(0x40, 0x5A);
        // Arming write carries EEPM=00 — this must overwrite the prior 01.
        ee.io_write(0x3F, 1 << EEMPE);
        ee.io_write(0x3F, 1 << EEPE);
        tick_n(&mut ee, 5);
        assert_eq!(
            ee.cell(1),
            0x5A,
            "atomic erase+write programmed the new byte (mode actually switched to EEPM=00)"
        );
    }

    #[test]
    fn eepm_switch_between_arming_and_start_uses_start_value() {
        // Most direct regression for the OR-bug. The arming write sets EEPM=01
        // (erase-only). The start write sets EEPE=1 with EEPM=00 (erase+write).
        // Since the EEPM bits *on the start write* are what we should latch,
        // the cell must be programmed with the EEDR value 0x42 — not erased to
        // 0xFF as the bug (which ORs stale eecr bits) would do.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(5);
        ee.set_cell(3, 0x00);
        ee.io_write(0x41, 0x03);
        ee.io_write(0x40, 0x42);
        // Arming with EEPM=01 (erase only).
        ee.io_write(0x3F, (1 << EEMPE) | (1 << EEPM_SHIFT));
        // Start with EEPM=00 (atomic erase+write).
        ee.io_write(0x3F, 1 << EEPE);
        tick_n(&mut ee, 5);
        // With the bug: EepromMode::from_eecr(0x10 | 0x00) → EraseOnly → 0xFF.
        // With the fix: EepromMode::from_eecr(0x00) → EraseAndWrite → 0x42.
        assert_eq!(
            ee.cell(3),
            0x42,
            "start-write EEPM=00 must win over stale arming EEPM=01"
        );
    }

    #[test]
    fn eepm_switch_from_write_only_to_atomic_uses_new_mode() {
        // Stronger regression: write-only (EEPM=10) AND-merges, so if the stale
        // EEPM bits leak in via OR (10 | 00 = 10) the cell would receive a
        // bitwise AND instead of the requested atomic write.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(5);
        ee.set_cell(2, 0xF0);
        ee.io_write(0x41, 0x02);
        ee.io_write(0x40, 0x0F);
        // First, do a write-only at cell 2 to leave EEPM=10 in self.eecr.
        ee.io_write(0x3F, (1 << EEMPE) | (2 << EEPM_SHIFT));
        ee.io_write(0x3F, (1 << EEPE) | (2 << EEPM_SHIFT));
        tick_n(&mut ee, 5);
        assert_eq!(ee.cell(2), 0xF0 & 0x0F, "write-only AND-merged");

        // Now switch to EEPM=00 (atomic) and write 0xA5. With the bug, the
        // stale EEPM=10 would AND-merge 0xA5 with the current cell (0x00)
        // leaving 0x00. With the fix, the atomic mode wins and the cell
        // becomes 0xA5.
        ee.io_write(0x40, 0xA5);
        ee.io_write(0x3F, 1 << EEMPE);
        ee.io_write(0x3F, 1 << EEPE);
        tick_n(&mut ee, 5);
        assert_eq!(
            ee.cell(2),
            0xA5,
            "atomic erase+write fully replaced cell (no stale EEPM=10 leak)"
        );
    }

    #[test]
    fn simultaneous_eempe_and_eepe_write_is_ignored() {
        // Regression: per the ATmega328P datasheet, the EEMPE-arming write and
        // the EEPE-start write must be SEPARATE I/O writes. Writing EEMPE=1 and
        // EEPE=1 in the same EECR store must NOT start a program cycle — EEPE
        // is only honored if EEMPE was already armed by a prior write (i.e.
        // the 4-cycle countdown is active before this write).
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(10);
        ee.io_write(0x41, 0x07);
        ee.io_write(0x40, 0x99);
        // Single combined write of EEMPE | EEPE — must be ignored as a start.
        ee.io_write(0x3F, (1 << EEMPE) | (1 << EEPE));
        assert!(
            !ee.is_busy(),
            "EEMPE+EEPE in one write must not start a program cycle"
        );
        // The EEMPE bit itself should still arm (so a follow-up EEPE-only write
        // within the window IS honored). Verify the canonical follow-up works.
        ee.io_write(0x3F, 1 << EEPE);
        assert!(
            ee.is_busy(),
            "subsequent EEPE-only write within the 4-cycle window must start a cycle"
        );
        tick_n(&mut ee, 10);
        assert_eq!(
            ee.cell(0x007),
            0x99,
            "cell programmed by the proper 2-step sequence"
        );
    }

    #[test]
    fn read_while_busy_is_ignored() {
        // EERE=1 while EEPE=1 is not honored; no CPU stall is charged.
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(50);
        ee.set_cell(0, 0xAA);
        ee.io_write(0x40, 0x55);
        ee.io_write(0x3F, 1 << EEMPE);
        ee.io_write(0x3F, 1 << EEPE);
        assert!(ee.is_busy());
        ee.take_pending_cpu_stall_cycles();
        // Attempt to read during the write.
        ee.io_write(0x3F, (1 << EERE) | (1 << EEPE));
        assert_eq!(
            ee.take_pending_cpu_stall_cycles(),
            0,
            "no stall charged for ignored read"
        );
        // EEDR was not loaded from the cell (still default 0x55 we wrote).
        assert_eq!(ee.io_read_raw(0x40), Some(0x55));
    }

    #[test]
    fn reserved_bits_read_as_zero() {
        let mut ee = AvrEeprom::new();
        ee.io_write(0x3F, 0xFF); // try to set every bit including bits 6, 7
        let r = ee.io_read_raw(0x3F).unwrap();
        assert_eq!(r & 0xC0, 0, "bits 6 and 7 of EECR read as zero");
    }

    #[test]
    fn idle_eerie_immediately_pends_irq() {
        // Enabling EERIE while idle should immediately level-assert EE_READY,
        // matching the datasheet behavior (the IRQ exists to nudge firmware
        // that wants to start the next write).
        let mut ee = AvrEeprom::new();
        ee.io_write(0x3F, 1 << EERIE);
        assert!(ee.pending_irq());
    }

    // === Property-based tests ===
    use proptest::prelude::*;

    proptest! {
        /// Any byte programmed into any of the 1024 cells round-trips through a
        /// canonical avr-libc write sequence regardless of the configured
        /// `write_cycles` (as long as we tick at least that many).
        #[test]
        fn prop_round_trip_byte(addr in 0u16..1024, data in 0u8.., cycles in 1u32..50) {
            let mut ee = AvrEeprom::new();
            ee.set_write_cycles(cycles);
            ee.io_write(0x41, (addr & 0xFF) as u8);
            ee.io_write(0x42, ((addr >> 8) & 0x03) as u8);
            ee.io_write(0x40, data);
            ee.io_write(0x3F, 1 << EEMPE);
            ee.io_write(0x3F, 1 << EEPE);
            for _ in 0..cycles {
                ee.tick();
            }
            prop_assert!(!ee.is_busy());
            prop_assert_eq!(ee.cell(addr), data);

            // And a subsequent read returns it.
            ee.io_write(0x3F, 1 << EERE);
            prop_assert_eq!(ee.io_read_raw(0x40), Some(data));
        }

        /// EEMPE must auto-clear strictly after exactly 4 cycles regardless of
        /// other bits written along with it.
        #[test]
        fn prop_eempe_window_is_four(extra_bits in 0u8..0x20) {
            // Keep EEPE clear so we don't start a cycle.
            let arming = (1 << EEMPE) | (extra_bits & !(1 << EEPE));
            let mut ee = AvrEeprom::new();
            ee.io_write(0x3F, arming);
            // After 3 ticks EEMPE is still set; after 4 it must be cleared.
            for _ in 0..3 {
                ee.tick();
            }
            prop_assert!(
                ee.io_read_raw(0x3F).unwrap() & (1 << EEMPE) != 0,
                "EEMPE still set at cycle 3"
            );
            ee.tick();
            prop_assert_eq!(
                ee.io_read_raw(0x3F).unwrap() & (1 << EEMPE),
                0,
                "EEMPE clear at cycle 4"
            );
        }

        /// The 10-bit address mask: setting EEARH with any byte must mask to
        /// bits 1:0 only.
        #[test]
        fn prop_eearh_mask(eearh in 0u8..) {
            let mut ee = AvrEeprom::new();
            ee.io_write(0x42, eearh);
            prop_assert_eq!(ee.io_read_raw(0x42), Some(eearh & 0x03));
        }
    }
}
