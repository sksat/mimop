//! CPU bus wrapper for opt-in lenient MMIO.

use super::LenientMmio;
use crate::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode};

/// SoC-specific mapping and lane semantics for unmodelled registers.
pub trait LenientPolicy {
    fn claims(&self, address: u32) -> bool;
    fn exclusive_write_success(&self) -> bool {
        true
    }
    fn read(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        tick: u64,
        pc: u32,
    ) -> Option<u32>;
    fn write(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        value: u32,
        tick: u64,
        pc: u32,
    ) -> bool;
}

/// CPU data-access view that adds unmodelled registers to an existing bus.
pub struct LenientBus<'a, B, P> {
    pub inner: B,
    pub store: &'a mut LenientMmio,
    pub pc: u32,
    pub tick: u64,
    pub policy: P,
    pub accessed: bool,
}

impl<'a, B, P> LenientBus<'a, B, P> {
    pub fn new(inner: B, store: &'a mut LenientMmio, pc: u32, tick: u64, policy: P) -> Self {
        Self {
            inner,
            store,
            pc,
            tick,
            policy,
            accessed: false,
        }
    }
}

impl<Ctx, B: BusAccessor<Ctx>, P: LenientPolicy> BusAccessor<Ctx> for LenientBus<'_, B, P> {
    fn tt_attribution(
        &self,
        ctx: &Ctx,
        address: u32,
        alt: bool,
        unpriv: bool,
        privileged: bool,
    ) -> Option<u32> {
        self.inner
            .tt_attribution(ctx, address, alt, unpriv, privileged)
    }
    fn is_non_secure_instruction(&self, ctx: &Ctx, address: u32) -> bool {
        self.inner.is_non_secure_instruction(ctx, address)
    }
    fn is_non_secure(&self, ctx: &Ctx) -> bool {
        self.inner.is_non_secure(ctx)
    }
    fn security_changed(&mut self, ctx: &Ctx) {
        self.inner.security_changed(ctx);
    }
    fn check_security(
        &self,
        ctx: &Ctx,
        address: u32,
        bytes: u32,
        fetch: bool,
    ) -> Result<bool, BusError> {
        self.inner.check_security(ctx, address, bytes, fetch)
    }
    fn check_fabric(
        &self,
        ctx: &Ctx,
        address: u32,
        privileged: bool,
        write: bool,
    ) -> Result<(), BusError> {
        self.inner.check_fabric(ctx, address, privileged, write)
    }
    fn activate_lazy_fp(
        &mut self,
        ctx: &Ctx,
        address: u32,
        owner: crate::bus::LazyFpOwner,
    ) -> Result<(), BusError> {
        self.inner.activate_lazy_fp(ctx, address, owner)
    }
    fn coprocessor_tick(&self) -> Option<u64> {
        self.inner.coprocessor_tick()
    }
    fn core_id(&self, ctx: &Ctx) -> Option<usize> {
        self.inner.core_id(ctx)
    }
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        match self.inner.read8(ctx, address) {
            Err(error @ BusError::Unmapped { .. }) => self
                .policy
                .read(self.store, address, 1, self.tick, self.pc)
                .map(|v| {
                    self.accessed = true;
                    v as u8
                })
                .ok_or(error),
            result => result,
        }
    }
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        match self.inner.read16(ctx, address) {
            Err(error @ BusError::Unmapped { .. }) => self
                .policy
                .read(self.store, address, 2, self.tick, self.pc)
                .map(|v| {
                    self.accessed = true;
                    v as u16
                })
                .ok_or(error),
            result => result,
        }
    }
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        match self.inner.read32(ctx, address) {
            Err(error @ BusError::Unmapped { .. }) => self
                .policy
                .read(self.store, address, 4, self.tick, self.pc)
                .inspect(|_| {
                    self.accessed = true;
                })
                .ok_or(error),
            result => result,
        }
    }
    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        match self.inner.write8(ctx, address, value) {
            Err(BusError::Unmapped { .. })
                if self
                    .policy
                    .write(self.store, address, 1, value.into(), self.tick, self.pc) =>
            {
                self.accessed = true;
                Ok(())
            }
            result => result,
        }
    }
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        match self.inner.write16(ctx, address, value) {
            Err(BusError::Unmapped { .. })
                if self
                    .policy
                    .write(self.store, address, 2, value.into(), self.tick, self.pc) =>
            {
                self.accessed = true;
                Ok(())
            }
            result => result,
        }
    }
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        match self.inner.write32(ctx, address, value) {
            Err(BusError::Unmapped { .. })
                if self
                    .policy
                    .write(self.store, address, 4, value, self.tick, self.pc) =>
            {
                self.accessed = true;
                Ok(())
            }
            result => result,
        }
    }
    fn read_sysreg32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        self.inner.read_sysreg32(ctx, address)
    }
    fn probe(
        &self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        match self.inner.probe(ctx, address, width, kind) {
            Err(BusError::Unmapped { address }) if self.policy.claims(address) => Ok(()),
            result => result,
        }
    }
    fn probe_unaligned(
        &self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        match self.inner.probe_unaligned(ctx, address, width, kind) {
            Err(BusError::Unmapped { address }) if self.policy.claims(address) => Ok(()),
            result => result,
        }
    }
    fn read_words_fast(&mut self, ctx: &Ctx, addr: u32, out: &mut [u32]) -> bool {
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&out.len()));
        self.inner.read_words_fast(ctx, addr, out)
    }

    fn write_words_fast(&mut self, ctx: &Ctx, addr: u32, words: &[u32]) -> bool {
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&words.len()));
        self.inner.write_words_fast(ctx, addr, words)
    }

    fn probe_words(
        &self,
        ctx: &Ctx,
        address: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        match self.inner.probe_words(ctx, address, count, kind) {
            Err(BusError::Unmapped { .. }) => {
                for i in 0..count {
                    self.probe(
                        ctx,
                        address.wrapping_add(i.wrapping_mul(4)),
                        AccessWidth::Word,
                        kind,
                    )?;
                }
                Ok(())
            }
            result => result,
        }
    }
    fn fetch16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        self.inner.fetch16(ctx, address)
    }
    fn fetch16_fast(&self, ctx: &Ctx, address: u32) -> Option<u16> {
        self.inner.fetch16_fast(ctx, address)
    }
    fn has_access_policy(&self) -> bool {
        self.inner.has_access_policy()
    }
    fn set_access_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        self.inner.set_access_mode(mode)
    }
    fn read_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        match self.inner.read_exclusive(ctx, address, width) {
            Err(error @ BusError::Unmapped { .. }) => self
                .policy
                .read(
                    self.store,
                    address,
                    crate::bus::width_bytes(width) as u8,
                    self.tick,
                    self.pc,
                )
                .inspect(|_| {
                    self.accessed = true;
                })
                .ok_or(error),
            result => result,
        }
    }
    fn read_exclusive_status(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
    ) -> Result<(u32, bool), BusError> {
        match self.inner.read_exclusive_status(ctx, address, width) {
            Err(error @ BusError::Unmapped { .. }) => self
                .policy
                .read(
                    self.store,
                    address,
                    crate::bus::width_bytes(width) as u8,
                    self.tick,
                    self.pc,
                )
                .map(|v| {
                    self.accessed = true;
                    (v, true)
                })
                .ok_or(error),
            result => result,
        }
    }
    fn write_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<bool, BusError> {
        match self.inner.write_exclusive(ctx, address, width, value) {
            Err(BusError::Unmapped { .. })
                if self.policy.write(
                    self.store,
                    address,
                    crate::bus::width_bytes(width) as u8,
                    value,
                    self.tick,
                    self.pc,
                ) =>
            {
                self.accessed = true;
                Ok(self.policy.exclusive_write_success())
            }
            result => result,
        }
    }
}

