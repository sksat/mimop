//! CPU view of STM32 memory, including PPB and ARMv7-M bit-band aliases.
//! Peripheral bit-band writes perform a word read then word write, including
//! both register side effects. Unprivileged PPB accesses are BusFaults.
use crate::memory_map as m;
use crate::{bus::Stm32f411Bus, scs::Scs};
use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode};
use essiun_core::time::Tick;

/// CPU memory view with PPB and bit-band mapping.
pub struct CpuBus<'a> {
    /// Memory and peripheral bus.
    pub bus: &'a mut Stm32f411Bus,
    /// System control register block.
    pub scs: &'a mut Scs,
    /// Current CPU privilege for PPB accesses.
    pub privileged: bool,
    mode: CpuAccessMode,
    /// Whether the instruction accessed system control space.
    pub(crate) touched_scs: bool,
    /// Tick at the start of the instruction currently using this bus.
    pub(crate) tick: Tick,
    /// Whether the current instruction reached a peripheral or system register.
    pub(crate) touched_mmio: bool,
}
impl<'a> CpuBus<'a> {
    /// Bind CPU-visible buses for one execution batch.
    pub fn new(bus: &'a mut Stm32f411Bus, scs: &'a mut Scs, privileged: bool) -> Self {
        Self {
            bus,
            scs,
            privileged,
            mode: CpuAccessMode::Current,
            touched_scs: false,
            tick: Tick(0),
            touched_mmio: false,
        }
    }
    fn sync_peripheral_time(&mut self, address: u32) {
        let memory = address < m::FLASH_SIZE
            || (m::FLASH_BASE..m::FLASH_BASE + m::FLASH_SIZE).contains(&address)
            || (m::SRAM_BASE..m::SRAM_BASE + m::SRAM_SIZE).contains(&address)
            || (0x2200_0000..0x2200_0000 + m::SRAM_SIZE * 32).contains(&address);
        if !memory {
            self.touched_mmio = true;
            self.bus.set_now(self.tick);
        }
    }
    fn ppb(&self, address: u32) -> Result<bool, BusError> {
        let ppb = (0xe000_0000..0xe004_0000).contains(&address);
        let privileged = match self.mode {
            CpuAccessMode::Unprivileged => false,
            CpuAccessMode::LazyFp { privileged, .. } => privileged,
            _ => self.privileged,
        };
        if ppb && !privileged {
            return Err(BusError::PrivilegeViolation { address });
        }
        Ok(ppb)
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
    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        self.sync_peripheral_time(address);
        if self.ppb(address)? {
            self.touched_scs = true;
            return match width {
                AccessWidth::Word if address & 3 == 0 => self.scs.read(address),
                AccessWidth::Byte => self.scs.read_lane(address, 1),
                AccessWidth::HalfWord if address & 1 == 0 => self.scs.read_lane(address, 2),
                _ => Err(BusError::Alignment { address, width }),
            };
        }
        if let Some((target, bit)) = Self::alias(address) {
            return self
                .bus
                .read32(&(), target & !3)
                .map(|v| (v >> (((target & 3) * 8) + bit)) & 1);
        }
        match width {
            AccessWidth::Byte => self.bus.read8(&(), address).map(u32::from),
            AccessWidth::HalfWord => self.bus.read16(&(), address).map(u32::from),
            AccessWidth::Word => self.bus.read32(&(), address),
        }
    }
    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        self.sync_peripheral_time(address);
        if self.ppb(address)? {
            self.touched_scs = true;
            return match width {
                AccessWidth::Word if address & 3 == 0 => self.scs.write(address, value),
                AccessWidth::Byte => self.scs.write_lane(address, 1, value),
                AccessWidth::HalfWord if address & 1 == 0 => self.scs.write_lane(address, 2, value),
                _ => Err(BusError::Alignment { address, width }),
            };
        }
        if let Some((target, bit)) = Self::alias(address) {
            let aligned = target & !3;
            let mask = 1 << (((target & 3) * 8) + bit);
            let old = self.bus.read32(&(), aligned)?;
            return self.bus.write32(
                &(),
                aligned,
                (old & !mask) | (if value & 1 != 0 { mask } else { 0 }),
            );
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
        self.read(a, AccessWidth::Word)
    }
    fn fetch16_fast(&self, _: &(), a: u32) -> Option<u16> {
        self.bus.fetch16_fast(&(), a)
    }
    fn set_access_mode(&mut self, mode: CpuAccessMode) -> CpuAccessMode {
        std::mem::replace(&mut self.mode, mode)
    }
    fn probe(&self, _: &(), a: u32, w: AccessWidth, kind: BusAccessKind) -> Result<(), BusError> {
        if self.ppb(a)? {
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
            self.bus.probe(&(), target & !3, AccessWidth::Word, kind)
        } else {
            self.bus.probe(&(), a, w, kind)
        }
    }
}
