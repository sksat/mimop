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

/// Timer channel and AF assignment on modelled pads (DS10314 Table 9).
pub fn timer_route(port: PortId, pin: usize, af: u32) -> Option<(crate::tim::TimId, usize)> {
    use crate::tim::TimId;
    use PortId::*;
    match (port, pin, af) {
        (A, 8, 1) | (E, 9, 1) => Some((TimId::One, 0)),
        (A, 9, 1) | (E, 11, 1) => Some((TimId::One, 1)),
        (A, 10, 1) | (E, 13, 1) => Some((TimId::One, 2)),
        (A, 11, 1) | (E, 14, 1) => Some((TimId::One, 3)),
        (A, 0 | 5 | 15, 1) => Some((TimId::Two, 0)),
        (A, 1, 1) | (B, 3, 1) => Some((TimId::Two, 1)),
        (A, 2, 1) | (B, 10, 1) => Some((TimId::Two, 2)),
        (A, 3, 1) | (B, 11, 1) => Some((TimId::Two, 3)),
        (A, 6, 2) | (B, 4, 2) | (C, 6, 2) => Some((TimId::Three, 0)),
        (A, 7, 2) | (B, 5, 2) | (C, 7, 2) => Some((TimId::Three, 1)),
        (B, 0, 2) | (C, 8, 2) => Some((TimId::Three, 2)),
        (B, 1, 2) | (C, 9, 2) => Some((TimId::Three, 3)),
        (B, 6, 2) | (D, 12, 2) => Some((TimId::Four, 0)),
        (B, 7, 2) | (D, 13, 2) => Some((TimId::Four, 1)),
        (B, 8, 2) | (D, 14, 2) => Some((TimId::Four, 2)),
        (B, 9, 2) | (D, 15, 2) => Some((TimId::Four, 3)),
        (A, 0, 2) => Some((TimId::Five, 0)),
        (A, 1, 2) => Some((TimId::Five, 1)),
        (A, 2, 2) => Some((TimId::Five, 2)),
        (A, 3, 2) => Some((TimId::Five, 3)),
        (A, 2, 3) | (E, 5, 3) => Some((TimId::Nine, 0)),
        (A, 3, 3) | (E, 6, 3) => Some((TimId::Nine, 1)),
        (B, 8, 3) => Some((TimId::Ten, 0)),
        (B, 9, 3) => Some((TimId::Eleven, 0)),
        _ => None,
    }
}
