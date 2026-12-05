//! STM32F411 memory and MMIO bus. Unknown peripherals fail visibly; SCS belongs to the CPU.
//! This bus does not decode bit-band aliases at 0x2200_0000 and 0x4200_0000;
//! they belong to Cortex-M4 core integration.
//! AHB and APB sub-word accesses use byte enables: a read selects lanes of the
//! aligned register, and a write changes only selected lanes. This is the
//! deterministic bridge choice until a CPU-specific bus fabric is attached.
//! A sub-word read of a USART register still has that register's read side
//! effects, whichever lane it selects: AMBA APB has no read strobes, so the
//! bridge reads the whole register and selects the lane afterwards.
//! Byte accesses to DBGMCU (RM0383 §23.16), USART (§19.6), and GPIO IDR
//! (§8.4) are accepted as a permissive bridge choice.
use crate::{
    dbgmcu::Dbgmcu,
    flash_interface::FlashInterface,
    gpio::{GpioPort, PortId},
    memory_map as m,
    rcc::{PeripheralBlock, PeripheralId, Rcc},
    usart::{Usart, UsartId},
};
use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use essiun_core::time::Tick;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};

fn access_lanes(address: u32, width: AccessWidth) -> (usize, u32) {
    let byte_count = match width {
        AccessWidth::Byte => 1,
        AccessWidth::HalfWord => 2,
        AccessWidth::Word => 4,
    };
    let low_mask = u32::MAX >> (32 - byte_count * 8);
    (byte_count, low_mask << ((address & 3) * 8))
}

fn read_bytes(bytes: &[u8], offset: usize, count: usize) -> u32 {
    let mut word = [0; 4];
    word[..count].copy_from_slice(&bytes[offset..offset + count]);
    u32::from_le_bytes(word)
}

#[derive(Clone, Copy)]
enum Target {
    Flash(usize),
    Sram(usize),
    Rcc(u32),
    FlashIf(u32),
    Gpio(usize, u32),
    Usart(usize, u32),
    Dbg(u32),
}

/// Owns flash, SRAM, and the modelled STM32F411 peripheral banks.
pub struct Stm32f411Bus {
    flash: Vec<u8>,
    sram: Vec<u8>,
    rcc: Rcc,
    flash_if: FlashInterface,
    gpio: [GpioPort; 6],
    usart: [Usart; 3],
    dbg: Dbgmcu,
    now: Tick,
    reset: HashSet<PeripheralId>,
}

/// Mutable RCC view that propagates clock and reset changes when released.
pub struct RccGuard<'a> {
    bus: &'a mut Stm32f411Bus,
}

impl RccGuard<'_> {
    /// Write RCC register lanes and apply clock and reset effects immediately.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        self.bus.rcc.write(offset, value, lanes);
        self.bus.refresh_rcc();
    }
}

impl Deref for RccGuard<'_> {
    type Target = Rcc;
    fn deref(&self) -> &Rcc {
        &self.bus.rcc
    }
}

impl DerefMut for RccGuard<'_> {
    fn deref_mut(&mut self) -> &mut Rcc {
        &mut self.bus.rcc
    }
}

impl Drop for RccGuard<'_> {
    fn drop(&mut self) {
        self.bus.refresh_rcc();
    }
}

impl Stm32f411Bus {
    /// Construct an erased-flash, zero-SRAM machine with optional HSE.
    pub fn new(hse_hz: Option<u32>) -> Self {
        let mut bus = Self {
            flash: vec![0xff; m::FLASH_SIZE as usize],
            sram: vec![0; m::SRAM_SIZE as usize],
            rcc: Rcc::new(hse_hz),
            flash_if: FlashInterface::new(),
            gpio: [
                GpioPort::new(PortId::A),
                GpioPort::new(PortId::B),
                GpioPort::new(PortId::C),
                GpioPort::new(PortId::D),
                GpioPort::new(PortId::E),
                GpioPort::new(PortId::H),
            ],
            usart: std::array::from_fn(|_| Usart::new()),
            dbg: Dbgmcu::new(),
            now: Tick(0),
            reset: HashSet::new(),
        };
        bus.refresh_rcc();
        bus
    }

