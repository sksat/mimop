use crate::time::Tick;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EthernetFrame {
    pub start: Tick,
    pub end: Tick,
    /// Destination address through payload, without preamble or FCS.
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushError {
    Unplugged,
    InvalidLength(usize),
}
