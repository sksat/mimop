//! CPU view of system memory, including PPB and ARMv7-M bit-band aliases.
//! Peripheral bit-band accesses use the alias transfer width, including
//! register side effects. Unprivileged PPB accesses are BusFaults.
use crate::v7m::pmsav7::Access;
use crate::v7m::state::{CpuState, ExecMode};
use crate::v7m::{
    V7mChip,
    bus::V7mBus,
    scs::{CoreScs, MpuBank, Scs},
};
use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode};
use mimop::time::Tick;

/// Select once at a boundary so ordinary MPU checks need no flash hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Execution {
    Plain,
    Checked,
    Flash,
}

impl Execution {
    #[inline]
    pub fn select<B: V7mBus>(bus: &B, scs: &Scs<B::Chip>) -> Self {
        // The fully checked view also handles cache hits. Keep cache probes out of ordinary batches.
        if bus.exact_cache() || (B::TIMED_FLASH && bus.flash_attention()) {
            Self::Flash
        } else if scs.mpu_enabled() || scs.bfhfnmign() {
            Self::Checked
        } else {
            Self::Plain
        }
    }
}

/// Snapshot at an instruction boundary. With the MPU off, only PPB
/// accesses need to resolve CONTROL.nPRIV against the execution mode.
#[derive(Clone, Copy)]
pub struct AccessContext {
    pub mode: ExecMode,
    pub control: u8,
    pub negative_priority: bool,
    instruction: bool,
    ignore_data_faults: bool,
}

impl AccessContext {
    pub fn current<const CHECK: bool, C: V7mChip>(
        cpu: &CpuState<C::Profile>,
        scs: &Scs<C>,
    ) -> Self {
        let negative_priority = CHECK && crate::v7m::delivery::negative_priority(cpu, scs);
        Self {
            mode: cpu.mode(),
            control: cpu.control(),
            negative_priority,
            instruction: true,
            ignore_data_faults: negative_priority && scs.bfhfnmign(),
        }
    }

    /// Exception transfers and debugger accesses have an explicit privilege.
    pub fn fixed(privileged: bool, negative_priority: bool) -> Self {
        Self {
            mode: ExecMode::Thread,
            control: u8::from(!privileged),
            negative_priority,
            instruction: false,
            ignore_data_faults: false,
        }
    }

    fn privileged(self) -> bool {
        self.mode == ExecMode::Handler || self.control & 1 == 0
    }
}

impl From<bool> for AccessContext {
    fn from(privileged: bool) -> Self {
        Self::fixed(privileged, false)
    }
}

/// CPU memory view with PPB and bit-band mapping.
pub type CpuBus<'a, B> = CpuView<'a, B, true>;
/// CHECK=false is reserved for execution dispatched with the MPU disabled.
pub struct CpuView<
    'a,
    B: V7mBus,
    const CHECK: bool,
    P = bool,
    const FLASH: bool = CHECK,
    const SYNC_FROM: u32 = { u32::MAX },
> {
    /// Memory and peripheral bus.
    pub bus: &'a mut B,
    /// System control register block.
    pub scs: &'a mut Scs<B::Chip>,
    /// Current CPU privilege for PPB accesses.
    pub privileged: P,
    mode: CpuAccessMode,
    /// Whether the instruction wrote system control space.
    pub touched_scs: bool,
    /// Tick at the start of the instruction currently using this bus.
    pub tick: Tick,
    /// Whether the current instruction reached a peripheral or system register.
    pub touched_mmio: bool,
    /// Whether an access since the batch started requires an instruction
    /// boundary. Sticky: the batch ends right after the setting instruction,
    /// so it is never reset inside the hot loop.
    pub needs_boundary: bool,
    /// Whether a pollable read pauses the instruction loop for a proof attempt.
    pub poll_hint_ends_batch: bool,
    /// `needs_boundary` was raised only to pause at a pollable read, so the
    /// batch may resume after the proof without a full boundary.
    pub poll_paused: bool,
}
impl<
    'a,
    B: V7mBus,
    const CHECK: bool,
    P: Copy + Into<AccessContext>,
    const FLASH: bool,
    const SYNC_FROM: u32,
