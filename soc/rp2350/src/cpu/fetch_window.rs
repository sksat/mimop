//! Per-core instruction-fetch window of the fused loops (DESIGN.md §12.1).
//!
//! A window is an interval of one ROM / XIP / SRAM memory in which the
//! checked fetch (`MpuCheckedBus::fetch16_fast`) is known to succeed and
//! return the memory bytes: the execute decision of the MPU (or default map)
//! is constant and true there for the policy it was computed with. Reads go
//! to the current bytes, so stores to code are seen; a miss refills the
//! window once and otherwise falls back to the ordinary checked fetch, which
//! keeps every fault and its address unchanged.

use essiun_core::bus::BusAccessor;
use essiun_rp_common::memory::FlatMemory;

#[derive(Clone, Copy)]
pub(crate) enum Memory {
    Rom,
    Xip,
    Sram,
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

pub(crate) trait WindowFetch {
    /// Return a window containing the requested halfword, or EMPTY.
    fn fetch_window(&self, pc: u32) -> FetchWindow;
    fn fetch_memory(&self, memory: Memory) -> &FlatMemory;
    #[cfg(test)]
    fn window_read16(&self, window: &FetchWindow, addr: u32) -> u16;
}

/// Cache the backing memory's base independently of the MPU-clipped interval.
#[derive(Clone, Copy)]
pub(crate) struct CachedFetchWindow {
    window: FetchWindow,
    memory_base: u32,
}

impl CachedFetchWindow {
    pub(crate) const EMPTY: Self = Self {
        window: FetchWindow::EMPTY,
        memory_base: 0,
    };
}

pub(crate) trait FetchPolicy<Ctx, B> {
    fn halfword(&mut self, bus: &B, ctx: &Ctx, addr: u32) -> Option<u16>;
}

pub(crate) struct DirectFetch;

impl<Ctx, B: BusAccessor<Ctx>> FetchPolicy<Ctx, B> for DirectFetch {
    #[inline(always)]
    fn halfword(&mut self, bus: &B, ctx: &Ctx, addr: u32) -> Option<u16> {
        bus.fetch16_fast(ctx, addr)
    }
}

impl<Ctx, B: WindowFetch + BusAccessor<Ctx>> FetchPolicy<Ctx, B> for CachedFetchWindow {
    #[inline(always)]
    fn halfword(&mut self, bus: &B, ctx: &Ctx, addr: u32) -> Option<u16> {
        if !self.window.contains(addr) {
            self.window = bus.fetch_window(addr);
            if self.window.len == 0 {
                return bus.fetch16_fast(ctx, addr);
            }
            self.memory_base = bus.fetch_memory(self.window.memory).base();
        }
        let off = (addr - self.memory_base) as usize;
        let bytes = bus.fetch_memory(self.window.memory).as_slice();
        let hw = u16::from_le_bytes(bytes[off..off + 2].try_into().unwrap());
        debug_assert_eq!(bus.fetch16_fast(ctx, addr), Some(hw));
        Some(hw)
    }
}
