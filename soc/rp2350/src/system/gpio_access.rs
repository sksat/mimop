use super::*;
// Tables 677 and 679. Pins 56..63 follow the SIO and GPIO_NSMASK layout.
fn function_access(pin: u32, func: u32) -> Option<u32> {
    Some(match func {
        0 if (12..20).contains(&pin) => 0x80,
        0 if pin >= 58 => 0xe4,
        1 if pin < 48 => 0x90 + ((pin >> 3) & 1) * 4,
        2 | 11 if func == 2 || pin & 2 != 0 => {
            let uart = if pin >= 56 {
                u32::from(pin < 60)
            } else {
                ((pin >> 2) ^ (pin >> 3)) & 1
            };
            0xa0 + uart * 4
        }
        3 => 0x84 + ((pin >> 1) & 1) * 4,
        4 if pin < 48 => 0x8c,
        6..=8 if pin < 48 => 0x4c + (func - 6) * 4,
        9 => match pin {
            0 | 8 | 19 | 47 => 0xe4,
            1..=5 => 0x58,
            12..=15 | 20..=25 => 0xc0,
            _ => return None,
        },
        10 if pin < 48 => 0x48,
        _ => return None,
    })
}

/// Registers that hold four bits for each of eight pins: INTR, INTE, INTF and INTS.
fn interrupt_pins(offset: u32) -> Option<u32> {
    match offset {
        0x230..0x320 => Some((offset - 0x230) / 4 % 6 * 8),
        _ => None,
    }
}

impl Peripherals {
    /// §10.6.2.1: the bits of an IO or pad control register that belong to pins granted to
    /// Non-secure code. Registers that do not belong to a pin are open.
    pub(crate) fn gpio_register_mask(&self, address: u32) -> u32 {
        let granted = self.gpio_ns_mask();
        let offset = address & 0xffc;
        let pin = |pin: u32| {
            if (granted >> pin) & 1 != 0 {
                u32::MAX
            } else {
                0
            }
        };
        let interrupts = |first: u32| {
            let pins = (granted >> first) as u32;
            (0..8).fold(0, |mask, i| mask | (((pins >> i) & 1) * 0xf) << (4 * i))
        };
        match address & !0x3fff {
            0x4002_8000 => match offset {
                0..0x180 => pin(offset / 8),
                0x200..0x230 => (granted >> ((offset & 4) * 8)) as u32,
                _ => interrupt_pins(offset).map_or(u32::MAX, interrupts),
            },
            0x4003_0000 => match offset {
                0..0x40 => pin(56 + offset / 8),
                0x200..0x218 => (granted >> 56) as u32,
                0x218..0x240 => interrupts(56),
                _ => u32::MAX,
            },
            0x4003_8000 if (4..=0xc0).contains(&offset) => pin(self.ns_pad_bit(offset / 4 - 1)),
            0x4004_0000 => match offset / 4 {
                1 => pin(58),
                n @ 2..=5 => pin(58 + n),
                6 => pin(59),
                _ => u32::MAX,
            },
            _ => u32::MAX,
        }
    }

    fn ns_pad_bit(&self, pin: u32) -> u32 {
        // D.1.1 lists physical GPIO indices in descending order.
        if self.e3 {
            pin + match pin {
                0..=7 => 8,
                8..=15 => 9,
                16..=18 => 12,
                19..=25 => 14,
                26..=29 => 18,
                _ => 0,
            }
        } else {
            pin
        }
    }

    /// The write that leaves the bits outside `mask` as they are.
    pub(super) fn restrict_gpio_write(
        &self,
        address: u32,
        mask: u32,
        value: u32,
        kind: WriteKind,
    ) -> (u32, WriteKind) {
        let offset = address & 0xfff;
        let bank0 = self.io_bank0.contains(address);
        let edges = if bank0 { 0x230..0x248 } else { 0x218..0x21c };
        if kind != WriteKind::Normal || edges.contains(&offset) {
            return (value & mask, kind);
        }
        let old = if bank0 {
            self.io_bank0.read(address)
        } else {
            self.sysctrl.io_qspi.pins.bank.read(offset)
        };
        (old & !mask | value & mask, kind)
    }

    pub(crate) fn filter_function(&self, pin: u32, value: u32) -> u32 {
        if self.gpio_ns_mask() & (1 << pin) != 0
            && let Some(off) = function_access(pin, value & 31)
            && self.sysctrl.rom.accessctrl.read(off) & 2 == 0
        {
            value | 31
        } else {
            value
        }
    }

    pub(crate) fn revoke_secure_functions(&mut self, now: u64) {
        let mut pins = self.gpio_ns_mask();
        while pins != 0 {
            let pin = pins.trailing_zeros();
            pins &= pins - 1;
            let addr = if pin < 48 {
                IO_BANK0_BASE + 4 + 8 * pin
            } else {
                4 + 8 * (pin - 56)
            };
            let old = if pin < 48 {
                self.io_bank0.read(addr)
            } else {
                self.sysctrl.io_qspi.pins.bank.read(addr)
            };
            let value = self.filter_function(pin, old);
            if old != value {
                if pin < 48 {
                    self.io_bank0.write(addr, value);
                } else {
                    self.sysctrl.io_qspi.pins.bank.write(addr, value);
                }
            }
        }
        self.settle_qspi();
        self.sample_modem(now);
    }
}