    /// Load firmware bytes relative to main flash base.
    pub fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.flash[offset..offset + bytes.len()].copy_from_slice(bytes)
    }

    /// Advance virtual HCLK time and service due serial events; rewinds are ignored.
    pub fn set_now(&mut self, now: Tick) {
        if now < self.now {
            return;
        }
        self.now = now;
        for usart in &mut self.usart {
            usart.sync(now)
        }
    }

    /// First pending serial event.
    pub fn next_event(&self) -> Option<Tick> {
        self.usart.iter().filter_map(Usart::next_event).min()
    }

    /// Inspect a GPIO port.
    pub fn gpio(&self, id: PortId) -> &GpioPort {
        &self.gpio[id.index()]
    }

    /// Mutably access GPIO pad hooks or registers.
    pub fn gpio_mut(&mut self, id: PortId) -> &mut GpioPort {
        &mut self.gpio[id.index()]
    }

    /// Inspect a USART.
    pub fn usart(&self, id: UsartId) -> &Usart {
        &self.usart[id.index()]
    }

    /// Drain output or inject input on a USART.
    pub fn usart_mut(&mut self, id: UsartId) -> &mut Usart {
        &mut self.usart[id.index()]
    }

    /// Inspect RCC.
    pub fn rcc(&self) -> &Rcc {
        &self.rcc
    }

    /// Mutably access RCC; reset and APB clock effects apply when the guard is dropped.
    pub fn rcc_mut(&mut self) -> RccGuard<'_> {
        RccGuard { bus: self }
    }

    /// Inspect flash control state.
    pub fn flash_interface(&self) -> &FlashInterface {
        &self.flash_if
    }

    fn decode(address: u32) -> Option<Target> {
        if address < m::FLASH_SIZE {
            return Some(Target::Flash(address as usize));
        }
        if (m::FLASH_BASE..m::FLASH_BASE + m::FLASH_SIZE).contains(&address) {
            return Some(Target::Flash((address - m::FLASH_BASE) as usize));
        }
        if (m::SRAM_BASE..m::SRAM_BASE + m::SRAM_SIZE).contains(&address) {
            return Some(Target::Sram((address - m::SRAM_BASE) as usize));
        }
        for (index, port) in PortId::ALL.iter().enumerate() {
            let base = port.base();
            if address >= base && address < base + 0x400 {
                return Some(Target::Gpio(index, address - base));
            }
        }
        for (index, usart) in UsartId::ALL.iter().enumerate() {
            let base = usart.base();
            if address >= base && address < base + 0x400 {
                return Some(Target::Usart(index, address - base));
            }
        }
        if (m::RCC_BASE..m::RCC_BASE + 0x400).contains(&address) {
            return Some(Target::Rcc(address - m::RCC_BASE));
        }
        if (m::FLASH_INTERFACE_BASE..m::FLASH_INTERFACE_BASE + 0x400).contains(&address) {
            return Some(Target::FlashIf(address - m::FLASH_INTERFACE_BASE));
        }
        if (m::DBGMCU_BASE..m::DBGMCU_BASE + 0x10).contains(&address) {
            return Some(Target::Dbg(address - m::DBGMCU_BASE));
        }
        None
    }

    fn check(&self, address: u32, width: AccessWidth) -> Result<Target, BusError> {
        let (len, _) = access_lanes(address, width);
        let len = len as u32;
        if !address.is_multiple_of(len) {
            return Err(BusError::Alignment { address, width });
        }
        let target = Self::decode(address).ok_or(BusError::Unmapped { address })?;
        if Self::decode(address + len - 1).is_none() {
            return Err(BusError::Unmapped { address });
        }
        Ok(target)
    }

    fn id(target: Target) -> Option<PeripheralId> {
        match target {
            Target::Gpio(index, _) => Some(PortId::ALL[index].peripheral_id()),
            Target::Usart(index, _) => Some(UsartId::ALL[index].peripheral_id()),
            _ => None,
        }
    }

    fn enabled(&self, target: Target) -> bool {
        Self::id(target).is_none_or(|id| self.rcc.clock_enabled(id) && !self.rcc.in_reset(id))
    }

    fn refresh_rcc(&mut self) {
        let clocks = self.rcc.clocks();
        for id in PeripheralId::ALL {
            let on = self.rcc.in_reset(id);
            if on && !self.reset.contains(&id) {
                match id.block() {
                    PeripheralBlock::Gpio(port) => self.gpio[port.index()].reset_registers(port),
                    PeripheralBlock::Usart(usart) => self.usart[usart.index()].reset(),
                }
            }
            if on {
                self.reset.insert(id);
            } else {
                self.reset.remove(&id);
            }
        }
        for (index, usart) in self.usart.iter_mut().enumerate() {
            let id = UsartId::ALL[index].peripheral_id();
            if !self.rcc.clock_enabled(id) || self.rcc.in_reset(id) {
                usart.set_clock_enabled(false, self.now);
            }
        }
        self.usart[0].set_apb_divider(clocks.apb2_div, self.now);
        self.usart[1].set_apb_divider(clocks.apb1_div, self.now);
        self.usart[2].set_apb_divider(clocks.apb2_div, self.now);
        for (index, usart) in self.usart.iter_mut().enumerate() {
            let id = UsartId::ALL[index].peripheral_id();
            usart.set_clock_enabled(
                self.rcc.clock_enabled(id) && !self.rcc.in_reset(id),
                self.now,
            );
        }
    }

    fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let target = self.check(address, width)?;
        let (byte_count, lanes) = access_lanes(address, width);
        let word = match target {
            Target::Flash(index) => return Ok(read_bytes(&self.flash, index, byte_count)),
            Target::Sram(index) => return Ok(read_bytes(&self.sram, index, byte_count)),
            _ if !self.enabled(target) => 0,
            Target::Rcc(offset) => self.rcc.read(offset & !3),
            Target::FlashIf(offset) => self.flash_if.read(offset & !3),
            Target::Gpio(index, offset) => self.gpio[index].read_lanes(offset & !3, lanes),
            Target::Usart(index, offset) => self.usart[index].read(offset & !3, self.now),
            Target::Dbg(offset) => self.dbg.read(offset & !3),
        };
        Ok((word & lanes) >> ((address & 3) * 8))
    }

    fn write(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        let target = self.check(address, width)?;
        let (byte_count, lanes) = access_lanes(address, width);
        match target {
            Target::Flash(_) => {
                self.flash_if.set_pgserr();
                return Ok(());
            }
            Target::Sram(index) => {
                self.sram[index..index + byte_count]
                    .copy_from_slice(&value.to_le_bytes()[..byte_count]);
                return Ok(());
            }
            _ => {}
        }
        if !self.enabled(target) {
            return Ok(());
        }
        let shift = (address & 3) * 8;
        let value = value << shift;
        match target {
            Target::Rcc(offset) => {
                self.rcc.write(offset & !3, value, lanes);
                self.refresh_rcc();
            }
            Target::FlashIf(offset) => self.flash_if.write(offset & !3, value, lanes),
            Target::Gpio(index, offset) => self.gpio[index].write(offset & !3, value, lanes),
            Target::Usart(index, offset) => {
                self.usart[index].write(offset & !3, value, lanes, self.now)
            }
            Target::Dbg(offset) => self.dbg.write(offset & !3, value, lanes),
            _ => {}
        }
        Ok(())
    }
}

impl BusAccessor<()> for Stm32f411Bus {
    fn read8(&mut self, _: &(), address: u32) -> Result<u8, BusError> {
        self.read(address, AccessWidth::Byte)
            .map(|value| value as u8)
    }

    fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        self.read(address, AccessWidth::HalfWord)
            .map(|value| value as u16)
    }

    fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
        self.read(address, AccessWidth::Word)
    }

    fn write8(&mut self, _: &(), address: u32, value: u8) -> Result<(), BusError> {
        self.write(address, AccessWidth::Byte, value as u32)
    }

    fn write16(&mut self, _: &(), address: u32, value: u16) -> Result<(), BusError> {
        self.write(address, AccessWidth::HalfWord, value as u32)
    }

    fn write32(&mut self, _: &(), address: u32, value: u32) -> Result<(), BusError> {
        self.write(address, AccessWidth::Word, value)
    }

    fn probe(
        &self,
        _: &(),
        address: u32,
        width: AccessWidth,
        _: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(address, width).map(|_| ())
    }
}
