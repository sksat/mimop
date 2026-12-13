use super::*;
use crate::memory_map as m;
use essiun_core::board_io::InputError;
use essiun_stm32_mainline::bus::MainlineBus;
impl Stm32l476System {
    fn after_fault(&mut self) {
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
    }
    pub fn inject_reg_xor(&mut self, core: u8, reg: &str, xor: u32) -> Result<(), InputError> {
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
        self.after_fault();
        Ok(())
    }

    pub fn inject_flash_xor(&mut self, addr: u64, xor: u8) -> Result<(), InputError> {
        let cell = addr
            .checked_sub(u64::from(m::FLASH_BASE))
            .and_then(|offset| usize::try_from(offset).ok())
            .and_then(|offset| self.bus.flash.get_mut(offset))
            .filter(|_| xor != 0)
            .ok_or_else(|| InputError::InvalidArgument(format!("flash XOR at {addr:#x}")))?;
        *cell ^= xor;
        self.after_memory_fault();
        Ok(())
    }

    pub fn inject_sram_xor(&mut self, addr: u64, xor: u8) -> Result<(), InputError> {
        let invalid = || InputError::InvalidArgument(format!("SRAM XOR at {addr:#x}"));
        let addr = u32::try_from(addr).map_err(|_| invalid())?;
        let offset = Stm32l476Bus::sram_offset(addr, 1)
            .filter(|_| xor != 0)
            .ok_or_else(invalid)?;
        self.bus.sram[offset] ^= xor;
        self.after_memory_fault();
        Ok(())
    }

    fn after_memory_fault(&mut self) {
        // Flash and SRAM2 each have two executable windows over the same bytes.
        self.cache = DecodeCache::new();
        self.after_fault();
    }
}
