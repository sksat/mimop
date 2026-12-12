//! ADC pins and USART and timer remapping (RM0008 Rev 21 §9.3, DS5319 Table 5).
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

/// CH1..4 before package bonding and SWJ ownership (RM0008 §§9.3.7–10).
pub fn timer_pins(id: crate::tim::TimId, afio: &Afio) -> [(PortId, usize); 4] {
    use crate::tim::TimId::*;
    use PortId::*;
    let map = afio.read(MAPR);
    match id {
        One if map >> 6 & 3 == 3 => [(E, 9), (E, 11), (E, 13), (E, 14)],
        One => [(A, 8), (A, 9), (A, 10), (A, 11)],
        Two => {
            let [a, b] = if map & 256 == 0 {
                [(A, 0), (A, 1)]
            } else {
                [(A, 15), (B, 3)]
            };
            let [c, d] = if map & 512 == 0 {
                [(A, 2), (A, 3)]
            } else {
                [(B, 10), (B, 11)]
            };
            [a, b, c, d]
        }
        Three => match map >> 10 & 3 {
            2 => [(B, 4), (B, 5), (B, 0), (B, 1)],
            3 => [(C, 6), (C, 7), (C, 8), (C, 9)],
            _ => [(A, 6), (A, 7), (B, 0), (B, 1)],
        },
        Four if map & (1 << 12) != 0 => [(D, 12), (D, 13), (D, 14), (D, 15)],
        Four => [(B, 6), (B, 7), (B, 8), (B, 9)],
    }
}

/// External ADC1/2 inputs bonded on LQFP48 (DS5319 Table 5).
pub const fn adc_pin(channel: u8) -> Option<(PortId, usize)> {
    match channel {
        0..=7 => Some((PortId::A, channel as usize)),
        8..=9 => Some((PortId::B, (channel - 8) as usize)),
        _ => None,
    }
}
