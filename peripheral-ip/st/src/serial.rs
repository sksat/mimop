//! Serial wire types shared by the USART register models, so hosts and board
//! transcripts see one frame type across register generations.
use essiun_core::time::Tick;

/// Completed transmit frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TxFrame {
    /// Data bits as written; parity is not synthesized.
    pub data: u16,
    /// Exact final tick of the frame.
    pub end: Tick,
}
