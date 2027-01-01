//! STM32L476R(C-E-G)Tx.xml and DS10198 LQFP64 alternate functions.
use crate::{gpio::PortId, tim::TimId, usart::UsartId};
use PortId::*;
use UsartId::*;
use mimop::bus_component::BusSignal;

type Pad = (PortId, usize);
pub const SERIAL: [(UsartId, Pad, Pad, u32); 11] = [
    (Usart1, (A, 9), (A, 10), 7),
    (Usart1, (B, 6), (B, 7), 7),
    (Usart2, (A, 2), (A, 3), 7),
    (Usart3, (B, 10), (B, 11), 7),
    (Usart3, (C, 4), (C, 5), 7),
    (Usart3, (C, 10), (C, 11), 7),
    (Lpuart1, (C, 1), (C, 0), 8),
    (Lpuart1, (B, 11), (B, 10), 8),
    (Uart4, (A, 0), (A, 1), 8),
    (Uart4, (C, 10), (C, 11), 8),
    (Uart5, (C, 12), (D, 2), 8),
];

use TimId::*;
/// Port, pin, AF, timer and zero-based output channel.
pub const TIMERS: &[(PortId, usize, u32, TimId, usize)] = &[
    (A, 7, 1, One, 4),
    (B, 0, 1, One, 5),
    (B, 1, 1, One, 6),
    (B, 13, 1, One, 4),
    (B, 14, 1, One, 5),
    (B, 15, 1, One, 6),
    (A, 1, 14, Fifteen, 4),
    (B, 13, 14, Fifteen, 4),
    (B, 6, 14, Sixteen, 4),
    (B, 7, 14, Seventeen, 4),
    (A, 5, 3, Eight, 4),
    (A, 7, 3, Eight, 4),
    (B, 0, 3, Eight, 5),
    (B, 1, 3, Eight, 6),
    (B, 14, 3, Eight, 5),
    (B, 15, 3, Eight, 6),
    (A, 8, 1, One, 0),
    (A, 9, 1, One, 1),
    (A, 10, 1, One, 2),
    (A, 11, 1, One, 3),
    (C, 6, 3, Eight, 0),
    (C, 7, 3, Eight, 1),
    (C, 8, 3, Eight, 2),
    (C, 9, 3, Eight, 3),
    (A, 2, 14, Fifteen, 0),
    (A, 3, 14, Fifteen, 1),
    (B, 14, 14, Fifteen, 0),
    (B, 15, 14, Fifteen, 1),
    (A, 6, 14, Sixteen, 0),
    (B, 8, 14, Sixteen, 0),
    (A, 7, 14, Seventeen, 0),
    (B, 9, 14, Seventeen, 0),
    (A, 0, 1, Two, 0),
    (A, 1, 1, Two, 1),
    (A, 2, 1, Two, 2),
    (A, 3, 1, Two, 3),
    (A, 5, 1, Two, 0),
    (A, 15, 1, Two, 0),
    (B, 3, 1, Two, 1),
    (B, 10, 1, Two, 2),
    (B, 11, 1, Two, 3),
    (A, 6, 2, Three, 0),
    (A, 7, 2, Three, 1),
    (B, 0, 2, Three, 2),
    (B, 1, 2, Three, 3),
    (B, 4, 2, Three, 0),
    (B, 5, 2, Three, 1),
    (C, 6, 2, Three, 0),
    (C, 7, 2, Three, 1),
    (C, 8, 2, Three, 2),
    (C, 9, 2, Three, 3),
    (B, 6, 2, Four, 0),
    (B, 7, 2, Four, 1),
    (B, 8, 2, Four, 2),
    (B, 9, 2, Four, 3),
    (A, 0, 2, Five, 0),
    (A, 1, 2, Five, 1),
    (A, 2, 2, Five, 2),
    (A, 3, 2, Five, 3),
];

/// DS10198 Table 17 alternate functions on LQFP64.
pub fn bus_af(port: PortId, pin: usize, signal: BusSignal, instance: u8) -> Option<u32> {
    use BusSignal::*;
    Some(match (port, pin, signal, instance) {
        (B, 6, Scl, 1) => 4,
        (B, 8, Scl, 1) => 4,
        (B, 7, Sda, 1) => 4,
        (B, 9, Sda, 1) => 4,
        (B, 10, Scl, 2) => 4,
        (B, 13, Scl, 2) => 4,
        (B, 11, Sda, 2) => 4,
        (B, 14, Sda, 2) => 4,
        (C, 0, Scl, 3) => 4,
        (C, 1, Sda, 3) => 4,
        (A, 6, Miso, 1) => 5,
        (B, 4, Miso, 1) => 5,
        (A, 7, Mosi, 1) => 5,
        (B, 5, Mosi, 1) => 5,
        (A, 5, Sck, 1) => 5,
        (B, 3, Sck, 1) => 5,
        (B, 14, Miso, 2) => 5,
        (C, 2, Miso, 2) => 5,
        (B, 15, Mosi, 2) => 5,
        (C, 3, Mosi, 2) => 5,
        (B, 10, Sck, 2) => 5,
        (B, 13, Sck, 2) => 5,
        (B, 4, Miso, 3) => 6,
        (C, 11, Miso, 3) => 6,
        (B, 5, Mosi, 3) => 6,
        (C, 12, Mosi, 3) => 6,
        (B, 3, Sck, 3) => 6,
        (C, 10, Sck, 3) => 6,
        _ => return None,
    })
}

// Match each bonded timer channel in the ST alternate function table.
#[test]
fn timer_channels_match_st_pin_data() {
    for &(pad, af, signals) in crate::pin_functions::SIGNALS {
        for &name in signals {
            if !name.starts_with("TIM") || !name.contains("_CH") {
                continue;
            }
            let &(_, _, _, id, ch) = TIMERS
                .iter()
                .find(|&&(port, pin, function, _, _)| {
                    port as u8 == pad / 16
                        && pin == usize::from(pad % 16)
                        && function == u32::from(af)
                })
                .unwrap_or_else(|| panic!("{name} on {pad} AF{af}"));
            let suffix = if ch >= 4 { "N" } else { "" };
            assert_eq!(name, format!("TIM{}_CH{}{suffix}", id.number(), ch % 4 + 1));
        }
    }
}
