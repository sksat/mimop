//! Checked execution for unprivileged code or an enabled MPU (ARMv6-M B3.5).
//! The SoC selects it at an instruction boundary, so the unchecked path of a
//! core that leaves the MPU off never sees it.

use mimop::bus::{AccessWidth, BusAccessor, BusError};

use super::decode::{self, DecodedInsn};
use super::decode_cache::{DecodeCache, DecodeCacheEntry, Slot};
use super::execute::{self, CpuError};
use super::pmsav6::{Access, Pmsa, default_map_xn};
use super::scs::{MpuBank, Scs};
use super::{CpuState, ExecMode, V6mProfile};
use crate::pmsa::Window;
use crate::v6m::systick::Reference;

// DDI 0419E D3.6.1 reserves the v7-M fault registers. Tock's common
// HardFault handler snapshots them even on M0+, where no syndrome exists.
pub fn ppb_fallback<const I: usize, M: MpuBank, R: Reference>(
    scs: &Scs<I, M, R>,
    address: u32,
) -> Option<u32> {
    match address {
        0xe000_ed28 | 0xe000_ed2c | 0xe000_ed34 | 0xe000_ed38 | 0xe000_ed3c => Some(0),
        _ => scs.read_mpu(address),
    }
}

/// Whether the SCS can complete an access that the ordinary bus reported as unmapped.
pub fn in_scs_fallback(address: u32) -> bool {
    matches!(address, 0xe000_ed28..=0xe000_ed3f | 0xe000_ed90..=0xe000_eda3)
}

/// CPU bus of a SoC, including the PPB, that also exposes the MPU its SCS owns.
pub trait ProtectedPort<Ctx, const N: usize>: BusAccessor<Ctx> {
    fn mpu(&self) -> &Pmsa<N>;
    /// Fetch effects belong to this miss only, never to a cached instruction.
    fn fetch_ends_batch(&self) -> bool {
        false
    }
    /// Called before an instruction enters the decode cache, for a SoC that
    /// tracks cached code to detect self-modification.
    fn code_cached(&mut self, _pc: u32, _width: u32) {}
}

/// Valid for one batch only. MPU and CONTROL writes and exception
/// transitions end the batch before the next fetch.
pub struct ProtectedBus<B, Ctx, const N: usize> {
    inner: B,
    privileged: bool,
    negative: bool,
    active: bool,
    execute: Window,
    // Batch-local copies avoid repeated atomic loads within a read or write stream.
    data: [Window; 2],
    context: core::marker::PhantomData<fn(&Ctx)>,
}

impl<Ctx, const N: usize, B: ProtectedPort<Ctx, N>> ProtectedBus<B, Ctx, N> {
    pub fn new(inner: B, cpu: &CpuState<impl V6mProfile>, negative: bool) -> Self {
        Self {
            privileged: cpu.mode == ExecMode::Handler || cpu.control & 1 == 0,
            negative,
            active: inner.mpu().applies(negative),
            execute: Window::default(),
            data: [Window::default(); 2],
            inner,
            context: core::marker::PhantomData,
        }
    }
    pub fn inner_mut(&mut self) -> &mut B {
        &mut self.inner
    }

    #[cfg(debug_assertions)]
    pub fn assert_context(&self, cpu: &CpuState<impl V6mProfile>, negative: bool) {
        debug_assert_eq!(
            self.privileged,
            cpu.mode == ExecMode::Handler || cpu.control & 1 == 0
        );
        debug_assert_eq!(self.negative, negative);
        debug_assert_eq!(self.active, self.inner.mpu().applies(negative));
    }

    #[cfg(debug_assertions)]
    fn assert_permitted(&self, address: u32, size: u32, access: Access) {
        debug_assert!(self.inner.mpu().permits_uncached(
            address,
            size,
            access,
            self.privileged,
            self.negative
        ));
    }

    fn check(&mut self, address: u32, size: u32, access: Access) -> Result<(), BusError> {
        if address & (size - 1) == 0 && address < 0xe000_0000 {
            let slot = &mut self.data[access as usize];
            if slot.contains_aligned(address) || !self.active {
                #[cfg(debug_assertions)]
                self.assert_permitted(address, size, access);
                return Ok(());
            }
            *slot = self
                .inner
                .mpu()
                .cached_data(address, access, self.privileged);
            if slot.contains_aligned(address) {
                #[cfg(debug_assertions)]
                self.assert_permitted(address, size, access);
                return Ok(());
            }
        }
        self.check_slow(address, size, access)
    }

