//! A block may retry an instruction on the ordinary bus only before any effect.
//! SRAM mapping and writability are fixed for the duration of a quiet run.

use super::{MpuCheckedBus, SystemBus};
use crate::cpu::mainline::block::BlockMemory;
use essiun_core::bus::{
    AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode, width_bytes,
};
use std::{cell::Cell, ops::Range};

struct SramWindow {
    base: u32,
    size: u64,
    writable: bool,
}

/// The quiet deadline excludes DMA, PIO, host and other-core writes. Privilege
/// and MPU/SAU permissions stay fixed (MMIO writes decline). Only mixed blocks
/// can store, so checking every scalar, VFP and fast word store here against
/// the entire chain's checked-byte hull protects every reused validation.
/// An overlap ends the chain immediately after the instruction.
pub(super) struct BlockBus<'b, B> {
    pub(super) inner: &'b mut B,
    sram: SramWindow,
    pub(super) code: Range<u32>,
    declined: Cell<bool>,
    code_written: bool,
}

impl<'b, 'm, 'a, L, P> BlockBus<'b, MpuCheckedBus<'m, SystemBus<'a, L>, P>> {
    pub(super) fn new(
        inner: &'b mut MpuCheckedBus<'m, SystemBus<'a, L>, P>,
        code: Range<u32>,
    ) -> Self {
        let ram = inner.inner().bus.sram();
        let sram = SramWindow {
            base: ram.base(),
            size: ram.as_slice().len() as u64,
            writable: !ram.is_read_only(),
        };
        Self {
            inner,
            sram,
            code,
            declined: Cell::new(false),
            code_written: false,
        }
    }
}

impl<B> BlockBus<'_, B> {
    #[inline(always)]
    fn contains(&self, addr: u32, len: u64, kind: BusAccessKind) -> bool {
        addr >> 28 == 2
            && u64::from(addr.wrapping_sub(self.sram.base)) + len <= self.sram.size
            && (kind == BusAccessKind::Read || self.sram.writable)
    }

    #[inline(always)]
    fn check(&self, address: u32, len: u64, kind: BusAccessKind) -> Result<(), BusError> {
        if self.contains(address, len, kind) {
            Ok(())
        } else {
            self.declined.set(true);
            Err(BusError::Unmapped { address })
        }
    }

    #[inline(always)]
    fn written(&mut self, addr: u32, len: u32) {
        self.code_written |=
            addr < self.code.end && u64::from(self.code.start) < u64::from(addr) + u64::from(len);
    }
}

impl<B: BusAccessor<()>> BlockMemory<()> for BlockBus<'_, B> {
    fn declined(&self) -> bool {
        self.declined.get()
    }
    fn code_written(&self) -> bool {
        self.code_written
    }
}

macro_rules! scalar {
    ($read:ident,$write:ident,$ty:ty) => {
        #[inline(always)]
        fn $read(&mut self, ctx: &(), addr: u32) -> Result<$ty, BusError> {
            self.check(addr, size_of::<$ty>() as u64, BusAccessKind::Read)?;
            self.inner.$read(ctx, addr)
        }
        #[inline(always)]
        fn $write(&mut self, ctx: &(), addr: u32, value: $ty) -> Result<(), BusError> {
            self.check(addr, size_of::<$ty>() as u64, BusAccessKind::Write)?;
            self.inner.$write(ctx, addr, value)?;
            self.written(addr, size_of::<$ty>() as u32);
            Ok(())
        }
    };
}

// No fetch, TT or exclusive operation occurs in an admitted body.
impl<B: BusAccessor<()>> BusAccessor<()> for BlockBus<'_, B> {
    scalar!(read8, write8, u8);
    scalar!(read16, write16, u16);
    scalar!(read32, write32, u32);

    fn probe(
        &self,
        ctx: &(),
        addr: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(addr, width_bytes(width).into(), kind)?;
        self.inner.probe(ctx, addr, width, kind)
    }
    fn probe_unaligned(
        &self,
        ctx: &(),
        addr: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(addr, width_bytes(width).into(), kind)?;
        self.inner.probe_unaligned(ctx, addr, width, kind)
    }
    fn probe_words(
        &self,
        ctx: &(),
        addr: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(addr, 4 * u64::from(count), kind)?;
        self.inner.probe_words(ctx, addr, count, kind)
    }

    // A fast-path miss has no effects. Only the fallback probe may decline.
    #[inline(always)]
    fn read_words_fast(&mut self, ctx: &(), addr: u32, out: &mut [u32]) -> bool {
        self.contains(addr, size_of_val(out) as u64, BusAccessKind::Read)
            && self.inner.read_words_fast(ctx, addr, out)
    }
    #[inline(always)]
    fn write_words_fast(&mut self, ctx: &(), addr: u32, words: &[u32]) -> bool {
        let len = size_of_val(words);
        if self.contains(addr, len as u64, BusAccessKind::Write)
            && self.inner.write_words_fast(ctx, addr, words)
        {
            self.written(addr, len as u32);
            true
        } else {
            false
        }
    }

    fn read_sysreg32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
        self.inner.read_sysreg32(ctx, address)
    }
    fn core_id(&self, ctx: &()) -> Option<usize> {
        self.inner.core_id(ctx)
    }
    fn set_access_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        self.inner.set_access_mode(mode)
    }
    fn has_access_policy(&self) -> bool {
        self.inner.has_access_policy()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CHAIN_CHUNK, CpuCore, Rp2350System, Tick};

    #[test]
    fn first_instruction_decline_skips_the_hop_round() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        sys.bus.sram_mut().load(pc, &0xe7fd_6808u32.to_le_bytes());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        state.r[1] = 0x1000_0000;
        sys.gpio_dirty = false;
        assert!(sys.run_core0_quiet::<false, false, false, false>(Tick(8)));
        assert_eq!(sys.block_ticks(), 0);
        assert_eq!(sys.chain_probe.slot_retries, 0);
        assert_eq!(sys.chain_probe.countdown, 2 * CHAIN_CHUNK + 1 - 8);
    }
}
