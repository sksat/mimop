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
