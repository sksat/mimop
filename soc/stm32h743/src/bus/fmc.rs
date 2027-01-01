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
    /// Resolve a saved attachment against the devices in the restored machine.
    pub fn memory_image(&self, kind: &str, bank: usize) -> Option<&[u8]> {
        match kind {
            "sram" | "nor" => {
                let device = self.external.get(bank.checked_sub(1)?)?.as_ref()?;
                (device.is_nor() == (kind == "nor")).then(|| device.bytes())
            }
            "nand" if bank == 1 => self.nand_image(),
            "sdram" => self.sdram_image(bank),
            _ => None,
        }
    }

    pub(super) fn fmc_register(
        &mut self,
        off: u32,
        v: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        if off == 0x84 {
            self.fmc_line_dirty = true;
            self.lines_dirty = true;
        }
        if matches!(off, 0x150 | 0x154) && self.sdram.iter().any(Option::is_some) {
            if self.fmc.read(0).unwrap() >> 31 == 0 {
                return Err("disabled FMC controller");
            }
            let ratio = self.rcc.memory_ratio(0)?.ok_or("FMC kernel clock")?;
            self.deadline.set(None);
            self.fmc_line_dirty = true;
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
            self.fmc.write_connected(off, v, lanes)?;
        } else {
            self.fmc.write(off, v, lanes)?;
        }
        if off == 0 {
            self.refresh_memory_mode();
        }
        Ok(())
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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct NandDevice {
    chip: mimop::components::parallel::Nand,
    delays: [u64; 3],
    pending: Option<(u64, u8)>,
    status: bool,
}

impl NandDevice {
    pub(super) fn valid(&self) -> bool {
        self.chip.valid()
            && self
                .pending
                .is_none_or(|(_, cmd)| matches!(cmd, 0x30 | 0x10 | 0xd0))
    }
    pub(super) fn deadline(&self) -> Option<Tick> {
        self.pending.map(|(at, _)| Tick(at))
    }
    fn cycle(&mut self, now: u64, section: u32, byte: Option<u8>) -> Result<u8, &'static str> {
        if section == 1 && byte == Some(0x70) {
            self.status = true;
            return Ok(0);
        }
        if self.status && section == 0 && byte.is_none() {
            return Ok(if self.pending.is_some() { 0x80 } else { 0xc0 });
        }
        if section == 1 && byte == Some(0xff) {
            self.pending = None;
        }
        if self.pending.is_some() {
            return Err("NAND access while busy");
        }
        if section == 1
            && let Some(cmd) = byte
        {
            self.status = false;
            let delay = match cmd {
                0x30 => self.delays[0],
                0x10 => self.delays[1],
                0xd0 => self.delays[2],
                _ => 0,
            };
            if delay != 0 {
                self.pending = Some((now.saturating_add(delay), cmd));
                return Ok(0);
            }
        }
        self.chip.cycle(section, byte)
    }
}

impl Stm32h743Bus {
    fn nand_edge(&mut self, ready: bool) {
        self.deadline.set(None);
        if self.rcc.fmc_enabled() && self.af12(103) && self.fmc.read(0x80).unwrap() & 4 != 0 {
            let flags = if ready { 3 } else { 4 };
            self.fmc.write(0x84, flags, flags).unwrap();
            self.fmc_line_dirty = true;
            self.lines_dirty = true;
        }
    }
    pub(super) fn complete_nand(&mut self, now: Tick) {
        let Some(nand) = self.nand.as_mut() else {
            return;
        };
        if let Some((at, cmd)) = nand.pending
            && at <= now.0
        {
            nand.pending = None;
            if let Err(reason) = nand.chip.cycle(1, Some(cmd)) {
                self.attention
                    .set_unsupported(format!("unsupported STM32H7 FMC {reason}"));
            }
            self.nand_edge(true);
        }
    }

