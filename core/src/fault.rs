use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Fault {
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
            Self::SramXor { .. } => "sram-xor",
            Self::WatchdogReset => "watchdog-reset",
            Self::UartRx { .. } => "uart-rx-error",
            Self::DmaBusError { .. } => "dma-bus-error",
        }
    }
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