    // Measured throughput depends on the cold placement hint for both slow paths (DESIGN.md §6.1).
    #[cold]
    fn check_slow(&self, address: u32, size: u32, access: Access) -> Result<(), BusError> {
        if address & (size - 1) != 0 {
            return Err(BusError::Alignment {
                address,
                width: if size == 2 {
                    AccessWidth::HalfWord
                } else {
                    AccessWidth::Word
                },
            });
        }
        if !self.privileged && (0xe0000000..0xe0100000).contains(&address) {
            return Err(BusError::PrivilegeViolation { address });
        }
        if !self
            .inner
            .mpu()
            .permits(address, size, access, self.privileged, self.negative)
        {
            return Err(BusError::AccessViolation { address });
        }
        Ok(())
    }
    fn execute_permission(&self, address: u32) -> Result<Window, CpuError> {
        if address >= 0xe0000000 {
            return Err(CpuError::ExecuteNever { address });
        }
        if address & 1 != 0 {
            return Err(BusError::Alignment {
                address,
                width: AccessWidth::HalfWord,
            }
            .into());
        }
        self.inner
            .mpu()
            .execute_window(address, self.privileged, self.active)
            .ok_or_else(|| BusError::AccessViolation { address }.into())
    }

    pub fn fetch(
        &mut self,
        cache: &mut DecodeCache,
        pc: u32,
        master: &Ctx,
    ) -> Result<(DecodedInsn, u32), CpuError> {
        let (insn, width, _) = self.fetch_batch(cache, pc, master)?;
        Ok((insn.clone(), width))
    }

    pub fn fetch_batch<'a>(
        &mut self,
        cache: &'a mut DecodeCache,
        pc: u32,
        master: &Ctx,
    ) -> Result<(&'a DecodedInsn, u32, bool), CpuError> {
        let (slot, scratch) = cache.checked_slot(pc);
        if slot.hit() && self.execute.covers(pc, slot.decoded().1) {
            #[cfg(debug_assertions)]
            for offset in (0..slot.decoded().1).step_by(2) {
                self.assert_permitted(pc + offset, 2, Access::Execute);
            }
            return Ok(slot.into_decoded());
        }
        self.fetch_slow(slot, pc, master, scratch)
    }

    #[cold]
    fn fetch_slow<'a>(
        &mut self,
        mut slot: Slot<'a>,
        pc: u32,
        master: &Ctx,
        scratch: &'a mut DecodeCacheEntry,
    ) -> Result<(&'a DecodedInsn, u32, bool), CpuError> {
        self.execute = self.execute_permission(pc)?;
        if slot.hit() {
            if slot.decoded().1 == 4 {
                self.execute = self.execute_permission(pc + 2)?;
            }
            return Ok(slot.into_decoded());
        }
        let first = self.inner.read16(master, pc)?;
        let second = if decode::is_32bit_prefix(first) {
            self.execute = self.execute_permission(pc + 2)?;
            Some(self.inner.read16(master, pc + 2)?)
        } else {
            None
        };
        let insn = decode::decode(first, second).map_err(CpuError::DecodeError)?;
        let width = insn.width();
        // An unchecked cache hit after disabling the MPU trusts both halfwords.
        let (insn, width, full) = if !default_map_xn(pc) && (width == 2 || !default_map_xn(pc + 2))
        {
            self.inner.code_cached(pc, width);
            slot.fill(insn, width);
            slot.into_decoded()
        } else {
            scratch.fill_transient(insn, width);
            scratch.decoded()
        };
        Ok((insn, width, full || self.inner.fetch_ends_batch()))
    }
}

impl<Ctx, const N: usize, B: ProtectedPort<Ctx, N>> BusAccessor<Ctx> for ProtectedBus<B, Ctx, N> {
    fn before_transfer(&mut self, ctx: &Ctx, address: u32, words: u32) -> Result<(), BusError> {
        self.inner.before_transfer(ctx, address, words)
    }
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        self.check(address, 1, Access::Read)?;
        self.inner.read8(ctx, address)
    }
    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        self.check(address, 1, Access::Write)?;
        self.inner.write8(ctx, address, value)
    }
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        self.check(address, 2, Access::Read)?;
        self.inner.read16(ctx, address)
    }
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        self.check(address, 2, Access::Write)?;
        self.inner.write16(ctx, address, value)
    }
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        self.check(address, 4, Access::Read)?;
        self.inner.read32(ctx, address)
    }
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        self.check(address, 4, Access::Write)?;
        self.inner.write32(ctx, address, value)
    }
}

/// Restores the registers when a multiword transfer is denied part way.
pub fn execute_checked<P: V6mProfile, Ctx>(
    cpu: &mut CpuState<P>,
    bus: &mut impl BusAccessor<Ctx>,
    master: &Ctx,
    insn: &DecodedInsn,
    width: u32,
) -> Result<(), CpuError> {
    let rollback = TransferRollback::new(cpu, insn);
    let result = execute::execute_decoded(cpu, bus, master, insn, width);
    if let Err(e) = &result {
        rollback.on_error(cpu, e);
    }
    result
}

/// A failed multiword transfer can leave memory partially written.
/// Only the architectural registers roll back on protection or alignment faults.
pub struct TransferRollback<P: V6mProfile>(Option<super::Registers<P>>);

impl<P: V6mProfile> TransferRollback<P> {
    pub fn new(cpu: &CpuState<P>, insn: &DecodedInsn) -> Self {
        Self(execute::is_multiword(insn).then(|| cpu.reg.clone()))
    }

