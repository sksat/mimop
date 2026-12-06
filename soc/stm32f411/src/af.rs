//! F411 USART pin alternate functions (DS10314 Table 9).
use crate::{gpio::PortId, usart::UsartId};
#[derive(Clone, Copy, PartialEq, Eq)]
/// USART signal direction.
pub enum Signal {
    /// Transmit output.
    Tx,
    /// Receive input.
    Rx,
}
/// Find the USART and alternate function assigned to a pad.
pub fn route(port: PortId, pin: usize, signal: Signal) -> Option<(UsartId, u32)> {
    use {PortId::*, Signal::*, UsartId::*};
    match (port, pin, signal) {
        (A, 9 | 15, Tx) | (B, 6, Tx) => Some((One, 7)),
        (A, 10, Rx) | (B, 3 | 7, Rx) => Some((One, 7)),
        (A, 2, Tx) | (D, 5, Tx) => Some((Two, 7)),
        (A, 3, Rx) | (D, 6, Rx) => Some((Two, 7)),
        (C, 6, Tx) | (A, 11, Tx) => Some((Six, 8)),
        (C, 7, Rx) | (A, 12, Rx) => Some((Six, 8)),
        _ => None,
    }
}
