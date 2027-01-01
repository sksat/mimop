use super::*;
pub use mimop::components::parallel::ExternalMemory;
pub use mimop_stm32_common::ip::fmc::Fmc;

// STM32H743ZITx, STM32H753ZITx and STM32H743XIHx. Fixed AF12 harness, PF0..5 and PF12..15 carry A0..9.
const DATA: [usize; 32] = [
    62, 63, 48, 49, 71, 72, 73, 74, 75, 76, 77, 78, 79, 56, 57, 58, 120, 121, 122, 123, 124, 125,
    126, 127, 128, 129, 130, 131, 134, 135, 137, 138,
];
const ADDR: [usize; 26] = [
    80, 81, 82, 83, 84, 85, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 59, 60, 61, 67, 68, 69, 70,
    66, 109, 110,
];

impl Stm32h743Bus {
    /// Attach to one-based NE1..NE4. Images remain owned by the bus.
    pub fn attach_fmc(&mut self, bank: usize, device: ExternalMemory) -> Result<(), &'static str> {
        if !(1..=4).contains(&bank) || !device.valid() {
            return Err("invalid FMC bank or image size");
        }
        let slot = &mut self.external[bank - 1];
        if slot.is_some() {
            return Err("FMC bank already occupied");
        }
        *slot = Some(device);
        Ok(())
    }
    pub fn fmc_image(&self, bank: usize) -> Option<&[u8]> {
        Some(self.external.get(bank.checked_sub(1)?)?.as_ref()?.bytes())
    }
    pub(super) fn fmc_register(
        &mut self,
        off: u32,
        v: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        if matches!(off, 0x150 | 0x154) && self.sdram.iter().any(Option::is_some) {
            if self.fmc.read(0).unwrap() >> 31 == 0 {
                return Err("disabled FMC controller");
            }
            let ratio = self.rcc.memory_ratio(0)?.ok_or("FMC kernel clock")?;
            self.deadline.set(None);
            self.lines_dirty = true;
            return self.sd.write(
                &mut self.fmc,
                off,
                v,
                lanes,
                self.now.0,
                ratio,
                self.rcc.clocks().cpu_hz,
                self.sdram.each_ref().map(Option::is_some),
            );
        }
        if (self.sdram.iter().any(Option::is_some)
            || self.external.iter().any(Option::is_some)
            || self.nand.is_some())
            && (off <= 0x1c || off == 0x80 && self.nand.is_some())
        {
            self.fmc.write_connected(off, v, lanes)
        } else {
            self.fmc.write(off, v, lanes)
        }
    }
    fn af12(&self, p: usize) -> bool {
        Self::pad_alternate(&self.gpio[p / 16], p % 16, 12)
    }
    #[inline(never)]
    pub(super) fn external_access(
        &mut self,
        address: u32,
        width: AccessWidth,
        write: Option<u32>,
    ) -> Result<u32, BusError> {
        let fault = BusError::Unmapped { address };
        let control = self.fmc.read(0).unwrap();
        if address >> 28 == 8 && self.rcc.fmc_enabled() && control >> 31 != 0 {
            return self.nand_access(address, width, write);
        }
        let map = control >> 24 & 3;
        if !self.rcc.fmc_enabled() || control >> 31 == 0 || map == 3 {
            return Err(fault);
        }
        if address >> 28 != if map == 1 { 12 } else { 6 } {
            return self.sd_access(address, width, write, map);
        }
        let (bank, bytes) = self.parallel_bank(address, write)?;
        let n = mimop::bus::width_bytes(width) as usize;
        self.external[bank]
            .as_mut()
            .unwrap()
            .access(address as usize & 0x3ffffff, n, bytes, write)
            .map_err(|reason| {
                self.attention
                    .set_unsupported(format!("unsupported STM32H7 FMC {reason}"));
                fault
            })
    }
}

