//! Cortex-M33 Memory Protection Unit (PMSAv8) of one RP2350 core, and the
//! CPU-side access-policy decorator ([`MpuCheckedBus`]) that applies it.
//!
//! # Scope
//!
//! The RP2350 M33 implements TrustZone with a Secure and a Non-secure MPU
//! bank of 8 regions each (`MPU_TYPE.DREGION = 8`, `SEPARATE = 0`). An
//! access is checked by the bank of the state it is made in.
//! Registers at `0xE000_ED90..0xE000_EDC8`:
//! `MPU_TYPE` (RO, DREGION = 8), `MPU_CTRL` (ENABLE / HFNMIENA /
//! PRIVDEFENA), `MPU_RNR`, `MPU_RBAR` / `MPU_RLAR` and their aliases
//! `_A1.._A3` (region `(RNR & !3) | n`), `MPU_MAIR0/1`. MAIR is retained;
//! of the memory attributes only "Device" (`attr[7:4] == 0`, always
//! execute-never) has an effect — cacheability / shareability are not
//! modelled. Register accesses are privileged-only (an unprivileged access
//! is a precise BusFault, [`BusError::PrivilegeViolation`]).
//!
//! # Access check ([`Mpu::permits`])
//!
//! 1. Execute from the System space (`>= 0xE000_0000`) is never allowed;
//!    data accesses to the PPB (`0xE000_0000..0xE010_0000`) always use the
//!    default memory map (never MPU regions).
//! 2. The MPU is *effective* when `CTRL.ENABLE = 1`, unless the execution
//!    priority is negative (NMI, HardFault, FAULTMASK) and
//!    `CTRL.HFNMIENA = 0`.
//! 3. Effective: exactly one enabled region containing the address decides
//!    by AP (`RBAR[2:1]`: RW privileged-only / RW any / RO privileged-only
//!    / RO any) and XN (`RBAR[0]`, or a Device attribute); an instruction
//!    fetch also needs read permission. Two or more hits are a fault
//!    (PMSAv8 has no region priority). No hit: privileged accesses with
//!    `PRIVDEFENA = 1` fall back to the default memory map, everything else
//!    faults.
//! 4. Not effective: the default memory map — everything readable and
//!    writable, instructions only outside its execute-never regions
//!    ([`crate::cpu::execute::is_execute_never`]).
//!
//! Regions are precompiled into flat `(base, limit, perms)` entries on
//! every register write, and an MPU that is not enabled never walks them.
//!
//! # The decorator
//!
//! [`MpuCheckedBus`] wraps the bus a core's instruction (or its exception
//! entry / return) runs against. Every access — fetch
//! ([`BusAccessor::fetch16`]), load / store, the side-effect-free
//! [`BusAccessor::probe`] preflights and the exclusives — is checked
//! *before* it reaches the inner bus, so a denied access has no bus side
//! effect and a probe agrees with the real access (the preflight → commit
//! contract of multi-access instructions, stacking and lazy FP saves).
//! A denial is [`BusError::AccessViolation`]; the caller's error path
//! decides which fault it is (fetch → IACCVIOL, data → DACCVIOL + MMFAR,
//! stacking → MSTKERR, unstacking → MUNSTKERR, lazy FP save → MLSPERR —
//! see [`crate::sysexc::classify`]). The privilege is the executing
//! context's unless [`BusAccessor::set_access_mode`] overrides it (LDRT /
//! STRT, lazy FP save, vector-table reads).

use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode, width_bytes};

use crate::cpu::execute::is_execute_never;
use crate::cpu::fetch_window::{FetchWindow, WindowFetch};

/// Number of regions per bank (`MPU_TYPE.DREGION`).
pub const REGIONS: usize = 8;
/// Address of `MPU_TYPE`, the first MPU register.
pub const MPU_BASE: u32 = 0xE000_ED90;
/// One past the last MPU register (`MPU_MAIR1` at `0xE000_EDC4`).
pub const MPU_END: u32 = 0xE000_EDC8;

/// Register offsets from [`MPU_BASE`].
pub mod reg {
    pub const TYPE: u32 = 0x00;
    pub const CTRL: u32 = 0x04;
    pub const RNR: u32 = 0x08;
    pub const RBAR: u32 = 0x0C;
    pub const RLAR: u32 = 0x10;
    pub const RBAR_A1: u32 = 0x14;
    pub const RLAR_A1: u32 = 0x18;
    pub const RBAR_A2: u32 = 0x1C;
    pub const RLAR_A2: u32 = 0x20;
    pub const RBAR_A3: u32 = 0x24;
    pub const RLAR_A3: u32 = 0x28;
    pub const MAIR0: u32 = 0x30;
    pub const MAIR1: u32 = 0x34;
}

/// `MPU_CTRL` bits.
pub mod ctrl {
    pub const ENABLE: u32 = 1 << 0;
    pub const HFNMIENA: u32 = 1 << 1;
    pub const PRIVDEFENA: u32 = 1 << 2;
    pub const MASK: u32 = ENABLE | HFNMIENA | PRIVDEFENA;
}

/// `MPU_TYPE` value: DREGION = 8, SEPARATE = 0.
pub const TYPE_VALUE: u32 = (REGIONS as u32) << 8;

/// `RBAR`: BASE[31:5], SH[4:3], AP[2:1], XN[0] (all retained).
const RBAR_XN: u32 = 1 << 0;
const RBAR_AP_RO: u32 = 1 << 2;
const RBAR_AP_NP: u32 = 1 << 1;
/// `RLAR`: LIMIT[31:5], AttrIndx[3:1], EN[0]; bit 4 (PXN, Armv8.1-M) is
/// RES0 on the Cortex-M33.
const RLAR_MASK: u32 = 0xFFFF_FFEF;
const RLAR_EN: u32 = 1 << 0;
const ADDR_MASK: u32 = 0xFFFF_FFE0;

/// Kind of access checked against the MPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Execute,
}

impl From<BusAccessKind> for Access {
    fn from(kind: BusAccessKind) -> Self {
        match kind {
            BusAccessKind::Read => Access::Read,
            BusAccessKind::Write => Access::Write,
        }
    }
}

/// A precompiled enabled region: inclusive `[base, limit]` and the
/// decoded permissions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Region {
    base: u32,
    limit: u32,
    read_only: bool,
    unprivileged: bool,
    /// XN bit or a Device memory attribute.
    execute_never: bool,
}

/// MPU state of one core (single bank, see the module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Mpu {
    ctrl: u32,
    rnr: u32,
    rbar: [u32; REGIONS],
    rlar: [u32; REGIONS],
    mair: [u32; 2],
    /// Enabled regions only, recompiled on every register write.
    // Cache: restore_caches recompiles it from RBAR/RLAR/CTRL.
    #[serde(skip)]
    compiled: Vec<Region>,
}

/// True when `address` is an MPU register (`0xE000_ED90..0xE000_EDC8`).
#[inline]
pub fn is_mpu_register(address: u32) -> bool {
    (MPU_BASE..MPU_END).contains(&address)
}

/// True when `address` is in the Private Peripheral Bus.
#[inline]
fn is_ppb(address: u32) -> bool {
    (0xE000_0000..0xE010_0000).contains(&address)
}

/// The ARMv8-M default memory map: data accesses everywhere, instruction
/// fetches outside the execute-never regions.
#[inline]
fn default_map_permits(address: u32, access: Access) -> bool {
    access != Access::Execute || !is_execute_never(address)
}

impl Mpu {
    /// TT reports a region only for one enabled MPU match.
    pub fn tt_region(&self, address: u32) -> Option<u8> {
        if !self.enabled() || is_ppb(address) {
            return None;
        }
        let mut found = None;
        for (i, (&rbar, &rlar)) in self.rbar.iter().zip(&self.rlar).enumerate() {
            if rlar & 1 != 0 && address >= rbar & ADDR_MASK && address <= (rlar & ADDR_MASK) | 31 {
                if found.is_some() {
                    return None;
                }
                found = Some(i as u8);
            }
        }
        found
    }

    /// Whether an instruction can be fetched at `address`.
    pub(crate) fn allows_fetch(&self, address: u32, privileged: bool) -> bool {
        if self.enabled() {
            self.permits(address, Access::Execute, privileged, false)
        } else {
            !is_execute_never(address)
        }
    }

