//! RP2040 peripheral slaves from pico-sdk `addressmap.h` and datasheet §2.2.
//!
//! Register blocks with atomic aliases occupy 0x4000-byte slots. USBCTRL_DPRAM
//! has only its 4 KiB memory window, and XIP_CTRL/XIP_SSI have no aliases.
//! SIO is excluded because it has no aliases; ROM, SRAM, flash, XIP SRAM, and
//! PPB are not peripheral slaves.

/// One real RP2040 bus slave and the address window it decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeripheralSlave {
    pub name: &'static str,
    pub base: u32,
    pub size: u32,
    pub aliases: bool,
}

pub const SLAVE_SLOT_SIZE: u32 = 0x4000;

pub const PERIPHERAL_SLAVES: &[PeripheralSlave] = &[
    PeripheralSlave {
        name: "XIP_CTRL",
        base: 0x1400_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "XIP_SSI",
        base: 0x1800_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "SYSINFO",
        base: 0x4000_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "SYSCFG",
        base: 0x4000_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "CLOCKS",
        base: 0x4000_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "RESETS",
        base: 0x4000_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PSM",
        base: 0x4001_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "IO_BANK0",
        base: 0x4001_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "IO_QSPI",
        base: 0x4001_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PADS_BANK0",
        base: 0x4001_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PADS_QSPI",
        base: 0x4002_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "XOSC",
        base: 0x4002_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PLL_SYS",
        base: 0x4002_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PLL_USB",
        base: 0x4002_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "BUSCTRL",
        base: 0x4003_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "UART0",
        base: 0x4003_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "UART1",
        base: 0x4003_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "SPI0",
        base: 0x4003_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "SPI1",
        base: 0x4004_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "I2C0",
        base: 0x4004_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "I2C1",
        base: 0x4004_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "ADC",
        base: 0x4004_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PWM",
        base: 0x4005_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "TIMER",
        base: 0x4005_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "WATCHDOG",
        base: 0x4005_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "RTC",
        base: 0x4005_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "ROSC",
        base: 0x4006_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "VREG_AND_CHIP_RESET",
        base: 0x4006_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "TBMAN",
        base: 0x4006_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "DMA",
        base: 0x5000_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "USBCTRL_DPRAM",
        base: 0x5010_0000,
        size: 0x1000,
        aliases: false,
    },
    PeripheralSlave {
        name: "USBCTRL_REGS",
        base: 0x5011_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PIO0",
        base: 0x5020_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PIO1",
        base: 0x5030_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    // Datasheet §2.1.2 gives XIP_AUX atomic aliases although decode_mmio's
    // general alias range ends at 0x5020_0000.
    PeripheralSlave {
        name: "XIP_AUX",
        base: 0x5040_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
];

/// Identify a slave using the original address, before removing alias bits.
pub fn slave_for_address(address: u32) -> Option<PeripheralSlave> {
    PERIPHERAL_SLAVES
        .iter()
        .copied()
        .find(|slave| (slave.base..slave.base + slave.size).contains(&address))
}

/// Remove atomic-alias selection and sub-word lane bits after slave gating.
pub fn canonical_word_address(address: u32) -> u32 {
    address & !0x3003
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESSMAP_H_SLAVES: &[(&str, u32)] = &[
        ("XIP_CTRL", 0x1400_0000),
        ("XIP_SSI", 0x1800_0000),
        ("SYSINFO", 0x4000_0000),
        ("SYSCFG", 0x4000_4000),
        ("CLOCKS", 0x4000_8000),
        ("RESETS", 0x4000_c000),
        ("PSM", 0x4001_0000),
        ("IO_BANK0", 0x4001_4000),
        ("IO_QSPI", 0x4001_8000),
        ("PADS_BANK0", 0x4001_c000),
        ("PADS_QSPI", 0x4002_0000),
        ("XOSC", 0x4002_4000),
        ("PLL_SYS", 0x4002_8000),
        ("PLL_USB", 0x4002_c000),
        ("BUSCTRL", 0x4003_0000),
        ("UART0", 0x4003_4000),
        ("UART1", 0x4003_8000),
        ("SPI0", 0x4003_c000),
        ("SPI1", 0x4004_0000),
        ("I2C0", 0x4004_4000),
        ("I2C1", 0x4004_8000),
        ("ADC", 0x4004_c000),
        ("PWM", 0x4005_0000),
        ("TIMER", 0x4005_4000),
        ("WATCHDOG", 0x4005_8000),
        ("RTC", 0x4005_c000),
        ("ROSC", 0x4006_0000),
        ("VREG_AND_CHIP_RESET", 0x4006_4000),
        ("TBMAN", 0x4006_c000),
        ("DMA", 0x5000_0000),
        ("USBCTRL_DPRAM", 0x5010_0000),
        ("USBCTRL_REGS", 0x5011_0000),
        ("PIO0", 0x5020_0000),
        ("PIO1", 0x5030_0000),
        ("XIP_AUX", 0x5040_0000),
    ];

    #[test]
    fn table_matches_addressmap_names_bases_and_window_kinds() {
        let actual: Vec<_> = PERIPHERAL_SLAVES
            .iter()
            .map(|slave| (slave.name, slave.base, slave.size, slave.aliases))
            .collect();
        let expected: Vec<_> = ADDRESSMAP_H_SLAVES
            .iter()
            .map(|&(name, base)| {
                let aliases = !matches!(name, "XIP_CTRL" | "XIP_SSI" | "USBCTRL_DPRAM");
                let size = if name == "USBCTRL_DPRAM" {
                    0x1000
                } else {
                    SLAVE_SLOT_SIZE
                };
                (name, base, size, aliases)
            })
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn slave_windows_and_aliased_canonicalization_match_the_table() {
        for slave in PERIPHERAL_SLAVES {
            assert_eq!(slave_for_address(slave.base), Some(*slave));
            assert_eq!(slave_for_address(slave.base + slave.size - 1), Some(*slave));
            if slave.aliases {
                for alias in [0, 0x1000, 0x2000, 0x3000] {
                    let address = slave.base + alias;
                    assert_eq!(slave_for_address(address), Some(*slave));
                    assert_eq!(canonical_word_address(address), slave.base);
                }
            }
        }
    }

    #[test]
    fn unpopulated_holes_and_non_slave_regions_are_rejected() {
        for address in [
            0x0000_0000,
            0x1000_0000,
            0x1400_4000,
            0x1500_0000,
            0x1800_4000,
            0x2000_0000,
            0x4006_8000,
            0x4006_bfff,
            0x4007_0000,
            0x5000_4000,
            0x5000_f000,
            0x5010_1000,
            0x5010_3fff,
            0x5010_4000,
            0x5010_f000,
            0x5011_4000,
            0x5020_4000,
            0x5030_4000,
            0x5040_4000,
            0xd000_0000,
            0xe000_0000,
        ] {
            assert_eq!(slave_for_address(address), None, "{address:#010x}");
        }
    }
}