    pub fn attach_nand(&mut self, image: Vec<u8>) -> Result<(), &'static str> {
        self.attach_timed_nand(image, 0, 0, 0)
    }

    /// Busy intervals are device inputs in virtual ticks. PG7 carries R/B# to FMC_INT.
    pub fn attach_timed_nand(
        &mut self,
        image: Vec<u8>,
        read: u64,
        program: u64,
        erase: u64,
    ) -> Result<(), &'static str> {
        if self.nand.is_some() {
            return Err("NAND already attached");
        }
        self.nand = Some(Box::new(NandDevice {
            chip: mimop::components::parallel::Nand::new(image)?,
            delays: [read, program, erase],
            pending: None,
            status: false,
        }));
        Ok(())
    }
    pub fn nand_image(&self) -> Option<&[u8]> {
        Some(self.nand.as_ref()?.chip.bytes())
    }
    pub(super) fn probe_fmc(
        &self,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if !address.is_multiple_of(mimop::bus::width_bytes(width)) {
            return Err(BusError::Alignment { address, width });
        }
        let control = self.fmc.read(0).unwrap();
        if !self.rcc.fmc_enabled() || control >> 31 == 0 {
            return Err(BusError::Unmapped { address });
        }
        if address >> 28 == 8 {
            return self.probe_nand(address);
        }
        let map = control >> 24 & 3;
        let write = (kind == BusAccessKind::Write).then_some(0);
        if address >> 28 == if map == 1 { 12 } else { 6 } {
            self.parallel_bank(address, write)?;
        } else {
            self.sd_bank(address, write, map)?;
        }
        Ok(())
    }

    fn probe_nand(&self, address: u32) -> Result<(), BusError> {
        let pcr = self.fmc.read(0x80).unwrap();
        let fault = || BusError::Unmapped { address };
        if self.nand.is_none()
            || address & 0x4000000 != 0
            || pcr & 4 == 0
            || pcr >> 4 & 3 > 1
            || pcr >> 17 & 7 > 5
            || ![52, 53, 59, 60, 105].into_iter().all(|p| self.af12(p))
            || !DATA[..8 << (pcr >> 4 & 1)].iter().all(|&p| self.af12(p))
        {
            return Err(fault());
        }
        Ok(())
    }

    fn nand_access(
        &mut self,
        address: u32,
        width: AccessWidth,
        write: Option<u32>,
    ) -> Result<u32, BusError> {
        self.probe_nand(address)?;
        let fault = || BusError::Unmapped { address };
        let section = address >> 16 & 3;
        let n = if section == 0 {
            mimop::bus::width_bytes(width)
        } else {
            1
        };
        let mut value = 0;
        for i in 0..n {
            let byte = write.map(|v| (v >> (8 * i)) as u8);
            let nand = self.nand.as_mut().ok_or_else(fault)?;
            let busy = nand.pending.is_some();
            let read = nand.cycle(self.now.0, section, byte).map_err(|e| {
                self.attention
                    .set_unsupported(format!("unsupported STM32H7 FMC {e}"));
                fault()
            })?;
            if busy != nand.pending.is_some() {
                self.nand_edge(busy);
            }
            if section == 0 && !self.nand.as_ref().unwrap().status {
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
    // RM0433 §§22.7.4–6. Treat one CPU request as one transaction, without arbitration.
    pub(super) fn wait_fmc(&mut self, address: u32, n: u32, write: bool) {
        let control = self.fmc.read(0).unwrap();
        if address >> 28 != if control >> 24 & 3 == 1 { 12 } else { 6 } {
            return;
        }
        let reg = (address >> 26 & 3) * 8;
        let bcr = self.fmc.read(reg).unwrap();
        let bytes = 1 << (bcr >> 4 & 3);
        let beats = n.div_ceil(bytes);
        let sync = bcr & 256 != 0 && (!write || bcr & (1 << 19) != 0);
        let extended = bcr & (1 << 14) != 0;
        let timing = self
            .fmc
            .read(reg + if write && extended && !sync { 0x104 } else { 4 })
            .unwrap();
        let cycles = if sync {
            let clock = if control & (1 << 20) != 0 {
                self.fmc.read(4).unwrap()
            } else {
                timing
            };
            let div = (1 + (clock >> 20 & 15)).max(bytes / n);
            (1 + (timing >> 24 & 15) + 2 + beats) * div
        } else {
            let held = bcr & 2 != 0 || extended && timing >> 28 == 3;
            let hold = if held { timing >> 4 & 15 } else { 0 };
            let turn = if held {
                timing >> 16 & 15
            } else {
                u32::from(!write)
            };
            ((timing & 15) + hold + (timing >> 8 & 255) + u32::from(write)) * beats
                + (beats - 1) * turn
        };
        let Ok(Some((num, den))) = self.rcc.memory_ratio(0) else {
            self.attention
                .set_unsupported("FMC kernel clock unavailable".into());
            return;
        };
        let ticks = (u64::from(cycles) * num).div_ceil(den).max(1);
        let previous = self.flash_if.replace_stall(0);
        let start = if previous == 0 {
            self.now.0
        } else {
            previous.saturating_add(1)
        };
        self.flash_if.replace_stall(start.saturating_add(ticks - 1));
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
        let held = mux || bcr & (1 << 14) != 0 && timing >> 28 == 3;
        let clock = if self.fmc.read(0).unwrap() & (1 << 20) != 0 {
            self.fmc.read(4).unwrap()
        } else {
            timing
        };
        if bcr & 1 == 0
            || bytes > 4
            || bytes == 4
                && (self.package != crate::Package::Tfbga240 || !self.af12(132) || !self.af12(133))
            || kind == 3
            || (kind == 2) != nor
            || nor && bcr & 64 == 0
            || write.is_some() && bcr & 4096 == 0
            || burst && (clock >> 20 & 15 == 0 || !self.af12(51))
            || !burst
                && (timing >> 8 & 255 == 0
                    || (held || kind == 1) && timing & 15 == 0
                    || held && timing >> 4 & 15 == 0)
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
