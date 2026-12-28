//! RP2350 Global Exclusive Monitor (datasheet §2.1.6).
//!
//! The Cortex-M33 local monitor (`CpuState::local_monitor`) gates whether a
//! store-exclusive is issued on the bus at all; this module models the
//! system-level monitor the bus fabric places in front of main SRAM. It
//! observes every write by the three AHB5 managers the datasheet names as
//! processing elements — core 0 load/store, core 1 load/store and DMA
//! write — and decides whether an exclusive write reaches SRAM.
//!
//! Rules implemented (§2.1.6 and §2.1.6.1):
//!
//! * One reservation per PE: a reservation granule (16-byte, naturally
//!   aligned) plus the access size (byte / halfword / word). Only a core
//!   reserves; the DMA does not perform exclusive accesses, but its writes
//!   are snooped.
//! * Only an exclusive read *on SRAM* sets a reservation. An exclusive read
//!   anywhere else returns the reservation to Open.
//! * An exclusive write succeeds only when this PE holds a reservation for
//!   the same granule and the same size. Any exclusive write by a PE
//!   (successful or not) clears that PE's reservation.
//! * A write (exclusive or not) by another PE to a reserved granule clears
//!   that reservation.
//!   A non-exclusive write never clears the writer's own
//!   reservation, whatever the address.
//! * Every Exclusive → Open transition latches an event for the owner
//!   (Armv8-M DDI0553B B9.3.1 RNWWH, RP2350 §2.1.6.1), including its own
//!   exclusive write or off-SRAM exclusive read. Datasheet §3.3 names only
//!   the loss to another master, but pico-sdk's `pico_sync` relies on the
//!   event of the core's own exclusive write. Replacing a reservation
//!   stays Exclusive. Reset discards both the reservation and the event.
//! * CLREX does not touch global state (it only clears the local monitor).
//! * Exclusives are supported only on main SRAM
//!   (`0x2000_0000..0x2008_2000`, §2.1.6.2). Elsewhere every exclusive
//!   access reports failure and exclusive writes are **not** suppressed:
//!   the data is written and the store-exclusive still returns 1.
//!
//! Not modelled:
//!
//! * The "same security and privilege state" condition. The emulator runs
//!   everything Secure. A privilege change through an exception entry or
//!   return clears the local monitor, so that store-exclusive already fails
//!   locally; but privileged Thread code can drop to unprivileged with
//!   `MSR CONTROL` (nPRIV=1) between LDREX and STREX without an exception,
//!   and there silicon fails the store-exclusive while the emulator lets
//!   it pass. This case is not modelled.
//! * The same-cycle tie-break (normal writes, then exclusive writes in PE
//!   order DMA < core 0 < core 1, then loads). The emulator executes one
//!   instruction per core per tick in the fixed order core 0 → core 1 →
//!   DMA and applies each access immediately. When a core 1 plain store
//!   and a core 0 STREX hit the same granule in one tick, silicon fails the
//!   STREX (normal writes first), whereas the emulator commits the STREX
//!   and then applies the store. The outcome equals the interleaving in
//!   which the store happens one cycle later, so atomicity is preserved,
//!   but it is not the same-cycle result the datasheet specifies.
//! * Clearing every reservation on granules written by [`Master::Debugger`]
//!   and signalling all their owners is an approximation. On silicon a
//!   debugger access uses one core's port (§2.1.6) and counts as its own
//!   write, so it neither clears that core's reservation nor signals it.

/// Main SRAM range with exclusive support (datasheet §2.1.6.2).
pub const EXCLUSIVE_SRAM_BASE: u32 = 0x2000_0000;
/// End (exclusive) of the exclusive-capable SRAM range.
pub const EXCLUSIVE_SRAM_END: u32 = 0x2008_2000;
/// Reservation granule size in bytes (datasheet §2.1.6.1).
pub const GRANULE_BYTES: u32 = 16;

/// True when `addr` lies in the range where the monitor supports
/// exclusive transactions.
#[inline]
pub fn supports_exclusive(addr: u32) -> bool {
    (EXCLUSIVE_SRAM_BASE..EXCLUSIVE_SRAM_END).contains(&addr)
}

/// A bus manager whose writes the monitor observes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Master {
    /// Core 0 or core 1 load/store port.
    Core(u32),
    /// DMA write port.
    Dma,
    /// Host-side debug write (RTT / memory poke) not attributed to a core.
    Debugger,
}

