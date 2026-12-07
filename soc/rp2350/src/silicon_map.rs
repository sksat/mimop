//! RP2350 peripheral slaves from pico-sdk `addressmap.h` and datasheet §2.2.
//!
//! Register blocks with atomic aliases occupy 0x4000-byte slots. Data windows,
//! BOOTRAM, CoreSight and DFT do not have aliases; USBCTRL_DPRAM is only 4 KiB.
//! SIO has no aliases; PPB, ROM, SRAM, XIP memory and XIP_SRAM are not
//! peripheral slaves here. BOOTRAM is kept because its lock registers are
//! reached through its APB slot. The densely packed CoreSight blocks are
//! represented by the slot owners at 0x4000 boundaries; their sub-blocks share
//! those slots.

/// One real RP2350 bus slave and the address window it decodes.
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
        name: "SYSINFO",
        base: 0x4000_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "SYSCFG",
        base: 0x4000_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "CLOCKS",
        base: 0x4001_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PSM",
        base: 0x4001_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "RESETS",
        base: 0x4002_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "IO_BANK0",
        base: 0x4002_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "IO_QSPI",
        base: 0x4003_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PADS_BANK0",
        base: 0x4003_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PADS_QSPI",
        base: 0x4004_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "XOSC",
        base: 0x4004_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PLL_SYS",
        base: 0x4005_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PLL_USB",
        base: 0x4005_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "ACCESSCTRL",
        base: 0x4006_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "BUSCTRL",
        base: 0x4006_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "UART0",
        base: 0x4007_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "UART1",
        base: 0x4007_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "SPI0",
        base: 0x4008_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "SPI1",
        base: 0x4008_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "I2C0",
        base: 0x4009_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "I2C1",
        base: 0x4009_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "ADC",
        base: 0x400a_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "PWM",
        base: 0x400a_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "TIMER0",
        base: 0x400b_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "TIMER1",
        base: 0x400b_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "HSTX_CTRL",
        base: 0x400c_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "XIP_CTRL",
        base: 0x400c_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "XIP_QMI",
        base: 0x400d_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "WATCHDOG",
        base: 0x400d_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "BOOTRAM",
        base: 0x400e_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "ROSC",
        base: 0x400e_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "TRNG",
        base: 0x400f_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "SHA256",
        base: 0x400f_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "POWMAN",
        base: 0x4010_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "TICKS",
        base: 0x4010_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "OTP",
        base: 0x4012_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "OTP_DATA",
        base: 0x4013_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "OTP_DATA_RAW",
        base: 0x4013_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "OTP_DATA_GUARDED",
        base: 0x4013_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "OTP_DATA_RAW_GUARDED",
        base: 0x4013_c000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "CORESIGHT_PERIPH",
        base: 0x4014_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "CORESIGHT_AHB_AP_CORE1",
        base: 0x4014_4000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "CORESIGHT_TPIU",
        base: 0x4014_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "DFT",
        base: 0x4015_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
    },
    PeripheralSlave {
        name: "GLITCH_DETECTOR",
        base: 0x4015_8000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "TBMAN",
        base: 0x4016_0000,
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
    PeripheralSlave {
        name: "PIO2",
        base: 0x5040_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    // Datasheet §2.1.4 gives XIP_AUX atomic aliases although decode_mmio's
    // general alias range ends at 0x5000_0000.
    PeripheralSlave {
        name: "XIP_AUX",
        base: 0x5050_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "HSTX_FIFO",
        base: 0x5060_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: true,
    },
    PeripheralSlave {
        name: "CORESIGHT_TRACE",
        base: 0x5070_0000,
        size: SLAVE_SLOT_SIZE,
        aliases: false,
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
        ("SYSINFO", 0x4000_0000),
        ("SYSCFG", 0x4000_8000),
        ("CLOCKS", 0x4001_0000),
        ("PSM", 0x4001_8000),
        ("RESETS", 0x4002_0000),
        ("IO_BANK0", 0x4002_8000),
        ("IO_QSPI", 0x4003_0000),
        ("PADS_BANK0", 0x4003_8000),
        ("PADS_QSPI", 0x4004_0000),
        ("XOSC", 0x4004_8000),
        ("PLL_SYS", 0x4005_0000),
        ("PLL_USB", 0x4005_8000),
        ("ACCESSCTRL", 0x4006_0000),
        ("BUSCTRL", 0x4006_8000),
        ("UART0", 0x4007_0000),
        ("UART1", 0x4007_8000),
        ("SPI0", 0x4008_0000),
        ("SPI1", 0x4008_8000),
        ("I2C0", 0x4009_0000),
        ("I2C1", 0x4009_8000),
        ("ADC", 0x400a_0000),
        ("PWM", 0x400a_8000),
        ("TIMER0", 0x400b_0000),
        ("TIMER1", 0x400b_8000),
        ("HSTX_CTRL", 0x400c_0000),
        ("XIP_CTRL", 0x400c_8000),
        ("XIP_QMI", 0x400d_0000),
        ("WATCHDOG", 0x400d_8000),
        ("BOOTRAM", 0x400e_0000),
        ("ROSC", 0x400e_8000),
        ("TRNG", 0x400f_0000),
        ("SHA256", 0x400f_8000),
        ("POWMAN", 0x4010_0000),
        ("TICKS", 0x4010_8000),
        ("OTP", 0x4012_0000),
        ("OTP_DATA", 0x4013_0000),
        ("OTP_DATA_RAW", 0x4013_4000),
        ("OTP_DATA_GUARDED", 0x4013_8000),
        ("OTP_DATA_RAW_GUARDED", 0x4013_c000),
        ("CORESIGHT_PERIPH", 0x4014_0000),
        ("CORESIGHT_AHB_AP_CORE1", 0x4014_4000),
        ("CORESIGHT_TPIU", 0x4014_8000),
        ("DFT", 0x4015_0000),
        ("GLITCH_DETECTOR", 0x4015_8000),
        ("TBMAN", 0x4016_0000),
        ("DMA", 0x5000_0000),
        ("USBCTRL_DPRAM", 0x5010_0000),
        ("USBCTRL_REGS", 0x5011_0000),
        ("PIO0", 0x5020_0000),
        ("PIO1", 0x5030_0000),
        ("PIO2", 0x5040_0000),
        ("XIP_AUX", 0x5050_0000),
        ("HSTX_FIFO", 0x5060_0000),
        ("CORESIGHT_TRACE", 0x5070_0000),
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
                let aliases = !matches!(
                    name,
                    "USBCTRL_DPRAM"
                        | "OTP_DATA"
                        | "OTP_DATA_RAW"
                        | "OTP_DATA_GUARDED"
                        | "OTP_DATA_RAW_GUARDED"
                        | "CORESIGHT_PERIPH"
                        | "CORESIGHT_AHB_AP_CORE1"
                        | "CORESIGHT_TPIU"
                        | "CORESIGHT_TRACE"
                        | "DFT"
                        | "BOOTRAM"
                );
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
            0x0000_0000, // ROM
            0x1000_0000, // XIP memory
            0x13ff_c000, // XIP_SRAM
            0x2000_0000, // SRAM
            0x400a_4000, // APB gap between ADC and PWM
            0x400c_4000, // gap between HSTX_CTRL and XIP_CTRL
            0x400e_4000, // gap between BOOTRAM and ROSC
            0x4011_0000, // gap between TICKS and OTP
            0x4016_4000, // gap after TBMAN
            0x5000_4000, // gap after DMA
            0x5010_1000, // gap after USBCTRL_DPRAM
            0x5010_3fff, // gap after USBCTRL_DPRAM
            0x5011_4000, // gap after USBCTRL_REGS
            0x5020_4000, // gap after PIO0
            0x5070_4000, // gap after CORESIGHT_TRACE
            0xd000_0000, // SIO
            0xe000_0000, // PPB
        ] {
            assert_eq!(slave_for_address(address), None, "{address:#010x}");
        }
    }
}
