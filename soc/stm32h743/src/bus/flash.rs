use super::*;
use crate::flash_interface::{Error, Write};
impl Stm32h743Bus {
    /// Load a factory-provisioned SCAR value for a physical bank (0 or 1) before execution.
    pub fn provision_secure_area(&mut self, bank: usize, scar: u32) -> bool {
        self.now.0 == 0 && self.flash_if.provision_secure_area(bank, scar)
    }
    pub(crate) fn debug_memory(&self, addr: u32, n: usize) -> bool {
        (0..n).all(|j| {
            addr.checked_add(j as u32).is_some_and(|a| {
                crate::memory_map::window(a, 1).is_none_or(|(window, i)| {
                    window != 0
                        || self.flash_if.options() & 0xff00 == 0xaa00 && !self.flash_if.code_only(i)
                })
            })
        })
    }
    pub(crate) fn debug_visible(&self) -> bool {
        self.flash_if.options() & 0xff00 != 0xcc00
    }
    pub(crate) fn flash_fetch_ready(&self, a: u32) -> bool {
        m::window(a, 4).is_some_and(|(i, index)| i == 0 && self.flash_if.executable(index, 4))
    }
    pub(super) fn flash_write<const CPU: bool>(
        &mut self,
        address: u32,
        write: Write,
    ) -> Result<(), BusError> {
        self.deadline.set(None);
        self.lines_dirty = true;
        match self.flash_if.write(
            &mut self.memory[0],
            self.now,
            self.rcc.clocks().cpu_hz,
            write,
        ) {
            Ok(Some(reason)) => self
                .attention
                .push_op_limit((reason.into(), format!("at {address:#010x}"))),
            Ok(None) => {}
            Err(Error::Key) if CPU => self.flash_if.imprecise = true,
            Err(Error::Key) => return Err(BusError::ReadOnly { address }),
            Err(Error::Unsupported(reason)) => self
                .attention
                .set_unsupported_if_absent(|| format!("unsupported: {reason} at {address:#010x}")),
        }
        if self.break_locks & 8 != 0 {
            self.refresh_ecc_break();
        }
        Ok(())
    }
    pub(super) fn master_allowed(&mut self, a: u32, n: usize, write: bool) -> bool {
        if let Some((0, index)) = m::window(a, n as u32)
            && (write || !self.flash_if.readable(index, n))
        {
            self.attention.set_unsupported_if_absent(|| {
                format!(
                    "unsupported: DMA FLASH {} at {a:#010x}",
                    if write { "write" } else { "busy or ECC error" }
                )
            });
            return false;
        }
        true
    }
}
