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

impl Peripherals {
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

    pub(crate) fn revoke_secure_functions(&mut self) {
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
        self.sample_modem();
    }
}
