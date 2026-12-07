//! CPU view of STM32 memory, including PPB and ARMv7-M bit-band aliases.
//! Peripheral bit-band accesses use the alias transfer width, including
//! register side effects. Unprivileged PPB accesses are BusFaults.
use crate::memory_map as m;
use crate::{bus::Stm32f411Bus, scs::Scs};
use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode};
use essiun_core::lenient_mmio::{
    LenientMmio, MmioAccessDirection, MmioFallback, MmioWriteKind, StrictMmio,
};
use essiun_core::time::Tick;

pub(crate) struct Stm32Lenient<'a> {
    pub store: &'a mut LenientMmio,
    pub tick: Tick,
    pub pc: u32,
}

impl MmioFallback for Stm32Lenient<'_> {
    const ENABLED: bool = true;
    fn claims(&self, address: u32) -> bool {
        crate::silicon_map::unmodelled_slave(address)
    }
    fn read(&mut self, address: u32, width: u8) -> Option<u32> {
        let block = crate::silicon_map::unmodelled_block(address)?;
        self.store.record_access(
            block.name,
            block.base,
            address & !3,
            address,
            MmioAccessDirection::Read,
            width,
            self.tick.0,
            self.pc,
        );
        let shift = (address & 3) * 8;
        let mask = u32::MAX >> (32 - width as u32 * 8);
        Some((self.store.read(address & !3) >> shift) & mask)
    }
    fn write(&mut self, address: u32, width: u8, value: u32) -> bool {
        let Some(block) = crate::silicon_map::unmodelled_block(address) else {
            return false;
        };
        self.store.record_access(
            block.name,
            block.base,
            address & !3,
            address,
            MmioAccessDirection::Write,
            width,
            self.tick.0,
            self.pc,
        );
        let shift = (address & 3) * 8;
        let mask = (u32::MAX >> (32 - width as u32 * 8)) << shift;
        self.store
            .write(address & !3, value << shift, mask, MmioWriteKind::Normal);
        true
    }
}

