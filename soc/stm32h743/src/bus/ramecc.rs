use super::*;
pub use mimop_stm32_common::ip::ramecc::{RamError, Ramecc};
pub(super) const COUNTS: [usize; 3] = [5, 5, 2];

impl Stm32h743Bus {
    /// Report a diagnostic without corrupting RAM. Returns false outside mapped RAM.
    pub fn report_ram_error(&mut self, address: u32, error: RamError) -> bool {
        let Some((bank, offset)) = m::window(address, 1) else {
            return false;
        };
        // RM0433 §3.3.3 Table 11. DTCM alternates 32-bit ports.
        let (domain, index, word, width) = match bank {
            1 => (0, 1, offset / 8, 8),
            m::DTCM => (0, 2 + (offset / 4) % 2, offset / 8, 4),
            m::AXI_SRAM => (0, 0, offset / 8, 8),
            4 => (1, offset >> 16, (offset & 0xffff) / 4, 4),
            5 | 6 => (2, bank - 5, offset / 4, 4),
            _ => return false,
        };
        let at = offset / width * width;
        let mem = &self.memory[bank];
        let data = [
            read_bytes(mem, at, 4),
            if width == 8 {
                read_bytes(mem, at + 4, 4)
            } else {
                0
            },
        ];
        self.ramecc[domain].report(index, word as u32, data, error);
        self.refresh_ramecc();
        true
    }
    pub(super) fn refresh_ramecc(&mut self) {
        self.ramecc_irq = self.ramecc.iter().any(Ramecc::irq);
        self.lines_dirty = true;
        self.refresh_ecc_break();
    }
    pub(super) fn refresh_ecc_break(&mut self) {
        // RM0433 §§3.3.3, 12.3.6. DTCM and SRAM1/2 each span two monitors.
        if self.break_locks & 0xfe88 != 0 {
            let mut faults = u32::from(self.flash_if.double_ecc()) << 3;
            for (bank, bits) in
                self.ramecc
                    .iter()
                    .zip([&[15, 14, 13, 13][..], &[12, 12, 11, 11, 10], &[9, 7]])
            {
                for (i, &bit) in bits.iter().enumerate() {
                    if bank.read(0x24 + 32 * i as u32) & 2 != 0 {
                        faults |= 1 << bit;
                    }
                }
            }
            self.system_break(faults & self.break_locks != 0, self.now);
        }
    }
}