impl Stm32h743Bus {
    pub fn attach_nand(&mut self, image: Vec<u8>) -> Result<(), &'static str> {
        if self.nand.is_some() {
            return Err("NAND already attached");
        }
        self.nand = Some(Box::new(mimop::components::parallel::Nand::new(image)?));
        Ok(())
    }
    pub fn nand_image(&self) -> Option<&[u8]> {
        Some(self.nand.as_ref()?.bytes())
    }
    fn nand_access(
        &mut self,
        address: u32,
        width: AccessWidth,
        write: Option<u32>,
    ) -> Result<u32, BusError> {
        let pcr = self.fmc.read(0x80).unwrap();
        let fault = || BusError::Unmapped { address };
        if address & 0x4000000 != 0
            || pcr & 4 == 0
            || pcr >> 4 & 3 > 1
            || pcr >> 17 & 7 > 5
            || ![52, 53, 59, 60, 105].into_iter().all(|p| self.af12(p))
            || !DATA[..8 << (pcr >> 4 & 1)].iter().all(|&p| self.af12(p))
        {
            return Err(fault());
        }
        let section = address >> 16 & 3;
        let n = if section == 0 {
            mimop::bus::width_bytes(width)
        } else {
            1
        };
        let mut value = 0;
        for i in 0..n {
            let byte = write.map(|v| (v >> (8 * i)) as u8);
            let read = self
                .nand
                .as_mut()
                .ok_or_else(fault)?
                .cycle(section, byte)
                .map_err(|e| {
                    self.attention
                        .set_unsupported(format!("unsupported STM32H7 FMC {e}"));
                    fault()
                })?;
            if section == 0 {
                self.fmc.nand_data(byte.unwrap_or(read));
            }
            value |= u32::from(read) << (8 * i);
        }
        Ok(value)
    }
}

impl Stm32h743Bus {
    pub fn attach_sdram(&mut self, bank: usize, image: Vec<u8>) -> Result<(), &'static str> {
        if !(1..=2).contains(&bank)
            || !image.len().is_power_of_two()
            || !(1 << 20..=1 << 28).contains(&image.len())
        {
            return Err("invalid SDRAM bank or image size");
        }
        let slot = &mut self.sdram[bank - 1];
        if slot.is_some() {
            return Err("SDRAM bank already attached");
        }
        *slot = Some(image);
        Ok(())
    }
    pub fn sdram_image(&self, bank: usize) -> Option<&[u8]> {
        self.sdram.get(bank.checked_sub(1)?)?.as_deref()
    }
    fn parallel_bank(&self, address: u32, write: Option<u32>) -> Result<(usize, usize), BusError> {
        let fault = BusError::Unmapped { address };
        let bank = (address >> 26 & 3) as usize;
        let Some(device) = &self.external[bank] else {
            return Err(fault);
        };
        let reg = bank as u32 * 8;
        let bcr = self.fmc.read(reg).unwrap();
        let nor = device.is_nor();
        let bytes = 1usize << (bcr >> 4 & 3);
        let mux = bcr & 2 != 0;
        let burst = bcr & 256 != 0 && (write.is_none() || bcr & (1 << 19) != 0);
        let extended = write.is_some() && bcr & (1 << 14) != 0;
        let timing = self
            .fmc
            .read(if extended && !burst {
                reg + 0x104
            } else {
                reg + 4
            })
            .unwrap();
        let kind = bcr >> 2 & 3;
        if bcr & 1 == 0
            || bytes > 4
            || bytes == 4
                && (self.package != crate::Package::Tfbga240 || !self.af12(132) || !self.af12(133))
            || kind == 3
            || (kind == 2) != nor
            || nor && bcr & 64 == 0
            || write.is_some() && bcr & 4096 == 0
            || burst && (timing >> 20 & 15 == 0 || !self.af12(51))
            || !burst
                && (timing >> 8 & 255 == 0
                    || (mux || kind == 1 || timing >> 28 == 3) && timing & 15 == 0)
            || !self.af12([55, 105, 106, 108][bank])
            || !self.af12(if write.is_some() { 53 } else { 52 })
            || mux && !self.af12(23)
            || !DATA[..bytes * 8].iter().all(|&p| self.af12(p))
            || bytes >= 2 && !nor && (!self.af12(64) || !self.af12(65))
        {
            return Err(fault);
        }
        let lines = (device.bytes().len() / bytes).ilog2() as usize;
        if !ADDR[..lines]
            .iter()
            .skip(if mux { (bytes * 8).min(16) } else { 0 })
            .all(|&p| self.af12(p))
        {
            return Err(fault);
        }
        Ok((bank, bytes))
    }
    pub(super) fn cacheable_fmc(&self, address: u32, write: Option<u32>) -> bool {
        let control = self.fmc.read(0).unwrap();
        let map = control >> 24 & 3;
        if !self.rcc.fmc_enabled() || control >> 31 == 0 || map == 3 {
            return false;
        }
        if address >> 28 == if map == 1 { 12 } else { 6 } {
            self.parallel_bank(address, write).is_ok_and(|(i, _)| {
                let device = self.external[i].as_ref().unwrap();
                device.bytes().len() >= 32 && (write.is_none() || !device.is_nor())
            })
        } else {
            self.sd_bank(address, write, map).is_ok()
        }
    }

    pub(super) fn peek_external(&self, address: u32, n: usize) -> Option<u32> {
        let control = self.fmc.read(0)?;
        let map = control >> 24 & 3;
        if !self.rcc.fmc_enabled() || control >> 31 == 0 || map == 3 || !(1..=4).contains(&n) {
            return None;
        }
        let (data, at) = if address >> 28 == if map == 1 { 12 } else { 6 } {
            let (bank, _) = self.parallel_bank(address, None).ok()?;
            let data = self.external[bank].as_ref()?.bytes();
            (data, address as usize & (data.len() - 1))
        } else {
            let (i, at) = self.sd_bank(address, None, map).ok()?;
            (self.sdram[i].as_deref()?, at)
        };
        (at + n <= data.len()).then(|| read_bytes(data, at, n))
    }
    fn sd_access(
        &mut self,
        address: u32,
        width: AccessWidth,
        write: Option<u32>,
        map: u32,
    ) -> Result<u32, BusError> {
        let (i, at) = self.sd_bank(address, write, map)?;
        let n = mimop::bus::width_bytes(width) as usize;
        let data = self.sdram[i].as_mut().unwrap();
        if let Some(v) = write {
            data[at..at + n].copy_from_slice(&v.to_le_bytes()[..n]);
        }
        Ok(read_bytes(data, at, n))
    }
}

