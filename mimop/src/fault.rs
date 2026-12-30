use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Fault {
    RegXor {
        core: u8,
        reg: String,
        xor: u32,
    },
    /// Changes the flash array cell; XIP read-path faults require fetch-time handling.
    FlashXor {
        addr: u64,
        xor: u8,
    },
    SramXor {
        addr: u64,
        xor: u8,
    },
    WatchdogReset,
    UartRx {
        port: u8,
        bytes: Vec<u8>,
        error: UartLineError,
    },
    DmaBusError {
        channel: u8,
        kind: DmaBusErrorKind,
    },
}

impl Fault {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::RegXor { .. } => "reg-xor",
            Self::FlashXor { .. } => "flash-xor",
            Self::SramXor { .. } => "sram-xor",
            Self::WatchdogReset => "watchdog-reset",
            Self::UartRx { .. } => "uart-rx-error",
            Self::DmaBusError { .. } => "dma-bus-error",
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RegXor { core, reg, xor } => {
                write!(f, "reg-xor core={core} reg={reg} xor={xor:#010x}")
            }
            Self::FlashXor { addr, xor } => write!(f, "flash-xor addr={addr:#x} xor={xor:#04x}"),
            Self::SramXor { addr, xor } => write!(f, "sram-xor addr={addr:#x} xor={xor:#04x}"),
            Self::WatchdogReset => f.write_str("watchdog-reset"),
            Self::UartRx { port, bytes, error } => write!(
                f,
                "uart-rx-error uart={port} error={} bytes=[{}]",
                format!("{error:?}").to_lowercase(),
                bytes
                    .iter()
                    .map(|byte| format!("{byte:#04x}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::DmaBusError { channel, kind } => write!(
                f,
                "dma-bus-error channel={channel} access={}",
                format!("{kind:?}").to_lowercase()
            ),
        }
    }
}

/// The mask is also used at application time to keep board and script validation identical.
pub fn register_xor_mask(reg: &str, avr: bool) -> Option<u32> {
    if avr {
        if let Some(n) = reg.strip_prefix('r').and_then(|n| n.parse::<u8>().ok()) {
            return (n < 32 && reg == format!("r{n}")).then_some(0xff);
        }
        return match reg {
            "sreg" => Some(0xff),
            "sp" => Some(0xffff),
            "pc" => Some(0x3fff),
            _ => None,
        };
    }
    if let Some(n) = reg.strip_prefix('r').and_then(|n| n.parse::<u8>().ok()) {
        return (n <= 12 && reg == format!("r{n}")).then_some(u32::MAX);
    }
    match reg {
        "sp" => Some(!3),
        "lr" => Some(u32::MAX),
        "pc" => Some(!1),
        "xpsr" => Some(0xf000_0000),
        _ => None,
    }
}

pub fn arm_register_names() -> Vec<String> {
    (0..=12)
        .map(|n| format!("r{n}"))
        .chain(["sp", "lr", "pc", "xpsr"].map(str::to_owned))
        .collect()
}

pub fn avr_register_names() -> Vec<String> {
    (0..=31)
        .map(|n| format!("r{n}"))
        .chain(["sreg", "sp", "pc"].map(str::to_owned))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DmaBusErrorKind {
    Read,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UartLineError {
    Framing,
    Parity,
    Break,
    Noise,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemRegion {
    pub name: String,
    pub base: u64,
    pub len: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaultCapabilities {
    pub registers: Vec<(u8, Vec<String>)>,
    pub flash: Vec<MemRegion>,
    pub sram: Vec<MemRegion>,
    pub watchdog_reset: bool,
    pub uart_rx_errors: Vec<(u8, Vec<UartLineError>)>,
    pub dma_channels: u8,
}

impl FaultCapabilities {
    /// The single acceptance rule shared by input-script validation and the
    /// scenario front ends, so a request a scenario accepts always replays.
    pub fn supports(&self, fault: &Fault) -> bool {
        match fault {
            Fault::RegXor { core, reg, xor } => {
                *xor != 0
                    && self.registers.iter().any(|(id, names)| {
                        id == core
                            && names.iter().any(|name| name == reg)
                            && register_xor_mask(reg, names.iter().any(|name| name == "sreg"))
                                .is_some_and(|mask| *xor & !mask == 0)
                    })
            }
            Fault::FlashXor { addr, xor } => {
                *xor != 0
                    && self
                        .flash
                        .iter()
                        .any(|r| *addr >= r.base && *addr - r.base < r.len)
            }
            Fault::SramXor { addr, xor } => {
                *xor != 0
                    && self
                        .sram
                        .iter()
                        .any(|r| *addr >= r.base && *addr - r.base < r.len)
            }
            Fault::WatchdogReset => self.watchdog_reset,
            Fault::UartRx { port, bytes, error } => {
                (*error == UartLineError::Break) == bytes.is_empty()
                    && self
                        .uart_rx_errors
                        .iter()
                        .any(|(p, errors)| p == port && errors.contains(error))
            }
            Fault::DmaBusError { channel, .. } => *channel < self.dma_channels,
        }
    }
}

#[cfg(test)]
mod new_fault_tests {
    use super::*;

    #[test]
    fn register_masks_names_and_cores() {
        let caps = FaultCapabilities {
            registers: vec![(
                0,
                vec!["r0".into(), "sp".into(), "pc".into(), "xpsr".into()],
            )],
            ..Default::default()
        };
        for (reg, xor, expected) in [
            ("r0", 1, true),
            ("sp", 4, true),
            ("sp", 1, false),
            ("pc", 2, true),
            ("pc", 1, false),
            ("xpsr", 0x8000_0000, true),
            ("xpsr", 1, false),
            ("R0", 1, false),
            ("r0", 0, false),
        ] {
            assert_eq!(
                caps.supports(&Fault::RegXor {
                    core: 0,
                    reg: reg.into(),
                    xor
                }),
                expected
            );
        }
        assert!(!caps.supports(&Fault::RegXor {
            core: 1,
            reg: "r0".into(),
            xor: 1
        }));

        let avr = FaultCapabilities {
            registers: vec![(0, avr_register_names())],
            ..Default::default()
        };
        for (reg, xor, expected) in [
            ("r31", 0x80, true),
            ("r31", 0x100, false),
            ("sreg", 0x80, true),
            ("sreg", 0x100, false),
            ("sp", 0x8000, true),
            ("sp", 0x1_0000, false),
            ("pc", 0x2000, true),
            ("pc", 0x4000, false),
            ("r32", 1, false),
        ] {
            assert_eq!(
                avr.supports(&Fault::RegXor {
                    core: 0,
                    reg: reg.into(),
                    xor
                }),
                expected
            );
        }
    }

    #[test]
    fn flash_requires_canonical_region_and_nonzero_xor() {
        let caps = FaultCapabilities {
            flash: vec![MemRegion {
                name: "FLASH".into(),
                base: 0x1000_0000,
                len: 0x100,
            }],
            ..Default::default()
        };
        for (addr, xor, expected) in [
            (0x1000_0000, 1, true),
            (0x1000_00ff, 1, true),
            (0x1000_0100, 1, false),
            (0, 1, false),
            (0x1000_0000, 0, false),
        ] {
            assert_eq!(caps.supports(&Fault::FlashXor { addr, xor }), expected);
        }
    }
}
