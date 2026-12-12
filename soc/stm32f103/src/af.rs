//! USART remapping (RM0008 Rev 21 §9.3, DS5319 Table 5).
use crate::{
    afio::{Afio, reg::MAPR},
    gpio::PortId,
    usart::UsartId,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Tx,
    Rx,
}

/// Logical route before the package bonding and GPIO mode checks.
pub fn route(port: PortId, pin: usize, signal: Signal, afio: &Afio) -> Option<UsartId> {
    use PortId::*;
    let map = afio.read(MAPR);
    let tx = pin.checked_sub(usize::from(signal == Signal::Rx))?;
    match (port, tx) {
        (A, 9) if map & 4 == 0 => Some(UsartId::One),
        (B, 6) if map & 4 != 0 => Some(UsartId::One),
        (A, 2) if map & 8 == 0 => Some(UsartId::Two),
        (D, 5) if map & 8 != 0 => Some(UsartId::Two),
        (B, 10) if map & 48 == 0 => Some(UsartId::Three),
        (C, 10) if map & 48 == 16 => Some(UsartId::Three),
        (D, 8) if map & 48 == 48 => Some(UsartId::Three),
        _ => None,
    }
}