/// A PE's reservation: granule base address + access size in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Reservation {
    /// Base address of the 16-byte reservation granule.
    pub granule: u32,
    /// Size of the exclusive read (1, 2 or 4 bytes).
    pub size: u8,
}

/// Outcome of an exclusive write presented to the monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExclusiveWrite {
    /// Reservation matched: the write commits and the store reports success.
    Pass,
    /// SRAM write shot down: no data is written and the store reports failure.
    ShotDown,
    /// Address outside the exclusive-capable range: the data is written
    /// but the store reports failure (§2.1.6.2).
    Unsupported,
}

/// Global exclusive monitor state: one reservation and Event register per core.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GlobalMonitor {
    reservations: [Option<Reservation>; 2],
    events: [bool; 2],
}

#[inline]
fn granule_of(addr: u32) -> u32 {
    addr & !(GRANULE_BYTES - 1)
}

impl GlobalMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn event(&self, core: u32) -> bool {
        self.events[core as usize & 1]
    }

    pub fn signal_event(&mut self, core: u32) {
        self.events[core as usize & 1] = true;
    }

    pub fn take_event(&mut self, core: u32) -> bool {
        std::mem::take(&mut self.events[core as usize & 1])
    }

    /// Current reservation of `core` (`None` = Open).
    pub fn reservation(&self, core: u32) -> Option<Reservation> {
        self.reservations[core as usize & 1]
    }

    pub fn clear_core(&mut self, core: u32) {
        self.reservations[core as usize & 1] = None;
        self.events[core as usize & 1] = false;
    }

    fn open(&mut self, core: u32) -> Option<Reservation> {
        let held = self.reservations[core as usize & 1].take();
        if held.is_some() {
            self.signal_event(core);
        }
        held
    }

    /// An exclusive read by `core`. Returns `true` when the monitor granted
    /// a reservation (the read was on SRAM).
    pub fn exclusive_read(&mut self, core: u32, addr: u32, size: u8) -> bool {
        if supports_exclusive(addr) {
            self.reservations[core as usize & 1] = Some(Reservation {
                granule: granule_of(addr),
                size,
            });
            true
        } else {
            self.open(core);
            false
        }
    }

    /// An exclusive write by `core`: decides its fate and clears `core`'s
    /// reservation. On [`ExclusiveWrite::Pass`] / [`ExclusiveWrite::Unsupported`]
    /// the caller performs the write, which is then observed through
    /// [`GlobalMonitor::observe_write`] like any other write.
    pub fn exclusive_write(&mut self, core: u32, addr: u32, size: u8) -> ExclusiveWrite {
        let held = self.open(core);
        if !supports_exclusive(addr) {
            return ExclusiveWrite::Unsupported;
        }
        let want = Reservation {
            granule: granule_of(addr),
            size,
        };
        if held == Some(want) {
            ExclusiveWrite::Pass
        } else {
            ExclusiveWrite::ShotDown
        }
    }

    /// A committed write of `len` bytes at `addr` by `master`: clears every
    /// *other* PE's reservation on a granule the write touches.
    /// Events are latched here. Each returned bit requests a WFE wakeup.
    pub fn observe_write(&mut self, master: Master, addr: u32, len: u32) -> u8 {
        let mut lost = 0;
        for core in 0..2 {
            if master != Master::Core(core)
                && self
                    .reservation(core)
                    .is_some_and(|r| r.overlaps(addr, len))
            {
                self.open(core);
                lost |= 1 << core;
            }
        }
        lost
    }

    /// Whether any core holds a reservation. Writes with none held need no
    /// [`Self::observe_write`].
    #[inline(always)]
    pub(crate) fn is_reserved(&self) -> bool {
        self.reservations != [None, None]
    }

    pub(crate) fn dma_would_clear(&self, addr: u32, len: u32) -> bool {
        self.reservations
            .iter()
            .flatten()
            .any(|r| r.overlaps(addr, len))
    }
}