    /// The MPU part of a TT response.
    pub fn tt(&self, address: u32, privileged: bool) -> u32 {
        let region = match self.tt_region(address) {
            Some(region) => 1 << 16 | u32::from(region),
            None => 0,
        };
        region | self.tt_permissions(address, privileged)
    }

    pub fn tt_permissions(&self, address: u32, privileged: bool) -> u32 {
        if is_ppb(address) && !privileged {
            return 0;
        }
        (u32::from(self.permits(address, Access::Read, privileged, false)) << 18)
            | (u32::from(self.permits(address, Access::Write, privileged, false)) << 19)
    }

    /// Validate selector geometry before it can index an MPU region.
    pub fn valid_saved_state(&self) -> bool {
        self.rnr < REGIONS as u32 && self.ctrl & !ctrl::MASK == 0
    }

    /// Rebuild the compiled region table from architectural registers.
    pub fn restore_caches(&mut self) {
        self.compile();
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// `MPU_CTRL.ENABLE`.
    #[inline]
    pub fn enabled(&self) -> bool {
        self.ctrl & ctrl::ENABLE != 0
    }

    /// Whether region checks apply to an access made at a negative
    /// execution priority (`negative_priority`: NMI, HardFault or
    /// FAULTMASK) or not.
    #[inline]
    pub fn effective(&self, negative_priority: bool) -> bool {
        self.enabled() && (!negative_priority || self.ctrl & ctrl::HFNMIENA != 0)
    }

    /// Read the register at `offset` from [`MPU_BASE`] (word aligned).
    pub fn read(&self, offset: u32) -> u32 {
        match offset & !3 {
            reg::TYPE => TYPE_VALUE,
            reg::CTRL => self.ctrl,
            reg::RNR => self.rnr,
            o @ (reg::RBAR | reg::RBAR_A1 | reg::RBAR_A2 | reg::RBAR_A3) => {
                self.rbar[self.alias_region(o)]
            }
            o @ (reg::RLAR | reg::RLAR_A1 | reg::RLAR_A2 | reg::RLAR_A3) => {
                self.rlar[self.alias_region(o)]
            }
            reg::MAIR0 => self.mair[0],
            reg::MAIR1 => self.mair[1],
            _ => 0,
        }
    }

    /// Write the register at `offset` from [`MPU_BASE`] (word aligned).
    /// `MPU_TYPE` and reserved offsets ignore writes.
    pub fn write(&mut self, offset: u32, value: u32) {
        match offset & !3 {
            reg::CTRL => self.ctrl = value & ctrl::MASK,
            // RNR values >= DREGION are UNPREDICTABLE; keep the
            // implemented bits.
            reg::RNR => self.rnr = value & (REGIONS as u32 - 1),
            o @ (reg::RBAR | reg::RBAR_A1 | reg::RBAR_A2 | reg::RBAR_A3) => {
                let r = self.alias_region(o);
                self.rbar[r] = value;
            }
            o @ (reg::RLAR | reg::RLAR_A1 | reg::RLAR_A2 | reg::RLAR_A3) => {
                let r = self.alias_region(o);
                self.rlar[r] = value & RLAR_MASK;
            }
            reg::MAIR0 => self.mair[0] = value,
            reg::MAIR1 => self.mair[1] = value,
            _ => return,
        }
        self.compile();
    }

    /// Region selected by `RBAR` / `RLAR` (`RNR`) or alias `n`
    /// (`(RNR & !3) | n`).
    fn alias_region(&self, offset: u32) -> usize {
        let n = match offset {
            reg::RBAR | reg::RLAR => return self.rnr as usize,
            reg::RBAR_A1 | reg::RLAR_A1 => 1,
            reg::RBAR_A2 | reg::RLAR_A2 => 2,
            _ => 3,
        };
        (((self.rnr & !3) | n) as usize) & (REGIONS - 1)
    }

    /// MAIR attribute byte for `RLAR.AttrIndx`.
    fn attr(&self, rlar: u32) -> u8 {
        let index = (rlar >> 1) & 7;
        (self.mair[(index / 4) as usize] >> ((index % 4) * 8)) as u8
    }

    fn compile(&mut self) {
        self.compiled.clear();
        for r in 0..REGIONS {
            let (rbar, rlar) = (self.rbar[r], self.rlar[r]);
            if rlar & RLAR_EN == 0 {
                continue;
            }
            let device = self.attr(rlar) & 0xF0 == 0;
            self.compiled.push(Region {
                base: rbar & ADDR_MASK,
                limit: rlar | !ADDR_MASK,
                read_only: rbar & RBAR_AP_RO != 0,
                unprivileged: rbar & RBAR_AP_NP != 0,
                execute_never: rbar & RBAR_XN != 0 || device,
            });
        }
    }

    fn execute_window(
        &self,
        mut window: FetchWindow,
        pc: u32,
        privileged: bool,
        negative: bool,
    ) -> FetchWindow {
        if !self.permits(pc, Access::Execute, privileged, negative) {
            return FetchWindow::EMPTY;
        }
        if self.effective(negative) {
            let mut end = window.lo + window.len;
            for r in &self.compiled {
                for cut in [Some(r.base), r.limit.checked_add(1)].into_iter().flatten() {
                    if cut <= pc {
                        window.lo = window.lo.max(cut);
                    } else {
                        end = end.min(cut);
                    }
                }
            }
            window.len = end - window.lo;
        }
        window
    }

    /// Whether a byte access of kind `access` at `address`, made with
    /// `privileged` at an execution priority that is negative or not, is
    /// allowed (see the module docs for the rules).
    pub fn permits(
        &self,
        address: u32,
        access: Access,
        privileged: bool,
        negative_priority: bool,
    ) -> bool {
        if address >= 0xE000_0000 {
            // System space: always execute-never; the PPB never uses MPU
            // regions.
            if access == Access::Execute {
                return false;
            }
            if is_ppb(address) {
                return true;
            }
        }
        if !self.effective(negative_priority) {
            return default_map_permits(address, access);
        }
        let mut hits = 0u8;
        let mut allowed = false;
        for region in self.compiled.iter().rev() {
            if region.base <= address && address <= region.limit {
                hits += 1;
                let readable = privileged || region.unprivileged;
                allowed = match access {
                    Access::Read => readable,
                    Access::Write => readable && !region.read_only,
                    Access::Execute => readable && !region.execute_never,
                };
            }
        }
        match hits {
            1 => allowed,
            0 => {
                privileged
                    && self.ctrl & ctrl::PRIVDEFENA != 0
                    && default_map_permits(address, access)
            }
            _ => false, // overlapping regions: always a fault
        }
    }

    /// [`Self::permits`] for an access of `bytes` bytes: its first and last
    /// byte (regions are 32-byte granular, so an access of at most 4 bytes
    /// spans at most two). The first denied byte is reported (for a denied
    /// second granule, its first byte — the address the ARMv8-M byte-wise
    /// MemU split faults on).
    pub fn check(
        &self,
        address: u32,
        bytes: u32,
        access: Access,
        privileged: bool,
        negative_priority: bool,
    ) -> Result<(), BusError> {
        if !self.permits(address, access, privileged, negative_priority) {
            return Err(BusError::AccessViolation { address });
        }
        let last = address.wrapping_add(bytes - 1);
        if !self.permits(last, access, privileged, negative_priority) {
            // `address` was allowed, so the first denied byte is the start
            // of `last`'s 32-byte granule (or `last` on a wrap-around).
            let granule = last & !0x1F;
            let first = if granule > address { granule } else { last };
            return Err(BusError::AccessViolation { address: first });
        }
        Ok(())
    }
}

/// Which accesses rules outside the MPU can refuse:
/// [`BusAccessor::check_security`] and [`BusAccessor::check_fabric`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restriction {
    None,
    /// Only those above the memories. Ordinary unprivileged code.
    Peripherals,
    All,
}

/// Start of the peripherals in the address map.
const PERIPHERALS: u32 = 0x4000_0000;

/// Core-local MPU state. The dual-core quiet loop keeps one per core for
/// the whole window, so selecting a core needs no per-tick rebinding.
pub struct MpuPolicy<'m> {
    mpu: &'m mut Mpu,
    /// Privilege of the context the accesses are made for.
    privileged: bool,
    /// The execution priority is negative (NMI / HardFault / FAULTMASK),
    /// so the MPU is off unless `CTRL.HFNMIENA = 1`.
    negative_priority: bool,
    mode: CpuAccessMode,
    restriction: Restriction,
    /// Whether any access can be refused, for the fast path (refreshed when
    /// the MPU registers or `mode` change).
    enabled: bool,
    regs_written: bool,
}