> CpuView<'a, B, CHECK, P, FLASH, SYNC_FROM>
{
    /// Speculative word fetch must fall back to separate halfwords on denial.
    #[inline]
    pub fn fetch_permitted(&self, address: u32) -> bool {
        self.check(address, AccessWidth::Word, Access::Execute)
            .is_ok()
    }

    /// Bind CPU-visible buses for one execution batch.
    pub fn new(bus: &'a mut B, scs: &'a mut Scs<B::Chip>, privileged: P) -> Self {
        debug_assert!(CHECK || !scs.mpu_enabled());
        Self {
            bus,
            scs,
            privileged,
            mode: CpuAccessMode::Current,
            touched_scs: false,
            tick: Tick(0),
            touched_mmio: false,
            needs_boundary: false,
            poll_hint_ends_batch: false,
            poll_paused: false,
        }
    }
    fn checked(&self) -> bool {
        CHECK && self.scs.mpu_enabled()
    }
    fn check(&self, address: u32, width: AccessWidth, access: Access) -> Result<(), BusError> {
        self.check_span(address, mimop::bus::width_bytes(width), access)
    }
    fn check_span(&self, address: u32, len: u32, access: Access) -> Result<(), BusError> {
        if CHECK
            && let Some(mpu) = self.scs.mpu()
            && mpu.enabled()
        {
            let context = self.privileged.into();
            let (p, n) = match self.mode {
                CpuAccessMode::VectorTable => return Ok(()),
                CpuAccessMode::Current => (context.privileged(), context.negative_priority),
                CpuAccessMode::Unprivileged => (false, context.negative_priority),
                CpuAccessMode::LazyFp {
                    privileged,
                    negative_priority,
                } => (privileged, negative_priority),
            };
            if !mpu.permits(address, len, access, p, n) {
                return Err(BusError::AccessViolation { address });
            }
        }
        Ok(())
    }
    fn sram_words(&mut self, addr: u32, count: usize, access: Access) -> Option<&mut [[u8; 4]]> {
        if !addr.is_multiple_of(4) || !(1..=16).contains(&count) {
            return None;
        }
        let len = 4 * count as u32;
        // Fall back to timed scalar accesses if the span can intersect DMA RAM.
        if SYNC_FROM != u32::MAX && addr.saturating_add(len) > SYNC_FROM {
            return None;
        }
        let (bank, offset) = if CHECK {
            B::sram_span(addr, len)?
        } else {
            // Bank dispatch costs every MPU-off transfer, even frames in primary SRAM.
            (B::PRIMARY_SRAM_BANK, B::sram_offset(addr, len)?)
        };
        let end = addr.checked_add(len)?;
        // Exclude overlays even if an SRAM alias maps to the same bytes.
        if (addr < 0xe004_0000 && end > 0xe000_0000)
            || (B::BIT_BAND
                && ((addr < 0x2400_0000 && end > 0x2200_0000)
                    || (addr < 0x4400_0000 && end > 0x4200_0000)))
            || (addr < B::FLASH_STORE_BASE.saturating_add(B::FLASH_STORE_SIZE)
                && end > B::FLASH_STORE_BASE)
        {
            return None;
        }
        self.check_span(addr, len, access).ok()?;
        let bytes = self
            .bus
            .sram_bank_mut(bank)?
            .get_mut(offset..)?
            .get_mut(..len as usize)?;
        Some(bytes.as_chunks_mut::<4>().0)
    }
    fn sync_peripheral_time(&mut self, address: u32) {
        if !B::ordinary_memory(address) {
            self.touched_mmio = true;
            // Only lazy counters and DMA beats proven unable to signal an
            // interrupt may be due before the batch boundary.
            self.bus.set_now(self.tick);
        }
    }
    fn ppb(&self, address: u32, write: bool) -> Result<bool, BusError> {
        if !(0xe000_0000..<B::Chip as V7mChip>::Core::PRIVILEGED_PPB_END).contains(&address) {
            return Ok(false);
        }
        let privileged = match self.mode {
            CpuAccessMode::Unprivileged => false,
            // Without an FPU the arm is dead; the guard removes it at compile
            // time, as a M4F-only arm on every Cortex-M3 access cost F103
            // ~3% Ir on interrupt-heavy workloads.
            CpuAccessMode::LazyFp { privileged, .. } if <B::Chip as V7mChip>::Core::LAZY_FP => {
                privileged
            }
            _ => self.privileged.into().privileged(),
        };
        if !(privileged || write && address == 0xe000_ef00 && self.scs.usersetmpend()) {
            return Err(BusError::PrivilegeViolation { address });
        }
        Ok(address < 0xe004_0000)
    }
    fn nvic_address(address: u32) -> bool {
        (0xe000_e100..0xe000_e800).contains(&address) || address == 0xe000_ef00
    }
    /// Bit-band target byte and bit within that byte.
    pub fn alias(address: u32) -> Option<(u32, u32)> {
        if !B::BIT_BAND {
            return None;
        }
        let offset = address.wrapping_sub(0x2200_0000);
        if offset < 0x0200_0000 {
            Some((0x2000_0000 + (offset >> 5), (offset >> 2) & 7))
        } else {
            B::peripheral_alias(address)
        }
    }
    fn alias_lane(target: u32, bit: u32, width: AccessWidth) -> (u32, u32) {
        let bytes = mimop::bus::width_bytes(width);
        let aligned = target & !(bytes - 1);
        (aligned, 1 << ((target - aligned) * 8 + bit))
    }
    fn read_alias(&mut self, target: u32, bit: u32, width: AccessWidth) -> Result<u32, BusError> {
        let (aligned, mask) = Self::alias_lane(target, bit, width);
        let value = match width {
            AccessWidth::Byte => u32::from(self.bus.read8(&(), aligned)?),
            AccessWidth::HalfWord => u32::from(self.bus.read16(&(), aligned)?),
            AccessWidth::Word => self.bus.read32(&(), aligned)?,
        };
        Ok(u32::from(value & mask != 0))
    }
    fn write_alias(
        &mut self,
        target: u32,
        bit: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), BusError> {
        let (aligned, mask) = Self::alias_lane(target, bit, width);
        let old = match width {
            AccessWidth::Byte => u32::from(self.bus.read8(&(), aligned)?),
            AccessWidth::HalfWord => u32::from(self.bus.read16(&(), aligned)?),
            AccessWidth::Word => self.bus.read32(&(), aligned)?,
        };
        let updated = (old & !mask) | (if value & 1 != 0 { mask } else { 0 });
        match width {
            AccessWidth::Byte => self.bus.write8(&(), aligned, updated as u8),
            AccessWidth::HalfWord => self.bus.write16(&(), aligned, updated as u16),
            AccessWidth::Word => self.bus.write32(&(), aligned, updated),
        }
    }
    // ARMv7-M B3.2.8. Only instruction data transfers qualify, including
    // their preflight probes. Exception frames and debugger views use fixed contexts.
    fn ignores(&self, error: &BusError) -> bool {
        CHECK
            && <B::Chip as V7mChip>::Core::SUPPORTS_BFHFNMIGN
            && self.privileged.into().ignore_data_faults
            && matches!(
                self.mode,
                CpuAccessMode::Current | CpuAccessMode::Unprivileged
            )
            && matches!(
                error,
                BusError::Unmapped { .. }
                    | BusError::ReadOnly { .. }
                    | BusError::PrivilegeViolation { .. }
            )
    }
    // BFHFNMIGN suppresses delivery. Probes must leave the fault registers alone.
    #[cold]
    fn record_ignored_fault(&mut self, address: u32) {
        self.scs.latch_fault(1 << 9, Some(address), false);
    }
    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        match self.read_data(address, width) {
            Err(e) if self.ignores(&e) => {
                self.record_ignored_fault(address);
                Ok(self.bus.ignored_load(address, width))
            }
            result => {
                if B::Chip::DWT_COMPARATORS
                    && self.scs.dwt.active()
                    && self.privileged.into().instruction
                    && let Ok(v) = &result
                    && let Some(h) = self.scs.dwt_data(address, false)
                {
                    self.bus.set_now(self.tick);
                    self.bus.trace_data(h, width, *v);
                    self.needs_boundary = true;
                }
                result
            }
        }
    }
    fn read_data(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        self.check(address, width, Access::Read)?;
        if SYNC_FROM != u32::MAX && address >= SYNC_FROM && B::ordinary_memory(address) {
            self.bus.set_now(self.tick);
        }
        if B::ordinary_memory(address) {
            return self.read_inner(address, width);
        }
        let mark = self.bus.read_mark();
        self.sync_peripheral_time(address);
        let result = self.read_inner(address, width);
        if self.bus.read_needs_boundary(mark, address) {
            self.needs_boundary = true;
        } else if self.poll_hint_ends_batch
            && result.is_ok()
            && crate::v7m::poll_ff::cpu_poll_hint::<FLASH, _>(self.bus, address, width)
        {
            // Raised through needs_boundary so the hot loop keeps its single
            // MEM-path test.
            self.needs_boundary = true;
            self.poll_paused = true;
        }
        result
    }
    fn read_inner(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        if self.ppb(address, false)? {
            if B::Chip::DWT_COMPARATORS && address < 0xe0001000 {
                return self
                    .bus
                    .trace_access(address, width, None, self.scs.trace_enabled())
                    .ok_or(BusError::Unmapped { address });
            }
            if Self::nvic_address(address) {
                return match width {
                    AccessWidth::Word if address & 3 == 0 => self.scs.nvic.read(address),
                    AccessWidth::Byte => self.scs.nvic.read_lane(address, 1),
                    AccessWidth::HalfWord if address & 1 == 0 => {
                        self.scs.nvic.read_lane(address, 2)
                    }
                    _ => Err(BusError::Alignment { address, width }),
                };
            }
            return match width {
                AccessWidth::Word if address & 3 == 0 => self.scs.read_at(address, self.tick.0),
                AccessWidth::Byte => self.scs.read_lane(address, 1),
                AccessWidth::HalfWord if address & 1 == 0 => self.scs.read_lane(address, 2),
                _ => Err(BusError::Alignment { address, width }),
            };
        }
        if let Some((target, bit)) = Self::alias(address) {
            return self.read_alias(target, bit, width);
        }
        if FLASH
            && self.bus.exact_cache()
            && let Some(v) = self.bus.cache_access(self.scs, address, width, None, false)
        {
            return Ok(v);
        }
        self.bus.cpu_load::<FLASH>(address, width)
    }
    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        match self.write_data(address, width, value) {
            Err(e) if self.ignores(&e) => {
                self.record_ignored_fault(address);
                Ok(())
            }
            result => {
                if B::Chip::DWT_COMPARATORS
                    && self.scs.dwt.active()
                    && self.privileged.into().instruction
                    && result.is_ok()
                    && let Some(h) = self.scs.dwt_data(address, true)
                {
                    self.bus.set_now(self.tick);
                    self.bus.trace_data(h, width, value);
                    self.needs_boundary = true;
                }
                result
            }
        }
    }
    fn write_data(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        self.check(address, width, Access::Write)?;
        if SYNC_FROM != u32::MAX && address >= SYNC_FROM && B::ordinary_memory(address) {
            self.bus.set_now(self.tick);
        }
        if (B::FLASH_STORE_MMIO || FLASH && B::TIMED_FLASH)
            && address.wrapping_sub(B::FLASH_STORE_BASE) < B::FLASH_STORE_SIZE
        {
            self.bus.set_now(self.tick);
        }
        if !B::ordinary_memory(address)
            || (B::FLASH_STORE_MMIO
                && address.wrapping_sub(B::FLASH_STORE_BASE) < B::FLASH_STORE_SIZE)
        {
            if B::FLASH_STORE_MMIO {
                self.touched_mmio = true;
            }
            self.needs_boundary = true;
            self.poll_paused = false;
        }
        self.sync_peripheral_time(address);
        if self.ppb(address, true)? {
            self.touched_scs = true;
            if B::Chip::DWT_COMPARATORS && address < 0xe0001000 {
                return self
                    .bus
                    .trace_access(address, width, Some(value), self.scs.trace_enabled())
                    .map(|_| ())
                    .ok_or(BusError::Unmapped { address });
            }
            if Self::nvic_address(address) {
                return match width {
                    AccessWidth::Word if address & 3 == 0 => self.scs.nvic.write(address, value),
                    AccessWidth::Byte => self.scs.nvic.write_lane(address, 1, value),
                    AccessWidth::HalfWord if address & 1 == 0 => {
                        self.scs.nvic.write_lane(address, 2, value)
                    }
                    _ => Err(BusError::Alignment { address, width }),
                };
            }
            return match width {
                AccessWidth::Word if address & 3 == 0 => {
                    self.scs.write_at(address, value, self.tick.0)?;
                    if (0xe000ef50..=0xe000ef74).contains(&address) {
                        self.bus.cache_maintenance(address & 4095, value);
                    }
                    Ok(())
                }
                AccessWidth::Byte => self.scs.write_lane(address, 1, value),
                AccessWidth::HalfWord if address & 1 == 0 => self.scs.write_lane(address, 2, value),
                _ => Err(BusError::Alignment { address, width }),
            };
        }
        if let Some((target, bit)) = Self::alias(address) {
            return self.write_alias(target, bit, width, value);
        }
        if FLASH
            && self.bus.exact_cache()
            && self
                .bus
                .cache_access(self.scs, address, width, Some(value), false)
                .is_some()
        {
            return Ok(());
        }
        self.bus.cpu_store(address, width, value)
    }
}
impl<
    B: V7mBus,
    const CHECK: bool,
    P: Copy + Into<AccessContext>,
    const FLASH: bool,
    const SYNC_FROM: u32,
