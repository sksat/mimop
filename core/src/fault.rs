use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Fault {
    SramXor { addr: u64, xor: u8 },
}

impl Fault {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::SramXor { .. } => "sram-xor",
        }
    }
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
}