impl<'m> MpuPolicy<'m> {
    pub fn new(
        mpu: &'m mut Mpu,
        privileged: bool,
        negative_priority: bool,
        restriction: Restriction,
    ) -> Self {
        let enabled = restriction != Restriction::None || mpu.enabled();
        Self {
            mpu,
            restriction,
            privileged,
            negative_priority,
            mode: CpuAccessMode::Current,
            enabled,
            regs_written: false,
        }
    }
}

/// Where a checked bus finds the policy of the core named by `Ctx`: inline
/// for a single-core bus (`Ctx = ()`), or a per-core array indexed by the
/// const core of `CoreCtx` in the dual-core quiet loop.
pub trait MpuPolicyStorage<'m, Ctx> {
    fn policy(&self, ctx: &Ctx) -> &MpuPolicy<'m>;
    fn policy_mut(&mut self, ctx: &Ctx) -> &mut MpuPolicy<'m>;
    fn set_mode_all(&mut self, mode: CpuAccessMode) -> CpuAccessMode;
}

impl<'m> MpuPolicyStorage<'m, ()> for MpuPolicy<'m> {
    fn policy(&self, _: &()) -> &MpuPolicy<'m> {
        self
    }
    fn policy_mut(&mut self, _: &()) -> &mut MpuPolicy<'m> {
        self
    }
    fn set_mode_all(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        self.set_mode(mode)
    }
}

impl<'m, const CORE: usize> MpuPolicyStorage<'m, crate::system::CoreCtx<CORE>>
    for [MpuPolicy<'m>; 2]
{
    fn policy(&self, _: &crate::system::CoreCtx<CORE>) -> &MpuPolicy<'m> {
        &self[CORE]
    }
    fn policy_mut(&mut self, _: &crate::system::CoreCtx<CORE>) -> &mut MpuPolicy<'m> {
        &mut self[CORE]
    }
    fn set_mode_all(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        // Access-mode overrides are restored within one instruction.
        let previous = self[0].mode;
        debug_assert_eq!(self[1].mode, previous);
        self[0].set_mode(mode);
        self[1].set_mode(mode);
        previous
    }
}

/// CPU-side access-policy decorator: applies the selected MPU policy to
/// each access through `inner`.
pub struct MpuCheckedBus<'m, B, P = MpuPolicy<'m>> {
    inner: B,
    policy: P,
    marker: std::marker::PhantomData<&'m mut Mpu>,
}

impl<'m, Ctx, B: WindowFetch<Ctx>, P: MpuPolicyStorage<'m, Ctx>> WindowFetch<Ctx>
    for MpuCheckedBus<'m, B, P>
{
    #[cold]
    #[inline(never)]
    fn fetch_window(&self, ctx: &Ctx, pc: u32) -> FetchWindow {
        let mut w = self.inner.fetch_window(ctx, pc);
        let policy = self.policy.policy(ctx);
        if policy.restriction == Restriction::All {
            return FetchWindow::EMPTY;
        }
        if w.contains(pc) && policy.enabled {
            w = policy
                .mpu
                .execute_window(w, pc, policy.privileged, policy.negative_priority);
        }
        #[cfg(debug_assertions)]
        if w.len != 0 {
            for addr in [w.lo, w.lo + w.len - 1] {
                debug_assert!(policy.mpu.permits(
                    addr,
                    Access::Execute,
                    policy.privileged,
                    policy.negative_priority
                ));
            }
        }
        w
    }

    #[inline(always)]
    fn fetch_memory(
        &self,
        memory: crate::cpu::fetch_window::Memory,
    ) -> &mimop_rp_common::memory::FlatMemory {
        self.inner.fetch_memory(memory)
    }

    #[cfg(test)]
    fn window_read16(&self, w: &FetchWindow, addr: u32) -> u16 {
        self.inner.window_read16(w, addr)
    }
}

impl<'m, B> MpuCheckedBus<'m, B> {
    /// A bus that applies only the MPU.
    pub fn new(inner: B, mpu: &'m mut Mpu, privileged: bool, negative_priority: bool) -> Self {
        Self::from_policies(
            inner,
            MpuPolicy::new(mpu, privileged, negative_priority, Restriction::None),
        )
    }

    pub fn mpu(&self) -> &Mpu {
        self.policy.mpu
    }
    pub fn regs_written(&self) -> bool {
        self.policy.regs_written
    }
    pub fn debug_assert_policy(&self, privileged: bool, negative_priority: bool) {
        debug_assert_eq!(self.policy.privileged, privileged);
        debug_assert_eq!(self.policy.negative_priority, negative_priority);
        debug_assert_eq!(self.policy.enabled, self.policy.can_refuse());
        debug_assert_eq!(self.policy.mode, CpuAccessMode::Current);
    }
}

impl<'m, B, P> MpuCheckedBus<'m, B, P> {
    pub fn from_policies(inner: B, policy: P) -> Self {
        Self {
            inner,
            policy,
            marker: std::marker::PhantomData,
        }
    }
    pub fn inner_mut(&mut self) -> &mut B {
        &mut self.inner
    }
    pub fn inner(&self) -> &B {
        &self.inner
    }
    pub fn into_inner(self) -> B {
        self.inner
    }
    pub(crate) fn can_forward_words<Ctx>(&self, ctx: &Ctx, addr: u32, count: u32) -> bool
    where
        P: MpuPolicyStorage<'m, Ctx>,
    {
        self.policy.policy(ctx).can_forward_words(addr, count)
    }
    pub fn mpu_for<Ctx>(&self, ctx: &Ctx) -> &Mpu
    where
        P: MpuPolicyStorage<'m, Ctx>,
    {
        self.policy.policy(ctx).mpu
    }
    pub fn regs_written_for<Ctx>(&self, ctx: &Ctx) -> bool
    where
        P: MpuPolicyStorage<'m, Ctx>,
    {
        self.policy.policy(ctx).regs_written
    }
    pub fn debug_assert_policy_for<Ctx>(&self, ctx: &Ctx, privileged: bool, negative_priority: bool)
    where
        P: MpuPolicyStorage<'m, Ctx>,
    {
        let p = self.policy.policy(ctx);
        debug_assert_eq!(p.privileged, privileged);
        debug_assert_eq!(p.negative_priority, negative_priority);
        debug_assert_eq!(p.enabled, p.can_refuse());
        debug_assert_eq!(p.mode, CpuAccessMode::Current);
    }
}