> BusAccessor<()> for CpuView<'_, B, CHECK, P, FLASH, SYNC_FROM>
{
    fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
        self.read(a, AccessWidth::Byte).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        self.read(a, AccessWidth::HalfWord).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        self.read(a, AccessWidth::Word)
    }
    fn write8(&mut self, _: &(), a: u32, v: u8) -> Result<(), BusError> {
        self.write(a, AccessWidth::Byte, v.into())
    }
    fn write16(&mut self, _: &(), a: u32, v: u16) -> Result<(), BusError> {
        self.write(a, AccessWidth::HalfWord, v.into())
    }
    fn write32(&mut self, _: &(), a: u32, v: u32) -> Result<(), BusError> {
        self.write(a, AccessWidth::Word, v)
    }
    fn read_words_fast(&mut self, _: &(), addr: u32, out: &mut [u32]) -> bool {
        if B::Chip::DWT_COMPARATORS && self.scs.dwt.active() {
            return false;
        }
        let Some(src) = self.sram_words(addr, out.len(), Access::Read) else {
            return false;
        };
        for (word, bytes) in out.iter_mut().zip(src) {
            *word = u32::from_le_bytes(*bytes);
        }
        true
    }
    fn write_words_fast(&mut self, _: &(), addr: u32, words: &[u32]) -> bool {
        if B::Chip::DWT_COMPARATORS && self.scs.dwt.active() {
            return false;
        }
        let Some(dst) = self.sram_words(addr, words.len(), Access::Write) else {
            return false;
        };
        for (bytes, word) in dst.iter_mut().zip(words) {
            *bytes = word.to_le_bytes();
        }
        true
    }
    fn read_sysreg32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        if <B::Chip as V7mChip>::Core::direct_sysreg(a) {
            self.scs.read(a)
        } else {
            self.read(a, AccessWidth::Word)
        }
    }
    fn has_access_policy(&self) -> bool {
        self.checked()
    }
    fn fetch16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        if FLASH && self.bus.exact_cache() {
            self.check(a, AccessWidth::HalfWord, Access::Execute)?;
            if let Some(v) = self
                .bus
                .cache_access(self.scs, a, AccessWidth::HalfWord, None, true)
            {
                return Ok(v as u16);
            }
            if B::ordinary_memory(a) {
                return self
                    .bus
                    .cpu_load::<FLASH>(a, AccessWidth::HalfWord)
                    .map(|v| v as u16);
            }
        }
        if CHECK {
            self.check(a, AccessWidth::HalfWord, Access::Execute)?;
            return self.read_inner(a, AccessWidth::HalfWord).map(|v| v as u16);
        }
        self.read16(&(), a)
    }
    fn fetch16_fast(&self, _: &(), a: u32) -> Option<u16> {
        // DirectFetch checks each halfword, including a wide instruction's
        // second half. A denial falls back to fetch16 for fault reporting.
        self.check(a, AccessWidth::HalfWord, Access::Execute).ok()?;
        if FLASH && self.bus.exact_cache() {
            return None;
        }
        self.bus.cpu_fetch::<FLASH>(a)
    }
    fn set_access_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        std::mem::replace(&mut self.mode, mode)
    }
    fn probe(&self, _: &(), a: u32, w: AccessWidth, kind: BusAccessKind) -> Result<(), BusError> {
        match self.probe_data(a, w, kind) {
            Err(e) if self.ignores(&e) => Ok(()),
            result => result,
        }
    }
    fn probe_unaligned(
        &self,
        ctx: &(),
        a: u32,
        w: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        self.probe(ctx, a, w, kind)
    }
}
impl<
    B: V7mBus,
    const CHECK: bool,
    P: Copy + Into<AccessContext>,
    const FLASH: bool,
    const SYNC_FROM: u32,