    pub fn on_error(self, cpu: &mut CpuState<P>, error: &CpuError) {
        if let Some(saved) = self.0
            && matches!(
                error,
                CpuError::BusError(
                    BusError::AccessViolation { .. }
                        | BusError::PrivilegeViolation { .. }
                        | BusError::Alignment { .. }
                )
            )
        {
            cpu.reg = saved;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v6m::CortexM0Plus;

    #[derive(Default)]
    struct Port {
        mpu: Pmsa<1>,
        reads: usize,
        cached: Option<(u32, u32)>,
    }

    impl Port {
        fn restricted() -> Self {
            let mut port = Self::default();
            // Full access to the first 256 bytes only.
            port.mpu.write(16, 0x0300_000f).unwrap();
            port.mpu.write(4, 1).unwrap();
            port
        }
    }

    impl ProtectedPort<(), 1> for Port {
        fn mpu(&self) -> &Pmsa<1> {
            &self.mpu
        }
        fn code_cached(&mut self, pc: u32, width: u32) {
            self.cached = Some((pc, width));
        }
    }

    impl BusAccessor<()> for Port {
        fn read8(&mut self, _: &(), _: u32) -> Result<u8, BusError> {
            unreachable!()
        }
        fn write8(&mut self, _: &(), _: u32, _: u8) -> Result<(), BusError> {
            unreachable!()
        }
        fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
            self.reads += 1;
            Ok(match address {
                254 => 0xf000,
                256 => 0xf800,
                _ => unreachable!(),
            })
        }
        fn write16(&mut self, _: &(), _: u32, _: u16) -> Result<(), BusError> {
            unreachable!()
        }
        fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
            assert_eq!(address, 252);
            Ok(42)
        }
        fn write32(&mut self, _: &(), address: u32, _: u32) -> Result<(), BusError> {
            assert_eq!(address, 252);
            Ok(())
        }
    }

    #[test]
    fn check_order() {
        let mut cpu = CpuState::<CortexM0Plus>::default();
        cpu.reg.control = 1;
        let mut bus = ProtectedBus::new(Port::restricted(), &cpu, false);
        let address = 0xe000_ed01;
        assert_eq!(
            bus.read32(&(), address),
            Err(BusError::Alignment {
                address,
                width: AccessWidth::Word
            })
        );
        let address = 0xe000_ed00;
        assert_eq!(
            bus.read32(&(), address),
            Err(BusError::PrivilegeViolation { address })
        );
        assert_eq!(
            bus.read32(&(), 256),
            Err(BusError::AccessViolation { address: 256 })
        );
    }

    #[test]
    fn bl_checks_second_halfword_on_cache_miss_and_hit() {
        let cpu = CpuState::<CortexM0Plus>::default();
        let mut cache = DecodeCache::new();
        let mut bus = ProtectedBus::new(Port::restricted(), &cpu, false);
        let denied = Err(CpuError::BusError(BusError::AccessViolation {
            address: 256,
        }));
        assert_eq!(bus.fetch(&mut cache, 254, &()), denied);
        assert_eq!(bus.inner.reads, 1);
        assert_eq!(bus.inner.cached, None);
        assert!(cache.lookup(254).is_none());

        bus.inner.mpu.write(4, 0).unwrap();
        let mut bus = ProtectedBus::new(bus.inner, &cpu, false);
        assert!(matches!(
            bus.fetch(&mut cache, 254, &()),
            Ok((DecodedInsn::Bl { .. }, 4))
        ));
        assert_eq!(bus.inner.cached, Some((254, 4)));
        assert!(cache.lookup(254).is_some());
        bus.inner.mpu.write(4, 1).unwrap();
        let mut bus = ProtectedBus::new(bus.inner, &cpu, false);
        assert_eq!(bus.fetch(&mut cache, 254, &()), denied);
        assert_eq!(bus.inner.reads, 3);
    }

    #[test]
    fn denied_second_word_restores_registers() {
        for insn in [
            DecodedInsn::Ldm {
                rn: 0,
                register_list: 3,
            },
            DecodedInsn::Stm {
                rn: 0,
                register_list: 3,
            },
            DecodedInsn::Push {
                register_list: 3,
                lr: false,
            },
            DecodedInsn::Pop {
                register_list: 3,
                pc: false,
            },
        ] {
            let mut cpu = CpuState::<CortexM0Plus>::default();
            cpu.r[0] = 252;
            cpu.set_sp(if matches!(insn, DecodedInsn::Push { .. }) {
                260
            } else {
                252
            });
            let saved = cpu.reg.clone();
            let mut bus = ProtectedBus::new(Port::restricted(), &cpu, false);
            assert_eq!(
                execute_checked(&mut cpu, &mut bus, &(), &insn, 2),
                Err(CpuError::BusError(BusError::AccessViolation {
                    address: 256
                })),
                "{insn:?}"
            );
            assert_eq!(cpu.reg, saved, "{insn:?}");
        }
    }
}
