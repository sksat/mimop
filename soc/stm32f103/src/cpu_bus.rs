//! CPU view of STM32 memory, including PPB and ARMv7-M bit-band aliases.
//! Peripheral bit-band accesses use the alias transfer width, including
//! register side effects. Unprivileged PPB accesses are BusFaults.
use crate::memory_map as m;
use crate::{bus::Stm32f103Bus, scs::Scs};
use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode};
use essiun_core::time::Tick;

/// CPU memory view with PPB and bit-band mapping.
pub struct CpuBus<'a> {
    /// Memory and peripheral bus.
    pub bus: &'a mut Stm32f103Bus,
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
impl<'a> CpuBus<'a> {
    /// Bind CPU-visible buses for one execution batch.
    pub fn new(bus: &'a mut Stm32f103Bus, scs: &'a mut Scs, privileged: bool) -> Self {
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
    pub(crate) fn alias(address: u32) -> Option<(u32, u32)> {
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
    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        if Self::ordinary_memory(address) {
            return self.read_inner(address, width);
        }
        self.sync_peripheral_time(address);
        let result = self.read_inner(address, width);
        // An ADC/USART DR or input capture CCR read can deassert an interrupt before BX LR. Aliases
        // have the same register side effects (PM0056 §2.2.5).
        let target = Self::alias(address).map_or(address, |(target, _)| target);
        if crate::usart::UsartId::ALL
            .iter()
            .any(|id| target & !3 == id.base() + crate::usart::reg::DR)
            || [m::ADC1_BASE, m::ADC2_BASE]
                .iter()
                .any(|base| target & !3 == base + crate::adc::reg::DR)
            || crate::tim::TimId::ALL.iter().any(|id| {
                (crate::tim::reg::CCR1..=crate::tim::reg::CCR4)
                    .contains(&(target & !3).wrapping_sub(id.base()))
            })
        {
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
        match width {
            AccessWidth::Byte => self.bus.read8(&(), address).map(u32::from),
            AccessWidth::HalfWord => self.bus.read16(&(), address).map(u32::from),
            AccessWidth::Word => self.bus.read32(&(), address),
        }
    }
    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        // A flash array store can raise PGERR and therefore IRQ 4.
        if !Self::ordinary_memory(address) || address < m::SRAM_BASE {
            self.touched_mmio = true;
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
        match width {
            AccessWidth::Byte => self.bus.write8(&(), address, value as u8),
            AccessWidth::HalfWord => self.bus.write16(&(), address, value as u16),
            AccessWidth::Word => self.bus.write32(&(), address, value),
        }
    }
}
impl BusAccessor<()> for CpuBus<'_> {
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
            0xe000_ed14 => self.scs.read(a),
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
        let mut bus = Stm32f103Bus::new(None);
        let mut scs = Scs::new();
        let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, false);
        cpu_bus.tick = Tick(7);
        assert_eq!(cpu_bus.read_sysreg32(&(), 0xe000_ed14), Ok(0));
        assert!(!cpu_bus.touched_scs);
        assert!(!cpu_bus.touched_mmio);
    }
}
