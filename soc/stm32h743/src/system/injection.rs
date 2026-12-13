use super::*;
impl Stm32h743System {
    pub fn inject_reg_xor(
        &mut self,
        core: u8,
        reg: &str,
        xor: u32,
    ) -> Result<(), essiun_core::board_io::InputError> {
        use essiun_core::board_io::InputError;
        let mask = essiun_core::fault::register_xor_mask(reg, false)
            .ok_or_else(|| InputError::InvalidArgument(format!("register {reg}")))?;
        if core != 0 || xor == 0 || xor & !mask != 0 {
            return Err(InputError::InvalidArgument(format!(
                "register XOR {reg} on core {core}"
            )));
        }
        // Input events occur after a completed instruction, including any exception transition.
        let regs = &mut self.cpu.reg;
        match reg {
            "sp" => {
                let value = regs.sp() ^ xor;
                regs.set_sp(value);
            }
            "lr" => regs.r[14] ^= xor,
            "pc" => regs.r[15] ^= xor,
            "xpsr" => {
                let value = regs.xpsr() ^ xor;
                regs.restore_xpsr(value);
            }
            _ => {
                let n: usize = reg[1..]
                    .parse()
                    .map_err(|_| InputError::InvalidArgument(format!("register {reg}")))?;
                regs.r[n] ^= xor;
            }
        }
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
        Ok(())
    }

    pub fn inject_flash_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), essiun_core::board_io::InputError> {
        use essiun_core::board_io::InputError;
        if xor == 0
            || addr < 0x0800_0000
            || addr - 0x0800_0000 >= u64::from(crate::memory_map::FLASH_SIZE)
        {
            return Err(InputError::InvalidArgument(format!(
                "flash XOR at {addr:#x}"
            )));
        }
        let addr = addr as u32;
        let value = self
            .bus
            .peek(addr, 1)
            .ok_or_else(|| InputError::InvalidArgument(format!("flash address {addr:#x}")))?
            as u8
            ^ xor;
        self.bus.load_flash((addr - 0x0800_0000) as usize, &[value]);
        self.cache = DecodeCache::new();
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
        Ok(())
    }
    /// The contiguous fault target is DTCM. Explicit addresses can select any RAM window.
    pub const SRAM_FAULT_BASE: u64 = Stm32h743Bus::SRAM_BASE as u64;
    pub const SRAM_FAULT_LEN: u64 = Stm32h743Bus::SRAM_SIZE as u64;

    /// DTCM is the default target. Explicit addresses use the same windows as the bus.
    pub fn sram_fault_regions() -> Vec<essiun_core::fault::MemRegion> {
        use crate::memory_map::WINDOWS;
        [
            (2, "DTCM"),
            (1, "ITCM"),
            (3, "AXI SRAM"),
            (4, "SRAM1"),
            (5, "SRAM2"),
            (6, "SRAM3"),
            (7, "SRAM4"),
            (8, "Backup SRAM"),
        ]
        .into_iter()
        .map(|(index, name)| {
            let (base, len) = WINDOWS[index];
            essiun_core::fault::MemRegion {
                name: name.into(),
                base: base.into(),
                len: len.into(),
            }
        })
        .collect()
    }

    pub fn inject_sram_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), essiun_core::board_io::InputError> {
        use essiun_core::board_io::InputError;
        use essiun_core::bus::BusAccessor;
        if u32::try_from(addr)
            .ok()
            .and_then(|a| crate::memory_map::window(a, 1))
            .is_none_or(|(i, _)| i == 0)
            || xor == 0
        {
            return Err(InputError::InvalidArgument(format!(
                "SRAM XOR at {addr:#x}"
            )));
        }
        let addr = addr as u32;
        let value = self
            .bus
            .peek(addr, 1)
            .ok_or_else(|| InputError::InvalidArgument(format!("SRAM address {addr:#x}")))?
            as u8
            ^ xor;
        self.bus
            .write8(&(), addr, value)
            .map_err(|e| InputError::InvalidArgument(format!("{e:?}")))?;
        self.cache = DecodeCache::new();
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
        Ok(())
    }
}