impl MpuPolicy<'_> {
    fn can_refuse(&self) -> bool {
        self.restriction() != Restriction::None || self.mpu.enabled()
    }

    fn set_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        let previous = std::mem::replace(&mut self.mode, mode);
        self.enabled = self.can_refuse();
        previous
    }

    /// The rules for the next data access. An unprivileged access of
    /// privileged code (LDRT) has fewer rights than `restriction` assumes.
    #[inline(always)]
    fn restriction(&self) -> Restriction {
        match self.mode {
            CpuAccessMode::VectorTable => Restriction::None,
            CpuAccessMode::Unprivileged => Restriction::All,
            _ => self.restriction,
        }
    }

    /// Privilege the next data access is checked with.
    #[inline]
    fn access_privileged(&self) -> bool {
        match self.mode {
            CpuAccessMode::Current => self.privileged,
            CpuAccessMode::Unprivileged => false,
            CpuAccessMode::LazyFp { privileged, .. } => privileged,
            CpuAccessMode::VectorTable => true,
        }
    }

    /// Whether the next data access is made at a negative execution
    /// priority (a lazy FP save uses the one recorded in FPCCR.HFRDY).
    #[inline]
    fn access_negative_priority(&self) -> bool {
        match self.mode {
            CpuAccessMode::LazyFp {
                negative_priority, ..
            } => negative_priority,
            _ => self.negative_priority,
        }
    }

    fn can_forward_words(&self, addr: u32, count: u32) -> bool {
        let end = u64::from(addr) + 4 * u64::from(count);
        let memory_only = end <= u64::from(PERIPHERALS)
            && self.restriction() == Restriction::Peripherals
            && !self.mpu.enabled();
        (!self.enabled || memory_only || self.mode == CpuAccessMode::VectorTable)
            && (end <= u64::from(MPU_BASE) || (addr >= MPU_END && end <= 1u64 << 32))
    }

    /// MPU check of a data access (MPU registers excluded).
    #[inline(always)]
    fn check_data(&self, address: u32, bytes: u32, access: Access) -> Result<(), BusError> {
        if !self.mpu.enabled() || self.mode == CpuAccessMode::VectorTable {
            // Default memory map: every data access is allowed.
            return Ok(());
        }
        self.mpu.check(
            address,
            bytes,
            access,
            self.access_privileged(),
            self.access_negative_priority(),
        )
    }

    /// MPU-register access check: a misaligned halfword / word access is
    /// UsageFault UNALIGNED (PPB is Device memory), an unprivileged one a
    /// precise BusFault.
    #[inline]
    fn check_register(&self, address: u32, width: AccessWidth) -> Result<(), BusError> {
        if !address.is_multiple_of(width_bytes(width)) {
            return Err(BusError::Alignment { address, width });
        }
        if self.access_privileged() {
            Ok(())
        } else {
            Err(BusError::PrivilegeViolation { address })
        }
    }

    fn register_read(&self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        self.check_register(address, width)?;
        Ok(self.mpu.read(address - MPU_BASE) >> ((address & 3) * 8))
    }

    /// Register write of `bytes` bytes (sub-word writes merge into the
    /// word, as on a 32-bit PPB register).
    fn register_write(&mut self, address: u32, value: u32, bytes: u32) -> Result<(), BusError> {
        let width = match bytes {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        self.check_register(address, width)?;
        let offset = address - MPU_BASE;
        let word = if bytes == 4 {
            value
        } else {
            let shift = (address & 3) * 8;
            let mask = (u32::MAX >> (32 - 8 * bytes)) << shift;
            (self.mpu.read(offset) & !mask) | ((value << shift) & mask)
        };
        self.mpu.write(offset & !3, word);
        self.regs_written = true;
        self.enabled = self.can_refuse();
        Ok(())
    }
}

impl<'m, B, P> MpuCheckedBus<'m, B, P> {
    /// Whether a data access would pass every rule.
    pub(crate) fn allows<Ctx>(&self, ctx: &Ctx, address: u32, bytes: u32, access: Access) -> bool
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        self.check_access(ctx, address, bytes, access).is_ok()
    }

    /// Every rule for a data access, in the order of the architecture:
    /// security attribution, MPU, bus fabric.
    #[inline(always)]
    fn check_access<Ctx>(
        &self,
        ctx: &Ctx,
        address: u32,
        bytes: u32,
        access: Access,
    ) -> Result<(), BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        let policy = self.policy.policy(ctx);
        match policy.restriction() {
            Restriction::None => return policy.check_data(address, bytes, access),
            Restriction::Peripherals if address < PERIPHERALS => {
                return policy.check_data(address, bytes, access);
            }
            _ => {}
        }
        self.inner.check_security(ctx, address, bytes, false)?;
        policy.check_data(address, bytes, access)?;
        self.inner.check_fabric(
            ctx,
            address,
            policy.access_privileged(),
            access == Access::Write,
        )
    }

    /// Every rule for an instruction fetch.
    #[inline(always)]
    fn check_fetch<Ctx>(&self, ctx: &Ctx, address: u32) -> Result<(), BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        let policy = self.policy.policy(ctx);
        let restricted = policy.restriction == Restriction::All;
        if restricted && !self.inner.check_security(ctx, address, 2, true)? {
            return Ok(());
        }
        let allowed = if policy.mpu.enabled() {
            policy.mpu.permits(
                address,
                Access::Execute,
                policy.privileged,
                policy.negative_priority,
            )
        } else {
            !is_execute_never(address)
        };
        if !allowed {
            return Err(BusError::AccessViolation { address });
        }
        if restricted {
            self.inner
                .check_fabric(ctx, address, policy.privileged, false)?;
        }
        Ok(())
    }

    /// Policy check that keeps the inner bus's alignment fault first: a
    /// strict access to a misaligned address is UsageFault UNALIGNED
    /// before any permission check (MemA alignment precedes the MPU).
    fn check_data_aligned<Ctx>(
        &self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        access: Access,
    ) -> Result<(), BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        if !self.policy.policy(ctx).enabled {
            return Ok(());
        }
        let bytes = width_bytes(width);
        if !address.is_multiple_of(bytes) {
            let kind = if access == Access::Write {
                BusAccessKind::Write
            } else {
                BusAccessKind::Read
            };
            if let Err(e @ BusError::Alignment { .. }) = self.inner.probe(ctx, address, width, kind)
            {
                return Err(e);
            }
        }
        self.check_access(ctx, address, bytes, access)
    }
}

/// Slow paths of the data accesses (MPU enabled, or an MPU register),
/// kept out of line so the MPU-off fast path stays a pass-through.
impl<'m, B, P> MpuCheckedBus<'m, B, P> {
    #[inline(never)]
    fn probe_words_slow<Ctx>(
        &self,
        ctx: &Ctx,
        addr: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        for i in 0..count {
            self.probe(
                ctx,
                addr.wrapping_add(i.wrapping_mul(4)),
                AccessWidth::Word,
                kind,
            )?;
        }
        Ok(())
    }

    #[inline(never)]
    fn read8_slow<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        if is_mpu_register(address) {
            return self
                .policy
                .policy(ctx)
                .register_read(address, AccessWidth::Byte)
                .map(|v| v as u8);
        }
        self.check_access(ctx, address, 1, Access::Read)?;
        self.inner.read8(ctx, address)
    }

    #[inline(never)]
    fn read16_slow<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        if is_mpu_register(address) {
            return self
                .policy
                .policy(ctx)
                .register_read(address, AccessWidth::HalfWord)
                .map(|v| v as u16);
        }
        self.check_data_aligned(ctx, address, AccessWidth::HalfWord, Access::Read)?;
        self.inner.read16(ctx, address)
    }

    #[inline(never)]
    fn read32_slow<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        if is_mpu_register(address) {
            return self
                .policy
                .policy(ctx)
                .register_read(address, AccessWidth::Word);
        }
        self.check_data_aligned(ctx, address, AccessWidth::Word, Access::Read)?;
        self.inner.read32(ctx, address)
    }

    #[inline(never)]
    fn write8_slow<Ctx>(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        if is_mpu_register(address) {
            return self
                .policy
                .policy_mut(ctx)
                .register_write(address, value as u32, 1);
        }
        self.check_access(ctx, address, 1, Access::Write)?;
        self.inner.write8(ctx, address, value)
    }

    #[inline(never)]
    fn write16_slow<Ctx>(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        if is_mpu_register(address) {
            return self
                .policy
                .policy_mut(ctx)
                .register_write(address, value as u32, 2);
        }
        self.check_data_aligned(ctx, address, AccessWidth::HalfWord, Access::Write)?;
        self.inner.write16(ctx, address, value)
    }

    #[inline(never)]
    fn write32_slow<Ctx>(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError>
    where
        B: BusAccessor<Ctx>,
        P: MpuPolicyStorage<'m, Ctx>,
    {
        if is_mpu_register(address) {
            return self
                .policy
                .policy_mut(ctx)
                .register_write(address, value, 4);
        }
        self.check_data_aligned(ctx, address, AccessWidth::Word, Access::Write)?;
        self.inner.write32(ctx, address, value)
    }

    /// True unless the access can go straight to the inner bus: the MPU
    /// is off (every data access is allowed by the default map) and the
    /// address is not an MPU register.
    #[inline(always)]
    fn slow_path<Ctx>(&self, ctx: &Ctx, address: u32) -> bool
    where
        P: MpuPolicyStorage<'m, Ctx>,
    {
        self.policy.policy(ctx).enabled || is_mpu_register(address)
    }
}

