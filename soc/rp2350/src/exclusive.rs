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
//!   that reservation. A non-exclusive write never clears the writer's own
//!   reservation, whatever the address.
//! * CLREX does not touch global state (it only clears the local monitor).
//! * Exclusives are supported only on main SRAM
//!   (`0x2000_0000..0x2008_2000`, §2.1.6.2). Elsewhere every exclusive
//!   access reports failure and exclusive writes are **not** suppressed:
//!   the data is written and the store-exclusive still returns 1.
//!
//! Not modelled:
//!
//! * The "same security and privilege state" condition. The emulator runs
//!   everything Secure, and a privilege change between LDREX and STREX
//!   needs an exception entry or return, which clears the local monitor, so
//!   the store-exclusive already fails locally.
//! * The same-cycle tie-break (normal writes, then exclusive writes in PE
//!   order DMA < core 0 < core 1, then loads). The emulator executes one
//!   instruction per core per tick in the fixed order core 0 → core 1 →
//!   DMA, so two accesses never share a cycle; the result is always one of
//!   the orderings the hardware could produce, and atomicity is preserved.
//! * Host debugger writes ([`Master::Debugger`]) have no owning PE in the
//!   emulator. On silicon a debugger access goes through one core's port
//!   and is attributed to that core; here it conservatively clears every
//!   reservation on the written granules.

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Master {
    /// Core 0 or core 1 load/store port.
    Core(u32),
    /// DMA write port.
    Dma,
    /// Host-side debug write (RTT / memory poke) not attributed to a core.
    Debugger,
}

/// A PE's reservation: granule base address + access size in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reservation {
    /// Base address of the 16-byte reservation granule.
    pub granule: u32,
    /// Size of the exclusive read (1, 2 or 4 bytes).
    pub size: u8,
}

/// Outcome of an exclusive write presented to the monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExclusiveWrite {
    /// Reservation matched: the write commits and the store reports success.
    Pass,
    /// SRAM write shot down: no data is written and the store reports failure.
    ShotDown,
    /// Address outside the exclusive-capable range: the data is written
    /// but the store reports failure (§2.1.6.2).
    Unsupported,
}

/// Global exclusive monitor state: one reservation slot per core.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlobalMonitor {
    reservations: [Option<Reservation>; 2],
}

#[inline]
fn granule_of(addr: u32) -> u32 {
    addr & !(GRANULE_BYTES - 1)
}

impl GlobalMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current reservation of `core` (`None` = Open).
    pub fn reservation(&self, core: u32) -> Option<Reservation> {
        self.reservations[core as usize & 1]
    }

    /// An exclusive read by `core`. Returns `true` when the monitor granted
    /// a reservation (the read was on SRAM).
    pub fn exclusive_read(&mut self, core: u32, addr: u32, size: u8) -> bool {
        let slot = &mut self.reservations[core as usize & 1];
        if supports_exclusive(addr) {
            *slot = Some(Reservation {
                granule: granule_of(addr),
                size,
            });
            true
        } else {
            *slot = None;
            false
        }
    }

    /// An exclusive write by `core`: decides its fate and clears `core`'s
    /// reservation. On [`ExclusiveWrite::Pass`] / [`ExclusiveWrite::Unsupported`]
    /// the caller performs the write, which is then observed through
    /// [`GlobalMonitor::observe_write`] like any other write.
    pub fn exclusive_write(&mut self, core: u32, addr: u32, size: u8) -> ExclusiveWrite {
        let held = self.reservations[core as usize & 1].take();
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
    #[inline]
    pub fn observe_write(&mut self, master: Master, addr: u32, len: u32) {
        if self.reservations == [None, None] {
            return;
        }
        self.observe_write_slow(master, addr, len);
    }

    #[cold]
    fn observe_write_slow(&mut self, master: Master, addr: u32, len: u32) {
        let first = granule_of(addr);
        let last = granule_of(addr.wrapping_add(len.max(1) - 1));
        for (core, slot) in self.reservations.iter_mut().enumerate() {
            if master == Master::Core(core as u32) {
                continue;
            }
            if let Some(r) = slot
                && (r.granule == first || r.granule == last)
            {
                *slot = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u32 = 0x2000_1000;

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