#[cfg(test)]
mod bus_tests {
    use super::*;
    use crate::lenient_mmio::{MmioAccessDirection, MmioWriteKind};
    use std::cell::RefCell;

    struct Policy;
    impl LenientPolicy for Policy {
        fn claims(&self, address: u32) -> bool {
            (0x4000..0x4004).contains(&address)
        }
        fn read(
            &self,
            store: &mut LenientMmio,
            address: u32,
            width: u8,
            tick: u64,
            pc: u32,
        ) -> Option<u32> {
            self.claims(address).then(|| {
                store.record_access(
                    "MOCK",
                    0x4000,
                    address & !3,
                    address,
                    MmioAccessDirection::Read,
                    width,
                    tick,
                    pc,
                );
                store.read(address & !3)
            })
        }
        fn write(
            &self,
            store: &mut LenientMmio,
            address: u32,
            width: u8,
            value: u32,
            tick: u64,
            pc: u32,
        ) -> bool {
            if !self.claims(address) {
                return false;
            }
            store.record_access(
                "MOCK",
                0x4000,
                address & !3,
                address,
                MmioAccessDirection::Write,
                width,
                tick,
                pc,
            );
            store.write(address & !3, value, u32::MAX, MmioWriteKind::Normal);
            true
        }
    }
    #[derive(Default)]
    struct Inner {
        calls: RefCell<Vec<&'static str>>,
    }
    impl Inner {
        fn mark(&self, method: &'static str) {
            self.calls.borrow_mut().push(method);
        }
        fn result<T>(&self, method: &'static str, address: u32, value: T) -> Result<T, BusError> {
            self.mark(method);
            if address == 0x10 {
                Err(BusError::ReadOnly { address })
            } else if address >= 0x4000 {
                Err(BusError::Unmapped { address })
            } else {
                Ok(value)
            }
        }
    }
    impl BusAccessor<()> for Inner {
        fn read_words_fast(&mut self, _: &(), _: u32, _: &mut [u32]) -> bool {
            self.mark("read_words_fast");
            false
        }
        fn write_words_fast(&mut self, _: &(), _: u32, _: &[u32]) -> bool {
            self.mark("write_words_fast");
            false
        }
        fn core_id(&self, _: &()) -> Option<usize> {
            self.mark("core_id");
            Some(7)
        }
        fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
            self.result("read8", a, 8)
        }
        fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
            self.result("read16", a, 16)
        }
        fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
            self.result("read32", a, 32)
        }
        fn read_sysreg32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
            self.result("read_sysreg32", a, 33)
        }
        fn write8(&mut self, _: &(), a: u32, _: u8) -> Result<(), BusError> {
            self.result("write8", a, ())
        }
        fn write16(&mut self, _: &(), a: u32, _: u16) -> Result<(), BusError> {
            self.result("write16", a, ())
        }
        fn write32(&mut self, _: &(), a: u32, _: u32) -> Result<(), BusError> {
            self.result("write32", a, ())
        }
        fn probe(&self, _: &(), a: u32, _: AccessWidth, _: BusAccessKind) -> Result<(), BusError> {
            self.result("probe", a, ())
        }
        fn probe_unaligned(
            &self,
            _: &(),
            a: u32,
            _: AccessWidth,
            _: BusAccessKind,
        ) -> Result<(), BusError> {
            self.result("probe_unaligned", a, ())
        }
        fn probe_words(
            &self,
            _: &(),
            a: u32,
            count: u32,
            _: BusAccessKind,
        ) -> Result<(), BusError> {
            self.mark("probe_words");
            for i in 0..count {
                let word = a + 4 * i;
                if word >= 0x4000 {
                    return Err(BusError::Unmapped { address: word });
                }
            }
            Ok(())
        }
        fn fetch16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
            self.result("fetch16", a, 0)
        }
        fn fetch16_fast(&self, _: &(), _: u32) -> Option<u16> {
            self.mark("fetch16_fast");
            Some(0)
        }
        fn has_access_policy(&self) -> bool {
            self.mark("has_access_policy");
            true
        }
        fn set_access_mode(&mut self, _: CpuAccessMode) -> CpuAccessMode {
            self.mark("set_access_mode");
            CpuAccessMode::VectorTable
        }
        fn read_exclusive(&mut self, _: &(), a: u32, _: AccessWidth) -> Result<u32, BusError> {
            self.result("read_exclusive", a, 42)
        }
        fn read_exclusive_status(
            &mut self,
            _: &(),
            a: u32,
            _: AccessWidth,
        ) -> Result<(u32, bool), BusError> {
            self.result("read_exclusive_status", a, (42, false))
        }
        fn write_exclusive(
            &mut self,
            _: &(),
            a: u32,
            _: AccessWidth,
            _: u32,
        ) -> Result<bool, BusError> {
            self.result("write_exclusive", a, false)
        }
    }
    #[test]
    fn forwards_all_methods_and_only_services_claimed_unmapped_data() {
        let mut store = LenientMmio::default();
        let mut bus = LenientBus::new(Inner::default(), &mut store, 0x123, 9, Policy);
        assert_eq!(
            bus.read32(&(), 0x10),
            Err(BusError::ReadOnly { address: 0x10 })
        );
        assert_eq!(
            bus.read32(&(), 0x5000),
            Err(BusError::Unmapped { address: 0x5000 })
        );
        assert_eq!(bus.read32(&(), 0x4000), Ok(0));
        assert_eq!(bus.write32(&(), 0x4000, 0x55), Ok(()));
        assert_eq!(bus.read32(&(), 0x4000), Ok(0x55));
        assert!(bus.accessed);
        assert_eq!(bus.store.warnings().len(), 1);
        assert_eq!(bus.store.warnings()[0].pc, 0x123);
        assert_eq!(bus.core_id(&()), Some(7));
        assert_eq!(bus.read8(&(), 0), Ok(8));
        assert_eq!(bus.read16(&(), 0), Ok(16));
        assert_eq!(bus.read_sysreg32(&(), 0), Ok(33));
        assert_eq!(bus.write8(&(), 0, 1), Ok(()));
        assert_eq!(bus.write16(&(), 0, 1), Ok(()));
        assert_eq!(bus.write32(&(), 0, 1), Ok(()));
        assert_eq!(
            bus.probe(&(), 0x4000, AccessWidth::Word, BusAccessKind::Read),
            Ok(())
        );
        assert_eq!(
            bus.probe_unaligned(&(), 0x4000, AccessWidth::Word, BusAccessKind::Read),
            Ok(())
        );
        assert_eq!(
            bus.probe_words(&(), 0x4000, 2, BusAccessKind::Read),
            Err(BusError::Unmapped { address: 0x4004 })
        );
        assert!(!bus.read_words_fast(&(), 0, &mut [0]));
        assert!(!bus.write_words_fast(&(), 0, &[1]));
        assert_eq!(bus.fetch16(&(), 0), Ok(0));
        assert_eq!(bus.fetch16_fast(&(), 0), Some(0));
        assert!(bus.has_access_policy());
        assert_eq!(
            bus.set_access_mode(CpuAccessMode::Current),
            CpuAccessMode::VectorTable
        );
        assert_eq!(bus.read_exclusive(&(), 0, AccessWidth::Word), Ok(42));
        assert_eq!(
            bus.read_exclusive_status(&(), 0, AccessWidth::Word),
            Ok((42, false))
        );
        assert_eq!(bus.write_exclusive(&(), 0, AccessWidth::Word, 1), Ok(false));
        assert_eq!(
            bus.write_exclusive(&(), 0x4000, AccessWidth::Word, 1),
            Ok(true)
        );
        let calls = bus.inner.calls.borrow();
        for method in [
            "core_id",
            "read8",
            "read16",
            "read32",
            "read_sysreg32",
            "write8",
            "write16",
            "write32",
            "probe",
            "probe_unaligned",
            "probe_words",
            "read_words_fast",
            "write_words_fast",
            "fetch16",
            "fetch16_fast",
            "has_access_policy",
            "set_access_mode",
            "read_exclusive",
            "read_exclusive_status",
            "write_exclusive",
        ] {
            assert!(calls.contains(&method), "{method} was not forwarded");
        }
    }
}