/// CPU memory view with PPB and bit-band mapping.
pub struct CpuBus<'a, F = StrictMmio> {
    /// Memory and peripheral bus.
    pub bus: &'a mut Stm32f411Bus,
    fallback: F,
    /// System control register block.
    pub scs: &'a mut Scs,
    /// Current CPU privilege for PPB accesses.
    pub privileged: bool,
    mode: CpuAccessMode,
    /// Whether the instruction wrote system control space.
    pub(crate) touched_scs: bool,
    /// Tick at the start of the instruction currently using this bus.
    pub(crate) tick: Tick,
    /// Whether the current instruction reached a peripheral or system register.
    pub(crate) touched_mmio: bool,
    /// Whether an access since the batch started requires an instruction
    /// boundary. Sticky: the batch ends right after the setting instruction,
    /// so it is never reset inside the hot loop.
    pub(crate) needs_boundary: bool,
    /// Whether a pollable read pauses the instruction loop for a proof attempt.
    pub(crate) poll_hint_ends_batch: bool,
    /// `needs_boundary` was raised only to pause at a pollable read, so the
    /// batch may resume after the proof without a full boundary.
    pub(crate) poll_paused: bool,
}
impl<'a> CpuBus<'a, StrictMmio> {
    /// Bind CPU-visible buses for one execution batch.
    pub fn new(bus: &'a mut Stm32f411Bus, scs: &'a mut Scs, privileged: bool) -> Self {
        CpuBus::with_fallback(bus, scs, privileged, StrictMmio)
    }
}
impl<'a, F: MmioFallback> CpuBus<'a, F> {
    pub(crate) fn with_fallback(
        bus: &'a mut Stm32f411Bus,
        scs: &'a mut Scs,
        privileged: bool,
        fallback: F,
    ) -> Self {
        Self {
            bus,
            fallback,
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
    fn read_target(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let result = match width {
            AccessWidth::Byte => self.bus.read8(&(), address).map(u32::from),
            AccessWidth::HalfWord => self.bus.read16(&(), address).map(u32::from),
            AccessWidth::Word => self.bus.read32(&(), address),
        };
        match result {
            Err(error @ BusError::Unmapped { .. }) if F::ENABLED => self
                .fallback
                .read(address, essiun_core::bus::width_bytes(width) as u8)
                .ok_or(error),
            result => result,
        }
    }
    fn write_target(
        &mut self,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), BusError> {
        let result = match width {
            AccessWidth::Byte => self.bus.write8(&(), address, value as u8),
            AccessWidth::HalfWord => self.bus.write16(&(), address, value as u16),
            AccessWidth::Word => self.bus.write32(&(), address, value),
        };
        match result {
            Err(BusError::Unmapped { .. })
                if F::ENABLED
                    && self.fallback.write(
                        address,
                        essiun_core::bus::width_bytes(width) as u8,
                        value,
                    ) =>
            {
                Ok(())
            }
            result => result,
        }
    }
    fn probe_target(
        &self,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        let result = self.bus.probe(&(), address, width, kind);
        match result {
            Err(BusError::Unmapped { .. }) if F::ENABLED && self.fallback.claims(address) => Ok(()),
            result => result,
        }
    }
    fn ordinary_memory(address: u32) -> bool {
        address < m::FLASH_SIZE
            || (m::FLASH_BASE..m::FLASH_BASE + m::FLASH_SIZE).contains(&address)
            || (m::SRAM_BASE..m::SRAM_BASE + m::SRAM_SIZE).contains(&address)
            || (0x2200_0000..0x2200_0000 + m::SRAM_SIZE * 32).contains(&address)
    }
    fn sync_peripheral_time(&mut self, address: u32) {
        if !Self::ordinary_memory(address) {
            self.touched_mmio = true;
            // Inside a run_until batch tick < batch_end <= next_event, so this
            // only advances lazy counters and never services a due event; that
            // is what lets a pure read continue the batch.
            self.bus.set_now(self.tick);
        }
    }
    fn ppb(&self, address: u32, write: bool) -> Result<bool, BusError> {
        let ppb = (0xe000_0000..0xe004_0000).contains(&address);
        let privileged = match self.mode {
            CpuAccessMode::Unprivileged => false,
            CpuAccessMode::LazyFp { privileged, .. } => privileged,
            _ => self.privileged,
        };
        if ppb && !privileged && !(write && address == 0xe000_ef00 && self.scs.usersetmpend()) {
            return Err(BusError::PrivilegeViolation { address });
        }
        Ok(ppb)
    }
    fn nvic_address(address: u32) -> bool {
        (0xe000_e100..0xe000_e800).contains(&address) || address == 0xe000_ef00
    }
    fn alias(address: u32) -> Option<(u32, u32)> {
        let (base, target) = if (0x2200_0000..0x2400_0000).contains(&address) {
            (0x2200_0000, 0x2000_0000)
        } else if (0x4200_0000..0x4400_0000).contains(&address) {
            (0x4200_0000, 0x4000_0000)
        } else {
            return None;
        };
        let offset = address - base;
        Some((target + (offset >> 5), (offset >> 2) & 7))
    }
    fn alias_lane(target: u32, bit: u32, width: AccessWidth) -> (u32, u32) {
        let bytes = essiun_core::bus::width_bytes(width);
        let aligned = target & !(bytes - 1);
        (aligned, 1 << ((target - aligned) * 8 + bit))
    }
    fn normal_memory(address: u32, bytes: u32) -> bool {
        let end = address.saturating_add(bytes);
        end <= m::FLASH_SIZE
            || (m::FLASH_BASE..m::FLASH_BASE + m::FLASH_SIZE).contains(&address)
                && end <= m::FLASH_BASE + m::FLASH_SIZE
            || (m::SRAM_BASE..m::SRAM_BASE + m::SRAM_SIZE).contains(&address)
                && end <= m::SRAM_BASE + m::SRAM_SIZE
            || (0x2200_0000..0x2200_0000 + m::SRAM_SIZE * 32).contains(&address)
                && end <= 0x2200_0000 + m::SRAM_SIZE * 32
    }
    fn read_alias(&mut self, target: u32, bit: u32, width: AccessWidth) -> Result<u32, BusError> {
        let (aligned, mask) = Self::alias_lane(target, bit, width);
        let value = match width {
            AccessWidth::Byte => self.read_target(aligned, AccessWidth::Byte)?,
            AccessWidth::HalfWord => self.read_target(aligned, AccessWidth::HalfWord)?,
            AccessWidth::Word => self.read_target(aligned, AccessWidth::Word)?,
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
            AccessWidth::Byte => self.read_target(aligned, AccessWidth::Byte)?,
            AccessWidth::HalfWord => self.read_target(aligned, AccessWidth::HalfWord)?,
            AccessWidth::Word => self.read_target(aligned, AccessWidth::Word)?,
        };
        let updated = (old & !mask) | (if value & 1 != 0 { mask } else { 0 });
        match width {
            AccessWidth::Byte => self.write_target(aligned, AccessWidth::Byte, updated),
            AccessWidth::HalfWord => self.write_target(aligned, AccessWidth::HalfWord, updated),
            AccessWidth::Word => self.write_target(aligned, AccessWidth::Word, updated),
        }
    }
    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        if Self::ordinary_memory(address) {
            return self.read_inner(address, width);
        }
        let generation = self.bus.boundary_generation();
        self.sync_peripheral_time(address);
        let result = self.read_inner(address, width);
        if self.bus.boundary_generation() != generation {
            self.needs_boundary = true;
        } else if self.poll_hint_ends_batch
            && result.is_ok()
            && crate::poll_ff::is_poll_register(self.bus, address, width)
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
        self.read_target(address, width)
    }
    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        if !Self::ordinary_memory(address) {
            self.needs_boundary = true;
            self.poll_paused = false;
        }
        self.sync_peripheral_time(address);
        if self.ppb(address, true)? {
            self.touched_scs = true;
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
                    self.scs.write_at(address, value, self.tick.0)
                }
                AccessWidth::Byte => self.scs.write_lane(address, 1, value),
                AccessWidth::HalfWord if address & 1 == 0 => self.scs.write_lane(address, 2, value),
                _ => Err(BusError::Alignment { address, width }),
            };
        }
        if let Some((target, bit)) = Self::alias(address) {
            return self.write_alias(target, bit, width, value);
        }
        self.write_target(address, width, value)
    }
}
impl<F: MmioFallback> BusAccessor<()> for CpuBus<'_, F> {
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
    fn read_sysreg32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        match a {
            0xe000_ed14 | 0xe000_ed88 | 0xe000_ef34 | 0xe000_ef38 | 0xe000_ef3c => self.scs.read(a),
            _ => self.read(a, AccessWidth::Word),
        }
    }
    fn fetch16_fast(&self, _: &(), a: u32) -> Option<u16> {
        self.bus.fetch16_fast(&(), a)
    }
    fn set_access_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        std::mem::replace(&mut self.mode, mode)
    }
    fn probe(&self, _: &(), a: u32, w: AccessWidth, kind: BusAccessKind) -> Result<(), BusError> {
        let bytes = essiun_core::bus::width_bytes(w);
        if !a.is_multiple_of(bytes) && !Self::normal_memory(a, bytes) {
            return Err(BusError::Alignment {
                address: a,
                width: w,
            });
        }
        if !a.is_multiple_of(bytes) {
            for offset in 0..bytes {
                let address = a + offset;
                let target = Self::alias(address).map_or(address, |(target, _)| target);
                self.probe_target(target, AccessWidth::Byte, kind)?;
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
            self.probe_target(aligned, w, kind)
        } else {
            self.probe_target(a, w, kind)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn architectural_sysreg_read_keeps_batch_bookkeeping_clear() {
        let mut bus = Stm32f411Bus::new(None);
        let mut scs = Scs::new();
        let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, false);
        cpu_bus.tick = Tick(7);
        assert_eq!(cpu_bus.read_sysreg32(&(), 0xe000_ef34), Ok(0xc000_0000));
        assert!(!cpu_bus.touched_scs);
        assert!(!cpu_bus.touched_mmio);
    }
}
