use super::*;
pub use mimop_stm32_common::ip::ramecc::{RamError, Ramecc};
use mimop_stm32_common::ip::ramecc::{decode, encode};
pub(super) const COUNTS: [usize; 3] = [5, 5, 2];

fn width(bank: usize) -> usize {
    if matches!(bank, 1 | m::AXI_SRAM) {
        8
    } else {
        4
    }
}

impl Stm32h743Bus {
    /// XOR physical bits of an aligned RAM word at the current virtual tick.
    /// Clean words have implicit check bits until the first injection.
    pub fn inject_ram_fault(&mut self, address: u32, data: u64, check: u8) -> bool {
        let Some((bank, pos)) = m::window(address, 1) else {
            return false;
        };
        let n = width(bank);
        if bank == 0
            || !pos.is_multiple_of(n)
            || (n == 4 && (data >> 32 != 0 || check >= 128))
            || data.count_ones() + check.count_ones() == 0
        {
            return false;
        }
        let old = self.raw_word(bank, pos);
        let code = self
            .ram_checks
            .get(&address)
            .copied()
            .unwrap_or_else(|| encode(old))
            ^ check;
        let new = old ^ data;
        self.memory[bank][pos..pos + n].copy_from_slice(&new.to_le_bytes()[..n]);
        if code == encode(new) {
            self.ram_checks.remove(&address);
        } else {
            self.ram_checks.insert(address, code);
        }
        self.refresh_memory_mode();
        true
    }

    pub(super) fn valid_checks(&self) -> bool {
        self.ram_checks.iter().all(|(&a, &code)| {
            m::window(a, 1).is_some_and(|(i, p)| {
                i != 0 && p.is_multiple_of(width(i)) && (width(i) == 8 || code < 128)
            })
        })
    }

    fn raw_word(&self, bank: usize, pos: usize) -> u64 {
        let mut bytes = [0; 8];
        let n = width(bank);
        bytes[..n].copy_from_slice(&self.memory[bank][pos..pos + n]);
        u64::from_le_bytes(bytes)
    }

    #[cold]
    pub(super) fn ecc_access(&mut self, bank: usize, pos: usize, len: usize, write: bool) -> u64 {
        let n = width(bank);
        let mut bytes = [0; 8];
        let mut start = pos;
        while start < pos + len {
            let at = start / n * n;
            let end = (at + n).min(pos + len);
            let address = m::WINDOWS[bank].0 + at as u32;
            let mut data = self.raw_word(bank, at);
            if let Some(&check) = self.ram_checks.get(&address) {
                if !write || end - start < n {
                    let (corrected, syndrome, error) = decode(data, check);
                    if let Some(error) = error {
                        self.capture(address, error, syndrome, write);
                    }
                    data = corrected;
                    if write {
                        self.memory[bank][at..at + n].copy_from_slice(&data.to_le_bytes()[..n]);
                    }
                }
                if write {
                    self.ram_checks.remove(&address);
                    self.refresh_memory_mode();
                }
            }
            bytes[start - pos..end - pos]
                .copy_from_slice(&data.to_le_bytes()[start - at..end - at]);
            start = end;
        }
        u64::from_le_bytes(bytes)
    }
    /// Report a diagnostic without corrupting RAM. Returns false outside mapped RAM.
    pub fn report_ram_error(&mut self, address: u32, error: RamError) -> bool {
        self.capture(address, error, 0, false)
    }
    fn capture(&mut self, address: u32, error: RamError, syndrome: u8, partial: bool) -> bool {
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
        self.ramecc[domain].capture(index, word as u32, data, error, syndrome, partial);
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
