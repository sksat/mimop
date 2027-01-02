//! Bus of the exception frames and vector fetches.
//!
//! A stack can lie in every memory of the chip: SRAM, the USB RAM (the USB boot loader of the
//! boot ROM runs there) and the PSRAM behind the QMI. ACCESSCTRL checks these accesses like the
//! loads and stores of the program (§10.6).
use super::riscv::permission_register;
use super::{GlobalMonitor, Master, Peripherals, sysctrl};
use crate::sysexc::security::Origin;
use mimop::bus::{BusAccessor, BusError};
use mimop::time::Tick;
use mimop_rp_common::bus::SimpleBus;

const USB_RAM: std::ops::Range<u32> = sysctrl::USB_DPRAM..sysctrl::USB_DPRAM + 0x1000;

pub(super) struct FrameBus<'a> {
    pub bus: &'a mut SimpleBus,
    pub periph: &'a mut Peripherals,
    pub monitor: &'a mut GlobalMonitor,
    pub wfe_sleeping: &'a mut [bool; 2],
    pub core_id: u32,
    pub tick: Tick,
}

impl FrameBus<'_> {
    /// Whether the access has the Non-secure attribute on the bus.
    fn admit(&self, origin: &Origin, address: u32) -> Result<bool, BusError> {
        let access = &self.periph.sysctrl.rom.accessctrl;
        let non_secure = origin.non_secure || access.forces_non_secure(self.core_id);
        let register = if USB_RAM.contains(&address) {
            Some(0x48)
        } else if non_secure || !access.memories_open() {
            permission_register(address)
        } else {
            None
        };
        if register.is_some_and(|register| {
            !access.core_allowed(register, self.core_id, origin.privileged, non_secure)
        }) || self.periph.sysctrl.clocks.blocked(address)
        {
            return Err(BusError::Refused { address });
        }
        Ok(non_secure)
    }

    fn flash(
        &mut self,
        address: u32,
        write: Option<u32>,
        non_secure: bool,
    ) -> Result<u32, BusError> {
        let error = BusError::Refused { address };
        let qmi = self.periph.qmi.as_mut().ok_or(error.clone())?;
        qmi.begin_access(self.tick.0, self.core_id as usize);
        qmi.transfer_xip::<4>(self.bus, address, write, non_secure)
            .ok_or(error)
    }

    fn observe_write(&mut self, address: u32) {
        let master = Master::Core(self.core_id);
        if self.monitor.observe_write(master, address, 4) != 0 {
            self.wfe_sleeping[1 - self.core_id as usize] = false;
        }
    }
}

/// Exceptions access words. Only the opcode of a fault is read as a halfword.
impl BusAccessor<Origin> for FrameBus<'_> {
    fn read8(&mut self, _: &Origin, address: u32) -> Result<u8, BusError> {
        Err(BusError::Unmapped { address })
    }
    fn read16(&mut self, origin: &Origin, address: u32) -> Result<u16, BusError> {
        let word = self.read32(origin, address & !3)?;
        Ok((word >> (8 * (address & 2))) as u16)
    }
    fn read32(&mut self, origin: &Origin, address: u32) -> Result<u32, BusError> {
        let non_secure = self.admit(origin, address)?;
        if USB_RAM.contains(&address) {
            return self
                .periph
                .sysctrl
                .usb
                .word(address)
                .ok_or(BusError::Unmapped { address });
        }
        let in_flash = address >> 28 == 1;
        if !(in_flash && non_secure)
            && let Some(word) = self.bus.read32_memory(address)
        {
            return Ok(word);
        }
        if in_flash && self.periph.qmi.is_some() {
            return self.flash(address, None, non_secure);
        }
        self.bus.read32(&(), address)
    }
    fn write8(&mut self, _: &Origin, address: u32, _: u8) -> Result<(), BusError> {
        Err(BusError::Unmapped { address })
    }
    fn write16(&mut self, _: &Origin, address: u32, _: u16) -> Result<(), BusError> {
        Err(BusError::Unmapped { address })
    }
    fn write32(&mut self, origin: &Origin, address: u32, value: u32) -> Result<(), BusError> {
        let non_secure = self.admit(origin, address)?;
        if USB_RAM.contains(&address) {
            return self
                .periph
                .sysctrl
                .usb
                .write_word(address, value)
                .then_some(())
                .ok_or(BusError::Unmapped { address });
        }
        if address >> 28 == 1 && self.periph.qmi.is_some() {
            return self.flash(address, Some(value), non_secure).map(|_| ());
        }
        self.bus.write32(&(), address, value)?;
        self.observe_write(address);
        Ok(())
    }
}