impl Stm32h743Bus {
    pub(crate) fn detach_memory(&mut self) {
        self.external = Default::default();
        self.nand = None;
        self.sdram = Default::default();
        self.sd = Default::default();
    }
}
impl Stm32h743Bus {
    fn sd_bank(
        &self,
        address: u32,
        write: Option<u32>,
        map: u32,
    ) -> Result<(usize, usize), BusError> {
        let fault = BusError::Unmapped { address };
        let i = match (address >> 28, map) {
            (6, 1) | (7, 0) | (12, 0 | 2) => 0,
            (7, 1 | 2) | (13, _) => 1,
            _ => return Err(fault),
        };
        let cfg = self.fmc.read(0x140 + 4 * i as u32).unwrap();
        let rows = 11 + (cfg >> 2 & 3) as usize;
        let bytes = 1usize << (cfg >> 4 & 3);
        let banks = 1 + (cfg >> 6 & 1) as usize;
        let size = bytes << (rows + 8 + (cfg & 3) as usize + banks);
        if rows > 13
            || bytes > 4
            || bytes == 4
                && (self.package != crate::Package::Tfbga240 || !self.af12(132) || !self.af12(133))
            || self.sdram[i].as_ref().is_none_or(|v| v.len() != size)
            || !self.sd.accessible(i, self.now.0, &self.fmc)
            || write.is_some() && cfg & 512 != 0
            || ![32, 91, 104, 111, 100, 64]
                .into_iter()
                .all(|p| self.af12(p))
            || !self.af12([36, 22][i])
            || !self.af12([37, 21][i])
            || banks == 2 && !self.af12(101)
            || bytes >= 2 && !self.af12(65)
            || !DATA[..bytes * 8]
                .iter()
                .chain(&ADDR[..rows])
                .all(|&p| self.af12(p))
        {
            return Err(fault);
        }
        let at = address as usize & (size - 1);
        Ok((i, at))
    }
}