> CpuView<'_, B, CHECK, P, FLASH, SYNC_FROM>
{
    fn probe_data(&self, a: u32, w: AccessWidth, kind: BusAccessKind) -> Result<(), BusError> {
        self.check(
            a,
            w,
            match kind {
                BusAccessKind::Read => Access::Read,
                BusAccessKind::Write => Access::Write,
            },
        )?;
        let bytes = mimop::bus::width_bytes(w);
        if !a.is_multiple_of(bytes) && !B::normal_memory(a, bytes) {
            return Err(BusError::Alignment {
                address: a,
                width: w,
            });
        }
        if !a.is_multiple_of(bytes) {
            for offset in 0..bytes {
                let address = a + offset;
                let target = Self::alias(address).map_or(address, |(target, _)| target);
                self.bus.probe(&(), target, AccessWidth::Byte, kind)?;
            }
            return Ok(());
        }
        if self.ppb(a, matches!(kind, BusAccessKind::Write))? {
            if Self::nvic_address(a) {
                return match w {
                    AccessWidth::Word if a & 3 == 0 => {
                        if a == 0xe000_ef00 && matches!(kind, BusAccessKind::Write) {
                            Ok(())
                        } else {
                            self.scs.nvic.read(a).map(|_| ())
                        }
                    }
                    AccessWidth::Byte => self.scs.nvic.read_lane(a, 1).map(|_| ()),
                    AccessWidth::HalfWord if a & 1 == 0 => {
                        self.scs.nvic.read_lane(a, 2).map(|_| ())
                    }
                    _ => Err(BusError::Alignment {
                        address: a,
                        width: w,
                    }),
                };
            }
            match w {
                AccessWidth::Word if a & 3 == 0 => self.scs.read(a).map(|_| ()),
                AccessWidth::Byte => self.scs.read_lane(a, 1).map(|_| ()),
                AccessWidth::HalfWord if a & 1 == 0 => self.scs.read_lane(a, 2).map(|_| ()),
                _ => Err(BusError::Alignment {
                    address: a,
                    width: w,
                }),
            }
        } else if let Some((target, _)) = Self::alias(a) {
            let (aligned, _) = Self::alias_lane(target, 0, w);
            self.bus.probe(&(), aligned, w, kind)
        } else {
            self.bus.probe(&(), a, w, kind)
        }
    }
}
