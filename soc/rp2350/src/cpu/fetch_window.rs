//! Per-core instruction-fetch window of the fused loops (DESIGN.md §12.1).
//!
//! A window is an interval of one ROM / XIP / SRAM memory in which the
//! checked fetch (`MpuCheckedBus::fetch16_fast`) is known to succeed and
//! return the memory bytes: the execute decision of the MPU (or default map)
//! is constant and true there for the policy it was computed with. Reads go
//! to the current bytes, so stores to code are seen; a miss refills the
//! window once and otherwise falls back to the ordinary checked fetch, which
//! keeps every fault and its address unchanged.
//!
//! When all four bytes at the PC lie in the window, the fused loop reads
//! them as one little-endian word and compares it with the decode-cache
//! entry under the entry's mask (the low halfword for a 16-bit encoding),
//! so a hit needs neither the 32-bit-prefix test nor a second halfword
//! fetch. The two bytes after a 16-bit instruction are plain,
//! execute-permitted memory and are masked away. Otherwise the two-halfword
//! path runs, keeping the second halfword's fault and address.

use mimop::bus::BusAccessor;
use mimop_rp_common::bus::SimpleBus;
use mimop_rp_common::memory::FlatMemory;

#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Memory {
    Rom = SimpleBus::ROM,
    Xip = SimpleBus::XIP,
    Sram = SimpleBus::SRAM,
    Parked = SimpleBus::PARKED,
}

/// Executable bytes in one fixed memory for one core's quiet-loop policy.
/// MPU writes, privilege or priority changes, and exceptions end the loop.
/// Each core discards its window on exit and always reads live memory.
#[derive(Clone, Copy)]
pub(crate) struct FetchWindow {
    pub(crate) lo: u32,
    pub(crate) len: u32,
    pub(crate) memory: Memory,
}

impl FetchWindow {
    pub(crate) const EMPTY: Self = Self {
        lo: 0,
        len: 0,
        memory: Memory::Rom,
    };

    #[inline(always)]
    pub(crate) fn contains(self, addr: u32) -> bool {
        addr & 1 == 0 && (addr | 1).wrapping_sub(self.lo) < self.len
    }
}

pub(crate) trait WindowFetch<Ctx> {
    /// Return a window containing the requested halfword, or EMPTY.
    fn fetch_window(&self, ctx: &Ctx, pc: u32) -> FetchWindow;
    fn fetch_memory(&self, memory: Memory) -> &FlatMemory;
    #[cfg(test)]
    fn window_read16(&self, window: &FetchWindow, addr: u32) -> u16;
}

/// Cache the backing memory's base independently of the MPU-clipped interval.
#[derive(Clone, Copy)]
pub(crate) struct CachedFetchWindow {
    window: FetchWindow,
    memory_base: u32,
    // Exclusive bound on word start offsets relative to window.lo.
    word_starts: u32,
}

impl CachedFetchWindow {
    pub(crate) const EMPTY: Self = Self {
        window: FetchWindow::EMPTY,
        memory_base: 0,
        word_starts: 0,
    };

    // A clipped window may serve a parked byte that the ordinary linear mapping cannot.
    fn checked_halfword<Ctx, B: WindowFetch<Ctx> + BusAccessor<Ctx>>(
        &self,
        bus: &B,
        ctx: &Ctx,
        addr: u32,
    ) -> Option<u16> {
        if matches!(self.window.memory, Memory::Parked) {
            let window = bus.fetch_window(ctx, addr);
            if !window.contains(addr) || !matches!(window.memory, Memory::Parked) {
                return None;
            }
            return bus.fetch_memory(window.memory).read16(addr);
        }
        bus.fetch16_fast(ctx, addr)
    }

    /// Kept separate from `halfword`, whose inlined refill shapes the dual
    /// quiet loop's codegen (sharing this helper cost dualcore_idle +1.5% Ir).
    #[inline(always)]
    fn ensure_window<Ctx, B: WindowFetch<Ctx>>(&mut self, bus: &B, ctx: &Ctx, addr: u32) -> bool {
        if !self.window.contains(addr) {
            self.window = bus.fetch_window(ctx, addr);
            self.word_starts = self.window.len.saturating_sub(3);
            if self.window.len == 0 {
                return false;
            }
            self.memory_base = bus.fetch_memory(self.window.memory).base();
        }
        true
    }
}

pub use super::v7m::fetch_policy::{DirectFetch, FetchPolicy};

impl<Ctx, B: WindowFetch<Ctx> + BusAccessor<Ctx>> FetchPolicy<Ctx, B> for CachedFetchWindow {
    #[inline(always)]
    fn code_bytes<'b>(
        &mut self,
        bus: &'b B,
        ctx: &Ctx,
        addr: u32,
        max_len: u32,
    ) -> Option<&'b [u8]> {
        if addr & 1 != 0 || !self.ensure_window(bus, ctx, addr) {
            return None;
        }
        let len = max_len.min(self.window.len - (addr - self.window.lo)) as usize;
        let off = (addr - self.memory_base) as usize;
        let bytes = &bus.fetch_memory(self.window.memory).as_slice()[off..off + len];
        debug_assert!(bytes.as_chunks().0.iter().enumerate().all(|(i, hw)| {
            self.checked_halfword(bus, ctx, addr + 2 * i as u32) == Some(u16::from_le_bytes(*hw))
        }));
        Some(bytes)
    }

    #[inline(always)]
    fn word(&mut self, bus: &B, _: &Ctx, addr: u32) -> Option<u32> {
        if addr & 1 != 0 || addr.wrapping_sub(self.window.lo) >= self.word_starts {
            return None;
        }
        let off = (addr - self.memory_base) as usize;
        let bytes = bus.fetch_memory(self.window.memory).as_slice();
        Some(u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()))
    }

    #[inline(always)]
    fn halfword(&mut self, bus: &B, ctx: &Ctx, addr: u32) -> Option<u16> {
        if !self.window.contains(addr) {
            self.window = bus.fetch_window(ctx, addr);
            self.word_starts = self.window.len.saturating_sub(3);
            if self.window.len == 0 {
                return bus.fetch16_fast(ctx, addr);
            }
            self.memory_base = bus.fetch_memory(self.window.memory).base();
        }
        let off = (addr - self.memory_base) as usize;
        let bytes = bus.fetch_memory(self.window.memory).as_slice();
        let hw = u16::from_le_bytes(bytes[off..off + 2].try_into().unwrap());
        debug_assert_eq!(self.checked_halfword(bus, ctx, addr), Some(hw));
        Some(hw)
    }
}