impl Reservation {
    pub(crate) fn overlaps(self, addr: u32, len: u32) -> bool {
        let first = granule_of(addr);
        let last = granule_of(addr.wrapping_add(len.max(1) - 1));
        // Wrap-safe `first <= granule <= last`: measure distances from
        // `first` so a write that wraps past 0xFFFF_FFFF still covers the
        // granules on both sides.
        self.granule.wrapping_sub(first) <= last.wrapping_sub(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u32 = 0x2000_1000;

    #[test]
    fn only_exclusive_to_open_signals_the_owner() {
        use ExclusiveWrite::*;
        for held in [false, true] {
            for (addr, size, verdict) in [
                (A, 4, if held { Pass } else { ShotDown }),
                (A, 1, ShotDown),
                (A + 16, 4, ShotDown),
                (EXCLUSIVE_SRAM_END, 4, Unsupported),
            ] {
                let mut m = GlobalMonitor::new();
                if held {
                    m.exclusive_read(1, A, 4);
                }
                assert_eq!(m.exclusive_write(1, addr, size), verdict);
                assert_eq!(m.reservation(1), None);
                assert_eq!(m.take_event(1), held, "{verdict:?}");
                assert!(!m.event(1) && !m.event(0));
            }
            for addr in [A, A + 16, EXCLUSIVE_SRAM_END] {
                let mut m = GlobalMonitor::new();
                if held {
                    m.exclusive_read(0, A, 4);
                }
                m.exclusive_read(0, addr, 4);
                assert_eq!(m.event(0), held && addr == EXCLUSIVE_SRAM_END);
                assert!(!m.event(1));
            }
        }
    }

    #[test]
    fn reset_discards_reservation_and_pending_event() {
        for pending in [false, true] {
            let mut m = GlobalMonitor::new();
            m.exclusive_read(0, A, 4);
            if pending {
                m.signal_event(0);
            }
            m.clear_core(0);
            assert_eq!(m, GlobalMonitor::new());
        }
    }

    #[test]
    fn reservation_loss_mask_excludes_writer_and_unrelated_granules() {
        for (master, mask) in [
            (Master::Core(0), 2),
            (Master::Core(1), 1),
            (Master::Dma, 3),
            (Master::Debugger, 3),
        ] {
            let mut m = GlobalMonitor::new();
            assert_eq!(m.observe_write(master, A, 4), 0);
            for core in 0..2 {
                m.exclusive_read(core, A, 4);
            }
            assert_eq!(m.observe_write(master, A + 16, 4), 0);
            assert!(!m.event(0) && !m.event(1));
            assert_eq!(m.observe_write(master, A, 4), mask);
            for core in 0..2 {
                assert_eq!(m.event(core), mask & (1 << core) != 0);
            }
            assert_eq!(m.observe_write(master, A, 4), 0);
        }
    }

    #[test]
    fn exclusive_read_on_sram_reserves_the_16_byte_granule() {
        let mut m = GlobalMonitor::new();
        assert!(m.exclusive_read(0, A + 5, 1));
        assert_eq!(
            m.reservation(0),
            Some(Reservation {
                granule: A,
                size: 1
            })
        );
        assert_eq!(m.reservation(1), None);
    }

    #[test]
    fn exclusive_write_passes_on_matching_granule_and_size_then_opens() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A + 4, 4);
        // A different address in the same granule still matches globally
        // (the local monitor is what enforces the exact address).
        assert_eq!(m.exclusive_write(0, A + 8, 4), ExclusiveWrite::Pass);
        assert_eq!(m.reservation(0), None, "any exclusive write opens");
        assert_eq!(m.exclusive_write(0, A + 8, 4), ExclusiveWrite::ShotDown);
    }