impl<'m, Ctx, B: BusAccessor<Ctx>, P: MpuPolicyStorage<'m, Ctx>> BusAccessor<Ctx>
    for MpuCheckedBus<'m, B, P>
{
    fn tt_attribution(
        &self,
        ctx: &Ctx,
        address: u32,
        alt: bool,
        unpriv: bool,
        privileged: bool,
    ) -> Option<u32> {
        let mut response = self
            .inner
            .tt_attribution(ctx, address, alt, unpriv, privileged)?;
        // The inner bus answers for the MPU of the other state (TTA, TTAT).
        if !alt && privileged {
            response |= self.policy.policy(ctx).mpu.tt(address, !unpriv);
        }
        // NSR and NSRW: R and RW of an address that is not Secure.
        if response & (1 << 22) == 0 && !self.inner.is_non_secure(ctx) {
            response |= (response & (3 << 18)) << 2;
        }
        Some(response)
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
    fn coprocessor_tick(&self) -> Option<u64> {
        self.inner.coprocessor_tick()
    }
    fn core_id(&self, ctx: &Ctx) -> Option<usize> {
        self.inner.core_id(ctx)
    }
    #[inline(always)]
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        if self.slow_path(ctx, address) {
            return self.read8_slow(ctx, address);
        }
        self.inner.read8(ctx, address)
    }

    #[inline(always)]
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        if self.slow_path(ctx, address) {
            return self.read16_slow(ctx, address);
        }
        self.inner.read16(ctx, address)
    }

    #[inline(always)]
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        if self.slow_path(ctx, address) {
            return self.read32_slow(ctx, address);
        }
        self.inner.read32(ctx, address)
    }

    #[inline(always)]
    fn activate_lazy_fp(
        &mut self,
        ctx: &Ctx,
        address: u32,
        owner: mimop::bus::LazyFpOwner,
    ) -> Result<(), BusError> {
        self.inner.activate_lazy_fp(ctx, address, owner)
    }
    #[inline(always)]
    fn read_sysreg32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        // PPB data reads bypass MPU regions even with the MPU enabled and
        // under an overridden (lazy FP) access mode. Preserve the ordinary
        // path for all other addresses and for future MPU register changes.
        if matches!(
            address,
            0xE000_ED14
                | 0xE000_ED88
                | 0xE000_ED8C
                | 0xE000_EF34
                | 0xE000_EF38
                | 0xE000_EF3C
                | 0xE002_EF34
        ) {
            debug_assert!(!is_mpu_register(address));
            debug_assert!(
                self.policy
                    .policy(ctx)
                    .check_data(address, 4, Access::Read)
                    .is_ok()
            );
            self.inner.read_sysreg32(ctx, address)
        } else {
            self.read32(ctx, address)
        }
    }

    #[inline(always)]
    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        if self.slow_path(ctx, address) {
            return self.write8_slow(ctx, address, value);
        }
        self.inner.write8(ctx, address, value)
    }

    #[inline(always)]
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        if self.slow_path(ctx, address) {
            return self.write16_slow(ctx, address, value);
        }
        self.inner.write16(ctx, address, value)
    }

    #[inline(always)]
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        if self.slow_path(ctx, address) {
            return self.write32_slow(ctx, address, value);
        }
        self.inner.write32(ctx, address, value)
    }

    fn probe(
        &self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if is_mpu_register(address) {
            return self.policy.policy(ctx).check_register(address, width);
        }
        let inner = self.inner.probe(ctx, address, width, kind);
        if let Err(e @ BusError::Alignment { .. }) = inner {
            return Err(e);
        }
        self.check_access(ctx, address, width_bytes(width), kind.into())?;
        inner
    }

    fn read_words_fast(&mut self, ctx: &Ctx, addr: u32, out: &mut [u32]) -> bool {
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&out.len()));
        self.policy
            .policy(ctx)
            .can_forward_words(addr, out.len() as u32)
            && self.inner.read_words_fast(ctx, addr, out)
    }

    fn write_words_fast(&mut self, ctx: &Ctx, addr: u32, words: &[u32]) -> bool {
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&words.len()));
        self.policy
            .policy(ctx)
            .can_forward_words(addr, words.len() as u32)
            && self.inner.write_words_fast(ctx, addr, words)
    }

    #[inline(always)]
    fn probe_words(
        &self,
        ctx: &Ctx,
        addr: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if self.policy.policy(ctx).can_forward_words(addr, count) {
            return self.inner.probe_words(ctx, addr, count, kind);
        }
        self.probe_words_slow(ctx, addr, count, kind)
    }

    /// Instruction fetch: always checked (the default memory map's
    /// execute-never regions apply with the MPU off), with the executing
    /// context's privilege.
    #[inline(always)]
    fn fetch16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        self.check_fetch(ctx, address)?;
        // The inner bus's fetch: the same value and errors as `read16`
        // (`SystemBus` inlines its side-effect-free memory case there).
        self.inner.fetch16(ctx, address)
    }

    #[inline(always)]
    fn fetch16_fast(&self, ctx: &Ctx, address: u32) -> Option<u16> {
        // The inner shortcut has no side effects, so checking permission
        // after its read does not expose a denied access to the bus.
        let value = self.inner.fetch16_fast(ctx, address)?;
        if self.policy.policy(ctx).enabled && self.check_fetch(ctx, address).is_err() {
            return None;
        }
        Some(value)
    }

    #[inline]
    fn has_access_policy(&self) -> bool {
        true
    }

    #[inline]
    fn set_access_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        self.policy.set_mode_all(mode)
    }

    /// Checked before the inner bus records the reservation, so a denied
    /// LDREX leaves the global monitor untouched.
    fn read_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        if is_mpu_register(address) {
            self.policy.policy(ctx).check_register(address, width)?;
        } else {
            self.check_data_aligned(ctx, address, width, Access::Read)?;
        }
        self.inner.read_exclusive(ctx, address, width)
    }

    /// Checked before the global monitor decides, so a denied STREX
    /// neither clears nor consumes any reservation.
    fn write_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<bool, BusError> {
        if is_mpu_register(address) {
            self.policy.policy(ctx).check_register(address, width)?;
        } else {
            self.check_data_aligned(ctx, address, width, Access::Write)?;
        }
        self.inner.write_exclusive(ctx, address, width, value)
    }
}

