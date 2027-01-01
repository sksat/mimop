//! A block may retry an instruction on the ordinary bus only before any effect.
//! SRAM mapping and writability are fixed for the duration of a quiet run.

use super::{CoreBusStorage, MpuCheckedBus, QuietBus};
use crate::cpu::v7m::block::BlockMemory;
use crate::exclusive::Reservation;
use crate::mpu::MpuPolicyStorage;
use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode, width_bytes};
use mimop_rp_common::memory::FlatMemory;
use std::{cell::Cell, ops::Range};

pub(super) trait Mode: Copy {
    fn hull(self, _code: Range<u32>) {}
    fn access(
        self,
        _ram: &FlatMemory,
        _addr: u32,
        _len: u64,
        _kind: BusAccessKind,
        _probe: bool,
    ) -> bool {
        true
    }
}

/// Only for a peer without a reservation, whose stores cannot owe an event.
impl Mode for () {}

/// Declines stores into the granule the peer has reserved. They owe the peer
/// an event before the next core runs (`Deferred`), so the ordinary path has
/// to retire them. The reservation cannot change within a chain, because
/// blocks hold no exclusives. A mode of its own keeps the test out of every
/// chain that runs without a reservation.
impl Mode for Reservation {
    #[inline]
    fn access(
        self,
        _ram: &FlatMemory,
        addr: u32,
        len: u64,
        kind: BusAccessKind,
        _probe: bool,
    ) -> bool {
        kind == BusAccessKind::Read || !self.overlaps(addr, len as u32)
    }
}

struct SramWindow {
    base: u32,
    size: u64,
    writable: bool,
    direct_words: bool,
}

/// Mixed blocks run only before the next possible DMA write. Dual quanta
/// exclude conflicting other-core writes before committing. Privilege
/// and MPU/SAU permissions stay fixed (MMIO writes decline). Only mixed blocks
/// can store, so checking every scalar, VFP and fast word store here against
/// the entire chain's checked-byte hull protects every reused validation.
/// An overlap ends the chain immediately after the instruction.
pub(super) struct BlockBus<'b, B, M = ()> {
    mode: M,
    pub(super) inner: &'b mut B,
    sram: SramWindow,
    pub(super) code: Range<u32>,
    declined: Cell<bool>,
    code_written: bool,
}