    #[test]
    fn exclusive_write_fails_on_size_or_granule_mismatch() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A, 4);
        assert_eq!(m.exclusive_write(0, A, 2), ExclusiveWrite::ShotDown);
        m.exclusive_read(0, A, 4);
        assert_eq!(m.exclusive_write(0, A + 16, 4), ExclusiveWrite::ShotDown);
        assert_eq!(m.exclusive_write(1, A, 4), ExclusiveWrite::ShotDown);
    }

    #[test]
    fn other_core_plain_write_to_the_granule_clears_the_reservation() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A, 4);
        m.observe_write(Master::Core(1), A + 15, 1); // last byte of granule
        assert_eq!(m.reservation(0), None);
        assert_eq!(m.exclusive_write(0, A, 4), ExclusiveWrite::ShotDown);
    }

    #[test]
    fn other_core_write_to_a_different_granule_keeps_the_reservation() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A, 4);
        m.observe_write(Master::Core(1), A + 16, 4);
        m.observe_write(Master::Core(1), A - 4, 4);
        assert!(m.reservation(0).is_some());
        assert_eq!(m.exclusive_write(0, A, 4), ExclusiveWrite::Pass);
    }

    #[test]
    fn own_plain_write_never_clears_own_reservation() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(1, A, 2);
        m.observe_write(Master::Core(1), A, 4);
        assert_eq!(m.exclusive_write(1, A, 2), ExclusiveWrite::Pass);
    }

    #[test]
    fn dma_and_debugger_writes_clear_every_reservation_on_the_granule() {
        for master in [Master::Dma, Master::Debugger] {
            let mut m = GlobalMonitor::new();
            m.exclusive_read(0, A, 4);
            m.exclusive_read(1, A + 4, 4);
            m.observe_write(master, A + 8, 4);
            assert_eq!(m.reservation(0), None, "{master:?}");
            assert_eq!(m.reservation(1), None, "{master:?}");
        }
    }

    #[test]
    fn unaligned_write_spanning_two_granules_clears_both() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A, 4);
        m.exclusive_read(1, A + 16, 4);
        m.observe_write(Master::Dma, A + 14, 4);
        assert_eq!(m.reservation(0), None);
        assert_eq!(m.reservation(1), None);
    }

    #[test]
    fn a_long_write_clears_reservations_on_every_granule_it_covers() {
        // Debugger / RTT writes can be longer than 32 bytes: a reservation
        // in the middle granule must be cleared too.
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A + 0x10, 4);
        m.exclusive_read(1, A + 0x30, 4);
        m.observe_write(Master::Debugger, A, 48); // A .. A+0x2F
        assert_eq!(m.reservation(0), None, "middle granule");
        assert!(m.reservation(1).is_some(), "granule after the write");
        // 64 bytes starting mid-granule: touches 5 granules.
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A + 0x20, 4);
        m.exclusive_read(1, A + 0x30, 4);
        m.observe_write(Master::Dma, A + 8, 64); // A+8 .. A+0x47
        assert_eq!(m.reservation(0), None);
        assert_eq!(m.reservation(1), None);
        // A write just before the reservation leaves it alone.
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A + 0x40, 4);
        m.observe_write(Master::Debugger, A, 0x40);
        assert!(m.reservation(0).is_some());
    }

    #[test]
    fn a_write_wrapping_the_address_space_is_range_checked_safely() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A, 4);
        m.observe_write(Master::Debugger, 0xFFFF_FFF8, 16); // wraps to 0x7
        assert!(m.reservation(0).is_some());
    }

    #[test]
    fn scratch_x_and_y_are_exclusive_capable_and_the_end_is_0x2008_2000() {
        // Datasheet §2.1.6.2: SRAM0-9 plus SCRATCH_X/Y (0x2008_0000..0x2008_2000).
        let mut m = GlobalMonitor::new();
        assert!(m.exclusive_read(0, 0x2008_0000, 4)); // SCRATCH_X
        assert_eq!(m.exclusive_write(0, 0x2008_0000, 4), ExclusiveWrite::Pass);
        assert!(m.exclusive_read(0, 0x2008_1FFC, 4)); // last word of SCRATCH_Y
        assert_eq!(m.exclusive_write(0, 0x2008_1FFC, 4), ExclusiveWrite::Pass);
        assert!(!m.exclusive_read(0, 0x2008_2000, 4));
        assert!(!m.exclusive_read(0, 0x1FFF_FFFC, 4));
    }

    #[test]
    fn exclusives_outside_main_sram_always_fail_and_open_the_reservation() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A, 4);
        // Exclusive read not on SRAM: Exclusive -> Open, no grant.
        assert!(!m.exclusive_read(0, 0xD000_0010, 4));
        assert_eq!(m.reservation(0), None);
        assert_eq!(
            m.exclusive_write(0, 0xD000_0010, 4),
            ExclusiveWrite::Unsupported
        );
        // Range boundaries (0x2000_0000 .. 0x2008_2000).
        assert!(m.exclusive_read(0, EXCLUSIVE_SRAM_BASE, 4));
        assert!(m.exclusive_read(0, EXCLUSIVE_SRAM_END - 4, 4));
        assert!(!m.exclusive_read(0, EXCLUSIVE_SRAM_END, 4));
        assert!(!m.exclusive_read(0, EXCLUSIVE_SRAM_BASE - 4, 4));
        assert_eq!(
            m.exclusive_write(0, EXCLUSIVE_SRAM_END, 4),
            ExclusiveWrite::Unsupported
        );
    }

    #[test]
    fn a_new_exclusive_read_replaces_the_single_reservation() {
        let mut m = GlobalMonitor::new();
        m.exclusive_read(0, A, 4);
        m.exclusive_read(0, A + 32, 4);
        assert_eq!(m.exclusive_write(0, A, 4), ExclusiveWrite::ShotDown);
    }
}