impl mimop::state::RestoreState for Mpu {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("Mpu state".into()))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::bus::MockBus;
    use proptest::prelude::*;

    /// MAIR0 attr 0 = Normal memory (0x44: outer/inner non-cacheable),
    /// attr 1 = Device-nGnRE (0x04).
    const MAIR0_NORMAL_DEVICE: u32 = 0x0000_0444;

    fn rbar(base: u32, ap: u32, xn: bool) -> u32 {
        base | (ap << 1) | xn as u32
    }

    fn rlar(limit: u32, attr: u32) -> u32 {
        (limit & ADDR_MASK) | (attr << 1) | RLAR_EN
    }

    /// Program region `n` through RNR + RBAR / RLAR.
    fn set_region(mpu: &mut Mpu, n: u32, rbar: u32, rlar: u32) {
        mpu.write(reg::RNR, n);
        mpu.write(reg::RBAR, rbar);
        mpu.write(reg::RLAR, rlar);
    }

    fn enabled_mpu(ctrl_bits: u32) -> Mpu {
        let mut mpu = Mpu::new();
        mpu.write(reg::MAIR0, MAIR0_NORMAL_DEVICE);
        mpu.write(reg::CTRL, ctrl::ENABLE | ctrl_bits);
        mpu
    }

    #[test]
    fn fast_words_exclude_mpu_registers_and_wraparound() {
        let mut mpu = Mpu::new();
        let policy = MpuPolicy::new(&mut mpu, true, false, Restriction::None);
        assert!(policy.can_forward_words(MPU_BASE - 8, 2));
        assert!(!policy.can_forward_words(MPU_BASE - 4, 2));
        assert!(!policy.can_forward_words(MPU_END - 4, 2));
        assert!(policy.can_forward_words(MPU_END, 2));
        assert!(!policy.can_forward_words(u32::MAX - 3, 2));
    }

    #[test]
    fn fast_words_leave_guard_fault_to_preflight() {
        let mut mpu = guarded_mpu();
        let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, false, false);
        let addr = RAM + 0xfc;
        let mut out = [7; 2];
        assert!(!bus.read_words_fast(&(), addr, &mut out));
        assert_eq!(out, [7; 2]);
        assert!(!bus.write_words_fast(&(), addr, &[1, 2]));
        for kind in [BusAccessKind::Read, BusAccessKind::Write] {
            assert_eq!(
                bus.probe_words(&(), addr, 2, kind),
                Err(BusError::AccessViolation {
                    address: RAM + 0x100
                })
            );
        }
        assert!(bus.inner().access_log().is_empty());
    }

    #[test]
    fn probe_words_matches_individual_probes() {
        for enabled in [false, true] {
            for mode in [CpuAccessMode::Current, CpuAccessMode::VectorTable] {
                let mut mpu = if enabled { guarded_mpu() } else { Mpu::new() };
                let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, true, false);
                BusAccessor::<()>::set_access_mode(&mut bus, mode);
                let edges = [
                    RAM,
                    RAM + 0x100,
                    RAM + 0x200,
                    RAM + 0x1000,
                    MPU_BASE,
                    MPU_END,
                    0,
                    u32::MAX,
                ];
                let mut seed = 0x31415926u32;
                for edge in edges {
                    for count in 1..=17 {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        let near = edge.wrapping_add(seed % 96).wrapping_sub(68);
                        for addr in [edge, edge.wrapping_sub(4), near, near & !3] {
                            for kind in [BusAccessKind::Read, BusAccessKind::Write] {
                                let expected = (0..count).try_for_each(|i| {
                                    bus.probe(
                                        &(),
                                        addr.wrapping_add(4 * i),
                                        AccessWidth::Word,
                                        kind,
                                    )
                                });
                                assert_eq!(
                                    bus.probe_words(&(), addr, count, kind),
                                    expected,
                                    "{addr:#x} {count} {kind:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn execute_window_tracks_compiled_boundaries() {
        let mut seed = 0x5639a2u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let base = 0x2000_0000;
        let memory = FetchWindow {
            lo: base,
            len: 512,
            memory: crate::cpu::fetch_window::Memory::Sram,
        };
        for count in 0..=8 {
            for control in 0..8 {
                let mut mpu = Mpu::new();
                mpu.write(reg::MAIR0, 0x44);
                for i in 0..count {
                    let start = next() % 16;
                    let end = start + next() % (16 - start);
                    mpu.write(reg::RNR, i);
                    mpu.write(reg::RBAR, (base + 32 * start) | (next() & 7));
                    let limit = if next() % 8 == 0 {
                        0xffff_ffe0
                    } else {
                        base + 32 * end
                    };
                    mpu.write(reg::RLAR, limit | (next() & 2) | 1);
                }
                mpu.write(reg::CTRL, control);
                for privileged in [false, true] {
                    for negative in [false, true] {
                        for _ in 0..16 {
                            let pc = base + (next() & 510);
                            let window = mpu.execute_window(memory, pc, privileged, negative);
                            let permits = |a| mpu.permits(a, Access::Execute, privileged, negative);
                            assert_eq!(window.contains(pc), permits(pc));
                            for a in (base - 2..=base + 512).step_by(2) {
                                let same_matches = !mpu.effective(negative)
                                    || mpu.compiled.iter().all(|r| {
                                        (a < r.base) == (pc < r.base)
                                            && (a <= r.limit) == (pc <= r.limit)
                                    });
                                assert_eq!(
                                    window.contains(a),
                                    memory.contains(a) && same_matches && permits(pc)
                                );
                                if window.contains(a) {
                                    assert!(permits(a) && permits(a + 1));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reset_values_and_type() {
        let mpu = Mpu::new();
        assert_eq!(
            mpu.read(reg::TYPE),
            0x0000_0800,
            "DREGION = 8, SEPARATE = 0"
        );
        for o in [reg::CTRL, reg::RNR, reg::RBAR, reg::RLAR, reg::MAIR0] {
            assert_eq!(mpu.read(o), 0, "offset {o:#x}");
        }
        assert!(!mpu.enabled());
    }

    #[test]
    fn type_is_read_only_and_reserved_offsets_are_raz_wi() {
        let mut mpu = Mpu::new();
        mpu.write(reg::TYPE, 0xFFFF_FFFF);
        mpu.write(0x2C, 0xFFFF_FFFF);
        assert_eq!(mpu.read(reg::TYPE), TYPE_VALUE);
        assert_eq!(mpu.read(0x2C), 0);
    }

    #[test]
    fn ctrl_keeps_only_its_three_bits() {
        let mut mpu = Mpu::new();
        mpu.write(reg::CTRL, 0xFFFF_FFFF);
        assert_eq!(mpu.read(reg::CTRL), 0b111);
    }

    #[test]
    fn rnr_selects_the_region_behind_rbar_and_rlar() {
        let mut mpu = Mpu::new();
        for n in 0..8u32 {
            set_region(
                &mut mpu,
                n,
                0x2000_0000 + n * 0x100,
                0x2000_00E0 + n * 0x100,
            );
        }
        for n in 0..8u32 {
            mpu.write(reg::RNR, n);
            assert_eq!(mpu.read(reg::RBAR), 0x2000_0000 + n * 0x100);
            assert_eq!(mpu.read(reg::RLAR), 0x2000_00E0 + n * 0x100);
        }
        mpu.write(reg::RNR, 0xFF);
        assert_eq!(mpu.read(reg::RNR), 7, "only 3 bits implemented");
    }

    #[test]
    fn rlar_pxn_bit_is_res0() {
        let mut mpu = Mpu::new();
        mpu.write(reg::RLAR, 0xFFFF_FFFF);
        assert_eq!(mpu.read(reg::RLAR), 0xFFFF_FFEF);
    }

    #[test]
    fn alias_registers_select_rnr_group_plus_n() {
        let mut mpu = Mpu::new();
        mpu.write(reg::RNR, 5); // group 4..7
        mpu.write(reg::RBAR, 0x1000_0000); // region 5
        mpu.write(reg::RBAR_A1, 0x1000_0100); // region 5
        mpu.write(reg::RBAR_A2, 0x1000_0200); // region 6
        mpu.write(reg::RBAR_A3, 0x1000_0300); // region 7
        mpu.write(reg::RLAR_A3, 0x1000_03E1);
        for (n, v) in [(4, 0), (5, 0x1000_0100), (6, 0x1000_0200), (7, 0x1000_0300)] {
            mpu.write(reg::RNR, n);
            assert_eq!(mpu.read(reg::RBAR), v, "region {n}");
        }
        assert_eq!(mpu.read(reg::RLAR), 0x1000_03E1, "region 7 via RLAR_A3");
        mpu.write(reg::RNR, 0);
        assert_eq!(
            mpu.read(reg::RBAR_A2),
            0,
            "group 0 region 2 (never written)"
        );
    }

    #[test]
    fn mair_is_retained() {
        let mut mpu = Mpu::new();
        mpu.write(reg::MAIR0, 0x1234_5678);
        mpu.write(reg::MAIR1, 0x9ABC_DEF0);
        assert_eq!(mpu.read(reg::MAIR0), 0x1234_5678);
        assert_eq!(mpu.read(reg::MAIR1), 0x9ABC_DEF0);
    }

    #[test]
    fn disabled_mpu_is_the_default_map() {
        let mut mpu = Mpu::new();
        set_region(
            &mut mpu,
            0,
            rbar(0x2000_0000, 0b10, true),
            rlar(0x2000_FFFF, 0),
        );
        for privileged in [true, false] {
            assert!(mpu.permits(0x2000_0000, Access::Write, privileged, false));
            assert!(mpu.permits(0x2000_0000, Access::Execute, privileged, false));
            assert!(!mpu.permits(0x4000_0000, Access::Execute, privileged, false));
            assert!(mpu.permits(0x4000_0000, Access::Write, privileged, false));
        }
    }

    /// The full AP x privilege x access matrix of a hit region (XN = 0).
    #[test]
    fn ap_permission_matrix() {
        // (AP, privileged) -> (read, write)
        let table = [
            (0b00, true, (true, true)),
            (0b00, false, (false, false)),
            (0b01, true, (true, true)),
            (0b01, false, (true, true)),
            (0b10, true, (true, false)),
            (0b10, false, (false, false)),
            (0b11, true, (true, false)),
            (0b11, false, (true, false)),
        ];
        for (ap, privileged, (read, write)) in table {
            let mut mpu = enabled_mpu(0);
            set_region(
                &mut mpu,
                3,
                rbar(0x2000_0000, ap, false),
                rlar(0x2000_0FFF, 0),
            );
            let p = |a| mpu.permits(0x2000_0800, a, privileged, false);
            assert_eq!(p(Access::Read), read, "AP={ap:#b} priv={privileged} read");
            assert_eq!(
                p(Access::Write),
                write,
                "AP={ap:#b} priv={privileged} write"
            );
            assert_eq!(p(Access::Execute), read, "execute needs read permission");
        }
    }

    #[test]
    fn xn_and_device_attribute_forbid_execution_only() {
        let mut mpu = enabled_mpu(0);
        set_region(
            &mut mpu,
            0,
            rbar(0x2000_0000, 0b01, true),
            rlar(0x2000_00FF, 0),
        );
        set_region(
            &mut mpu,
            1,
            rbar(0x2000_0100, 0b01, false),
            rlar(0x2000_01FF, 1),
        );
        set_region(
            &mut mpu,
            2,
            rbar(0x2000_0200, 0b01, false),
            rlar(0x2000_02FF, 0),
        );
        for a in [0x2000_0000, 0x2000_0100] {
            assert!(!mpu.permits(a, Access::Execute, true, false), "{a:#x}");
            assert!(mpu.permits(a, Access::Write, false, false), "{a:#x}");
        }
        assert!(mpu.permits(0x2000_0200, Access::Execute, false, false));
        // Re-pointing MAIR attr 0 at Device recompiles region 2 as XN.
        mpu.write(reg::MAIR0, 0x0000_0400);
        assert!(!mpu.permits(0x2000_0200, Access::Execute, true, false));
    }

    #[test]
    fn limit_is_inclusive_with_32_byte_granularity() {
        let mut mpu = enabled_mpu(0);
        set_region(
            &mut mpu,
            0,
            rbar(0x2000_0020, 0b01, false),
            rlar(0x2000_0040, 0),
        );
        let p = |a| mpu.permits(a, Access::Read, false, false);
        assert!(!p(0x2000_001F));
        assert!(p(0x2000_0020));
        assert!(p(0x2000_005F), "LIMIT | 0x1F");
        assert!(!p(0x2000_0060));
    }

    #[test]
    fn base_above_limit_never_matches() {
        let mut mpu = enabled_mpu(0);
        set_region(
            &mut mpu,
            0,
            rbar(0x2000_1000, 0b01, false),
            rlar(0x2000_0000, 0),
        );
        assert!(!mpu.permits(0x2000_1000, Access::Read, false, false));
        assert!(!mpu.permits(0x2000_0000, Access::Read, false, false));
    }

    #[test]
    fn overlapping_hits_fault_whatever_the_region_numbers() {
        let mut mpu = enabled_mpu(ctrl::PRIVDEFENA);
        set_region(
            &mut mpu,
            0,
            rbar(0x2000_0000, 0b01, false),
            rlar(0x2000_0FFF, 0),
        );
        set_region(
            &mut mpu,
            7,
            rbar(0x2000_0800, 0b01, false),
            rlar(0x2000_17FF, 0),
        );
        for privileged in [true, false] {
            assert!(mpu.permits(0x2000_0000, Access::Read, privileged, false));
            assert!(!mpu.permits(0x2000_0800, Access::Read, privileged, false));
            assert!(mpu.permits(0x2000_1000, Access::Read, privileged, false));
        }
    }

    #[test]
    fn no_hit_uses_default_map_only_for_privileged_with_privdefena() {
        let mut mpu = enabled_mpu(0);
        assert!(!mpu.permits(0x2000_0000, Access::Read, true, false));
        mpu.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
        assert!(mpu.permits(0x2000_0000, Access::Read, true, false));
        assert!(mpu.permits(0x2000_0000, Access::Execute, true, false));
        assert!(!mpu.permits(0x2000_0000, Access::Read, false, false));
        // The default map keeps its execute-never regions.
        assert!(!mpu.permits(0x4000_0000, Access::Execute, true, false));
        assert!(mpu.permits(0x4000_0000, Access::Write, true, false));
    }

    #[test]
    fn hfnmiena_decides_for_negative_priority() {
        let mut mpu = enabled_mpu(0);
        assert!(!mpu.permits(0x2000_0000, Access::Read, true, false));
        assert!(
            mpu.permits(0x2000_0000, Access::Read, true, true),
            "MPU off"
        );
        mpu.write(reg::CTRL, ctrl::ENABLE | ctrl::HFNMIENA);
        assert!(!mpu.permits(0x2000_0000, Access::Read, true, true));
    }

    #[test]
    fn ppb_never_uses_regions_and_system_space_is_never_executable() {
        let mut mpu = enabled_mpu(0);
        set_region(
            &mut mpu,
            0,
            rbar(0xE000_0000, 0b11, false),
            rlar(0xFFFF_FFFF, 0),
        );
        assert!(
            mpu.permits(0xE000_ED90, Access::Write, false, false),
            "PPB: default"
        );
        assert!(!mpu.permits(0xE000_ED90, Access::Execute, true, false));
        assert!(
            !mpu.permits(0xE010_0000, Access::Write, true, false),
            "vendor: region"
        );
        assert!(!mpu.permits(0xE010_0000, Access::Execute, true, false));
        let off = Mpu::new();
        assert!(!off.permits(0xF000_0000, Access::Execute, true, false));
    }

    #[test]
    fn check_reports_the_denied_byte_of_a_straddling_access() {
        let mut mpu = enabled_mpu(0);
        set_region(
            &mut mpu,
            0,
            rbar(0x2000_0000, 0b01, false),
            rlar(0x2000_001F, 0),
        );
        assert_eq!(mpu.check(0x2000_001C, 4, Access::Read, true, false), Ok(()));
        assert_eq!(
            mpu.check(0x2000_001E, 4, Access::Read, true, false),
            Err(BusError::AccessViolation {
                address: 0x2000_0020
            })
        );
        assert_eq!(
            mpu.check(0x1FFF_FFFE, 4, Access::Read, true, false),
            Err(BusError::AccessViolation {
                address: 0x1FFF_FFFE
            })
        );
    }

    // ----- decorator ---------------------------------------------------

    const RAM: u32 = 0x2000_0000;

    fn guarded_mpu() -> Mpu {
        // Region 0: RAM..+0x100 RW any; region 1: +0x100..+0x200 RO priv.
        let mut mpu = enabled_mpu(ctrl::PRIVDEFENA);
        set_region(&mut mpu, 0, rbar(RAM, 0b01, false), rlar(RAM + 0xFF, 0));
        set_region(
            &mut mpu,
            1,
            rbar(RAM + 0x100, 0b10, true),
            rlar(RAM + 0x1FF, 0),
        );
        mpu
    }

    #[test]
    fn denied_accesses_never_reach_the_inner_bus() {
        let mut mpu = guarded_mpu();
        let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, false, false);
        assert_eq!(
            bus.write32(&(), RAM + 0x100, 1),
            Err(BusError::AccessViolation {
                address: RAM + 0x100
            })
        );
        assert_eq!(
            bus.read8(&(), RAM + 0x180),
            Err(BusError::AccessViolation {
                address: RAM + 0x180
            })
        );
        assert_eq!(bus.write32(&(), RAM + 0x10, 7), Ok(()));
        let inner = bus.into_inner();
        assert_eq!(
            inner.access_log().len(),
            1,
            "only the permitted store: {:?}",
            inner.access_log()
        );
    }

    #[test]
    fn fetch_checks_execute_with_the_context_privilege() {
        let mut mpu = guarded_mpu();
        let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, true, false);
        assert!(bus.fetch16(&(), RAM).is_ok());
        assert_eq!(
            bus.fetch16(&(), RAM + 0x100),
            Err(BusError::AccessViolation {
                address: RAM + 0x100
            }),
            "XN region"
        );
        // LDRT-style override does not apply to fetches.
        BusAccessor::<()>::set_access_mode(&mut bus, CpuAccessMode::Unprivileged);
        assert!(bus.fetch16(&(), RAM + 0x200).is_ok(), "PRIVDEFENA fallback");
    }

    #[test]
    fn fetch_with_mpu_disabled_applies_the_default_xn_map() {
        let mut mpu = Mpu::new();
        let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, true, false);
        assert!(bus.fetch16(&(), RAM).is_ok());
        assert_eq!(
            bus.fetch16(&(), 0x4000_0000),
            Err(BusError::AccessViolation {
                address: 0x4000_0000
            })
        );
    }

    #[test]
    fn access_mode_overrides_the_data_privilege() {
        let mut mpu = guarded_mpu();
        let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, true, false);
        assert!(bus.read32(&(), RAM + 0x100).is_ok(), "privileged RO");
        assert!(bus.read32(&(), RAM + 0x800).is_ok(), "PRIVDEFENA");
        let prev = BusAccessor::<()>::set_access_mode(&mut bus, CpuAccessMode::Unprivileged);
        assert_eq!(prev, CpuAccessMode::Current);
        assert!(bus.read32(&(), RAM + 0x100).is_err());
        assert!(bus.read32(&(), RAM + 0x800).is_err(), "no default map");
        assert!(bus.read32(&(), RAM).is_ok());
        BusAccessor::<()>::set_access_mode(&mut bus, CpuAccessMode::VectorTable);
        assert!(bus.read32(&(), RAM + 0x800).is_ok());
        BusAccessor::<()>::set_access_mode(&mut bus, prev);
        assert!(bus.read32(&(), RAM + 0x800).is_ok());
    }

    #[test]
    fn mpu_registers_are_hosted_and_privileged_only() {
        let mut mpu = Mpu::new();
        let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, true, false);
        assert_eq!(bus.read32(&(), MPU_BASE), Ok(TYPE_VALUE));
        assert_eq!(bus.read8(&(), MPU_BASE + 1), Ok(8));
        bus.write32(&(), MPU_BASE + reg::RBAR, 0x2000_0003).unwrap();
        bus.write8(&(), MPU_BASE + reg::RBAR + 1, 0x12).unwrap();
        assert_eq!(bus.read32(&(), MPU_BASE + reg::RBAR), Ok(0x2000_1203));
        bus.write16(&(), MPU_BASE + reg::MAIR0 + 2, 0xBEEF).unwrap();
        assert_eq!(bus.read16(&(), MPU_BASE + reg::MAIR0 + 2), Ok(0xBEEF));
        BusAccessor::<()>::set_access_mode(&mut bus, CpuAccessMode::Unprivileged);
        let denied = Err(BusError::PrivilegeViolation {
            address: MPU_BASE + reg::CTRL,
        });
        assert_eq!(bus.write32(&(), MPU_BASE + reg::CTRL, 1), denied.clone());
        assert_eq!(bus.read32(&(), MPU_BASE + reg::CTRL).map(|_| ()), denied);
        assert!(
            bus.probe(&(), MPU_BASE, AccessWidth::Word, BusAccessKind::Read)
                .is_err()
        );
        drop(bus);
        assert_eq!(mpu.read(reg::CTRL), 0, "unprivileged write ignored");
        assert_eq!(mpu.read(reg::MAIR0), 0xBEEF_0000);
    }

    #[test]
    fn misaligned_mpu_register_accesses_are_unaligned_faults() {
        let mut mpu = Mpu::new();
        let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, false, false);
        let a = MPU_BASE + reg::CTRL + 1;
        assert!(matches!(
            bus.read32(&(), a),
            Err(BusError::Alignment { .. })
        ));
        assert!(matches!(
            bus.write16(&(), a, 1),
            Err(BusError::Alignment { .. })
        ));
        assert!(matches!(
            bus.probe(&(), a, AccessWidth::Word, BusAccessKind::Read),
            Err(BusError::Alignment { .. })
        ));
        // Alignment precedes the (unprivileged) BusFault; bytes are fine.
        assert!(matches!(
            bus.read8(&(), a),
            Err(BusError::PrivilegeViolation { .. })
        ));
        drop(bus);
        assert_eq!(mpu.read(reg::CTRL), 0);
    }

    #[test]
    fn alignment_fault_precedes_the_permission_check() {
        let mut mpu = guarded_mpu();
        let bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, false, false);
        assert!(matches!(
            bus.probe(&(), RAM + 0x102, AccessWidth::Word, BusAccessKind::Write),
            Err(BusError::Alignment { .. })
        ));
        assert!(matches!(
            bus.probe(&(), RAM + 0x100, AccessWidth::Word, BusAccessKind::Write),
            Err(BusError::AccessViolation { .. })
        ));
    }

    /// Reference model straight from the register values (no compiled
    /// table): the ARMv8-M MPUCheck rules for one byte.
    fn reference(mpu: &Mpu, address: u32, access: Access, privileged: bool, neg: bool) -> bool {
        let xn_default = is_execute_never(address);
        if address >= 0xE000_0000 && access == Access::Execute {
            return false;
        }
        if (0xE000_0000..0xE010_0000).contains(&address) {
            return true;
        }
        let ctrl_v = mpu.read(reg::CTRL);
        let enabled = ctrl_v & 1 != 0 && (!neg || ctrl_v & 2 != 0);
        if !enabled {
            return access != Access::Execute || !xn_default;
        }
        let mut hits = Vec::new();
        let mut m = mpu.clone();
        for n in 0..8 {
            m.write(reg::RNR, n);
            let (b, l) = (m.read(reg::RBAR), m.read(reg::RLAR));
            if l & 1 != 0 && (b & !0x1F) <= address && address <= (l | 0x1F) {
                hits.push((b, l));
            }
        }
        match hits.as_slice() {
            [] => privileged && ctrl_v & 4 != 0 && (access != Access::Execute || !xn_default),
            [(b, l)] => {
                let ap = (b >> 1) & 3;
                let read = privileged || ap & 1 != 0;
                let idx = (l >> 1) & 7;
                let attr = (mpu.read(reg::MAIR0 + 4 * (idx / 4)) >> (8 * (idx % 4))) & 0xFF;
                let xn = b & 1 != 0 || attr & 0xF0 == 0;
                match access {
                    Access::Read => read,
                    Access::Write => read && ap & 2 == 0,
                    Access::Execute => read && !xn,
                }
            }
            _ => false,
        }
    }

    proptest! {
        /// The compiled region table agrees with the register-level
        /// reference for random configurations and accesses.
        #[test]
        fn compiled_check_matches_reference(
            ctrl_v in 0u32..8,
            mair in any::<u32>(),
            regions in proptest::collection::vec((0u32..0x40, 0u32..0x40, 0u32..16, 0u32..16), 8),
            addr_off in 0u32..0x900,
            high in any::<bool>(),
            access in 0u8..3,
            privileged in any::<bool>(),
            neg in any::<bool>(),
        ) {
            let base = if high { 0x5FFF_FC00 } else { 0x2000_0000 };
            let mut mpu = Mpu::new();
            mpu.write(reg::MAIR0, mair);
            mpu.write(reg::MAIR1, mair.rotate_left(8));
            for (n, &(b, l, battr, lattr)) in regions.iter().enumerate() {
                mpu.write(reg::RNR, n as u32);
                mpu.write(reg::RBAR, base + b * 0x20 + (battr & 0x1F));
                mpu.write(reg::RLAR, base + l * 0x20 + (lattr & 0xF));
            }
            mpu.write(reg::CTRL, ctrl_v);
            let access = [Access::Read, Access::Write, Access::Execute][access as usize];
            let address = base + addr_off;
            prop_assert_eq!(
                mpu.permits(address, access, privileged, neg),
                reference(&mpu, address, access, privileged, neg)
            );
        }

        /// Probe and the real access agree on the decorated bus.
        #[test]
        fn probe_agrees_with_access(
            ap in 0u32..4, privileged in any::<bool>(), off in 0u32..0x400,
            w in 0u8..3, write in any::<bool>(),
        ) {
            let mut mpu = enabled_mpu(ctrl::PRIVDEFENA);
            set_region(&mut mpu, 0, rbar(RAM + 0x100, ap, false), rlar(RAM + 0x1FF, 0));
            let mut bus = MpuCheckedBus::new(MockBus::new(RAM, 0x1000), &mut mpu, privileged, false);
            let width = [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word][w as usize];
            let addr = RAM + off;
            let kind = if write { BusAccessKind::Write } else { BusAccessKind::Read };
            let probed = bus.probe(&(), addr, width, kind);
            let real = match (width, write) {
                (AccessWidth::Byte, false) => bus.read8(&(), addr).map(|_| ()),
                (AccessWidth::HalfWord, false) => bus.read16(&(), addr).map(|_| ()),
                (AccessWidth::Word, false) => bus.read32(&(), addr).map(|_| ()),
                (AccessWidth::Byte, true) => bus.write8(&(), addr, 0),
                (AccessWidth::HalfWord, true) => bus.write16(&(), addr, 0),
                (AccessWidth::Word, true) => bus.write32(&(), addr, 0),
            };
            prop_assert_eq!(probed, real);
        }
    }
}