impl<'b, 'm, 'a, L, M: Mode, P: MpuPolicyStorage<'m, ()>>
    BlockBus<'b, MpuCheckedBus<'m, QuietBus<'a, L>, P>, M>
{
    pub(super) fn new(
        inner: &'b mut MpuCheckedBus<'m, QuietBus<'a, L>, P>,
        code: Range<u32>,
        mode: M,
    ) -> Self {
        let ram = inner.inner().bus.sram();
        let sram = SramWindow {
            base: ram.base(),
            size: ram.as_slice().len() as u64,
            writable: !ram.is_read_only(),
            // Every address admitted by contains is in the SRAM decode window.
            direct_words: inner.can_forward_words(&(), 0x2000_0000, 0x1000_0000 / 4),
        };
        Self {
            mode,
            inner,
            sram,
            code,
            declined: Cell::new(false),
            code_written: false,
        }
    }

    #[inline(always)]
    fn contains(&self, addr: u32, len: u64, kind: BusAccessKind) -> bool {
        addr >> 28 == 2
            && u64::from(addr.wrapping_sub(self.sram.base)) + len <= self.sram.size
            && (kind == BusAccessKind::Read || self.sram.writable)
    }

    #[inline]
    fn allowed(&self, addr: u32, len: u64, kind: BusAccessKind, probe: bool) -> bool {
        if self
            .mode
            .access(self.inner.inner().bus.sram(), addr, len, kind, probe)
        {
            true
        } else {
            self.declined.set(true);
            false
        }
    }

    #[inline(always)]
    fn check(
        &self,
        address: u32,
        len: u64,
        kind: BusAccessKind,
        probe: bool,
    ) -> Result<(), BusError> {
        if self.contains(address, len, kind) && self.allowed(address, len, kind, probe) {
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

impl<B, M> BlockMemory<()> for BlockBus<'_, B, M>
where
    Self: BusAccessor<()>,
{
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
            self.check(addr, size_of::<$ty>() as u64, BusAccessKind::Read, false)?;
            if self.sram.direct_words && addr.is_multiple_of(size_of::<$ty>() as u32) {
                let offset = addr.wrapping_sub(self.sram.base) as usize;
                let ram = self.inner.inner().bus.sram().as_slice();
                return Ok(<$ty>::from_le_bytes(
                    ram[offset..offset + size_of::<$ty>()].try_into().unwrap(),
                ));
            }
            self.inner.$read(ctx, addr)
        }
        #[inline(always)]
        fn $write(&mut self, ctx: &(), addr: u32, value: $ty) -> Result<(), BusError> {
            self.check(addr, size_of::<$ty>() as u64, BusAccessKind::Write, false)?;
            if self.sram.direct_words && addr.is_multiple_of(size_of::<$ty>() as u32) {
                let offset = addr.wrapping_sub(self.sram.base) as usize;
                let system = self.inner.inner_mut();
                let ram = system.bus.sram_mut().as_mut_slice();
                ram[offset..offset + size_of::<$ty>()].copy_from_slice(&value.to_le_bytes());
                system.observe_core_write(
                    system.local.core(ctx).core_id,
                    addr,
                    size_of::<$ty>() as u32,
                );
            } else {
                self.inner.$write(ctx, addr, value)?;
            }
            self.written(addr, size_of::<$ty>() as u32);
            Ok(())
        }
    };
}

// No fetch, TT or exclusive operation occurs in an admitted body.
impl<'a, 'm, M: Mode, L: CoreBusStorage<'a, ()>, P: MpuPolicyStorage<'m, ()>> BusAccessor<()>
    for BlockBus<'_, MpuCheckedBus<'m, QuietBus<'a, L>, P>, M>
{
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
        self.check(addr, width_bytes(width).into(), kind, true)?;
        self.inner.probe(ctx, addr, width, kind)
    }
    fn probe_unaligned(
        &self,
        ctx: &(),
        addr: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(addr, width_bytes(width).into(), kind, true)?;
        self.inner.probe_unaligned(ctx, addr, width, kind)
    }
    fn probe_words(
        &self,
        ctx: &(),
        addr: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(addr, 4 * u64::from(count), kind, true)?;
        self.inner.probe_words(ctx, addr, count, kind)
    }

    // An ordinary miss can fall back to a checked probe. A speculative
    // conflict also denies the probe, before any destination changes.
    #[inline(always)]
    fn read_words_fast(&mut self, ctx: &(), addr: u32, out: &mut [u32]) -> bool {
        if !self.contains(addr, size_of_val(out) as u64, BusAccessKind::Read)
            || !self.allowed(addr, size_of_val(out) as u64, BusAccessKind::Read, false)
        {
            return false;
        }
        if !self.sram.direct_words {
            return self.inner.read_words_fast(ctx, addr, out);
        }
        let offset = addr.wrapping_sub(self.sram.base) as usize;
        let bytes = &self.inner.inner().bus.sram().as_slice()[offset..];
        let src = bytes.as_chunks::<4>().0;
        for (i, word) in out.iter_mut().enumerate() {
            *word = u32::from_le_bytes(src[i]);
        }
        true
    }
    #[inline(always)]
    fn write_words_fast(&mut self, ctx: &(), addr: u32, words: &[u32]) -> bool {
        let len = size_of_val(words);
        if !self.contains(addr, len as u64, BusAccessKind::Write)
            || !self.allowed(addr, len as u64, BusAccessKind::Write, false)
        {
            return false;
        }
        if self.sram.direct_words {
            let offset = addr.wrapping_sub(self.sram.base) as usize;
            let system = self.inner.inner_mut();
            let bytes = &mut system.bus.sram_mut().as_mut_slice()[offset..];
            let dst = bytes.as_chunks_mut::<4>().0;
            for (i, word) in words.iter().enumerate() {
                dst[i] = word.to_le_bytes();
            }
            debug_assert!(
                !system
                    .monitor
                    .reservation(1 - system.local.core(ctx).core_id)
                    .is_some_and(|peer| peer.overlaps(addr, len as u32))
            );
        } else if !self.inner.write_words_fast(ctx, addr, words) {
            return false;
        }
        self.written(addr, len as u32);
        true
    }

    fn activate_lazy_fp(
        &mut self,
        ctx: &(),
        address: u32,
        owner: mimop::bus::LazyFpOwner,
    ) -> Result<(), BusError> {
        self.inner.activate_lazy_fp(ctx, address, owner)
    }
    fn read_sysreg32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
        self.inner.read_sysreg32(ctx, address)
    }
    fn coprocessor_tick(&self) -> Option<u64> {
        self.inner.coprocessor_tick()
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
    use super::super::{
        BusEffects, CHAIN_CHUNK, CpuCore, Rp2350System, Tick,
        host_input_contract_tests::test_bus_with,
    };
    use super::*;
    use crate::mpu::{Mpu, ctrl, reg};

    const BASE: u32 = 0x2000_0000;

    #[test]
    fn restrictive_mpu_leaves_permission_fault_to_probe() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut mpu = Mpu::new();
        // Only the first 32 bytes are accessible to unprivileged code.
        mpu.write(reg::RBAR, BASE | (1 << 1));
        mpu.write(reg::RLAR, BASE | 1);
        mpu.write(reg::CTRL, ctrl::ENABLE);
        let mut inner = MpuCheckedBus::new(
            test_bus_with::<false>(&mut sys, &mut effects),
            &mut mpu,
            false,
            false,
        );
        let mut bus = BlockBus::new(&mut inner, BASE..BASE + 32, ());
        assert!(!bus.sram.direct_words);
        let mut out = [7; 2];
        for addr in [BASE, BASE + 28] {
            assert!(!bus.read_words_fast(&(), addr, &mut out));
            assert!(!bus.write_words_fast(&(), addr, &[1, 2]));
        }
        assert_eq!(out, [7; 2]);
        assert!(!bus.declined.get() && !bus.code_written);
        for kind in [BusAccessKind::Read, BusAccessKind::Write] {
            assert_eq!(bus.probe_words(&(), BASE, 2, kind), Ok(()));
            assert_eq!(
                bus.probe_words(&(), BASE + 28, 2, kind),
                Err(BusError::AccessViolation { address: BASE + 32 })
            );
        }
    }

    #[test]
    fn direct_words_respect_sram_edges_and_read_only_memory() {
        for read_only in [false, true] {
            let mut sys = Rp2350System::new();
            let mut effects = BusEffects::default();
            let mut mpu = Mpu::new();
            *sys.bus.sram_mut() = FlatMemory::new(BASE, 64, read_only);
            sys.bus.sram_mut().load(BASE + 60, &[1, 2, 3, 4]);
            let mut inner = MpuCheckedBus::new(
                test_bus_with::<false>(&mut sys, &mut effects),
                &mut mpu,
                true,
                false,
            );
            let mut bus = BlockBus::new(&mut inner, BASE..BASE + 64, ());
            assert!(bus.sram.direct_words);
            let mut out = [7; 2];
            for addr in [BASE - 4, BASE + 60, BASE + 64, 0x1000_0000] {
                assert!(!bus.read_words_fast(&(), addr, &mut out));
                assert!(!bus.write_words_fast(&(), addr, &[1, 2]));
            }
            assert_eq!(out, [7; 2]);
            assert!(!bus.declined.get() && !bus.code_written);
            assert!(bus.read_words_fast(&(), BASE + 56, &mut out));
            assert_eq!(out, [0, 0x04030201]);
            for addr in [BASE, BASE + 56] {
                assert_eq!(
                    bus.write_words_fast(&(), addr, &[0x12345678, 9]),
                    !read_only
                );
                assert!(bus.read_words_fast(&(), addr, &mut out));
                if !read_only {
                    assert_eq!(out, [0x12345678, 9]);
                }
            }
            assert_eq!(bus.code_written, !read_only);
            if read_only {
                assert_eq!(out, [0, 0x04030201]);
            }
        }
    }

    #[test]
    fn stores_decline_only_into_the_peer_granule() {
        for writer in [0, 1] {
            let mut sys = Rp2350System::new();
            let mut effects = BusEffects::default();
            let mut mpu = Mpu::new();
            let mut system = test_bus_with::<false>(&mut sys, &mut effects);
            system.local.core_id = writer;
            assert!(system.monitor.exclusive_read(writer, BASE + 12, 4));
            assert!(system.monitor.exclusive_read(1 - writer, BASE + 16, 4));
            let peer = system.monitor.reservation(1 - writer).unwrap();
            let mut inner = MpuCheckedBus::new(system, &mut mpu, true, false);
            let mut bus = BlockBus::new(&mut inner, BASE + 12..BASE + 16, peer);
            assert!(bus.sram.direct_words);
            assert!(bus.write_words_fast(&(), BASE + 32, &[1]));
            assert!(!bus.code_written);
            assert!(bus.write_words_fast(&(), BASE + 8, &[2, 3]));
            assert!(bus.code_written && !bus.declined.get());
            // The first word of a declined transfer must not land either.
            assert!(!bus.write_words_fast(&(), BASE + 12, &[4, 5]));
            assert!(bus.declined.get());
            assert!(
                bus.probe_words(&(), BASE + 12, 2, BusAccessKind::Write)
                    .is_err()
            );
            assert!(bus.write8(&(), BASE + 31, 6).is_err());
            assert_eq!(bus.read32(&(), BASE + 12), Ok(3));
            assert_eq!(bus.read32(&(), BASE + 28), Ok(0));
            assert_eq!(
                bus.inner.inner().monitor.reservation(1 - writer),
                Some(peer)
            );
        }
    }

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
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(8)));
        assert_eq!(sys.block_ticks(), 0);
        assert_eq!(sys.chain_probes[0].slot_retries, 0);
        assert_eq!(sys.chain_probes[0].countdown, 2 * CHAIN_CHUNK + 1 - 8);
    }
}
