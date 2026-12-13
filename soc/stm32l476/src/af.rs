//! STM32L476R(C-E-G)Tx.xml and DS10198 LQFP64 alternate functions.
use crate::{gpio::PortId, tim::TimId, usart::UsartId};
use PortId::*;
use UsartId::*;

pub const SERIAL: [(UsartId, PortId, usize, usize, u32); 8] = [
    (Usart1, A, 9, 10, 7),
    (Usart1, B, 6, 7, 7),
    (Usart2, A, 2, 3, 7),
    (Usart3, B, 10, 11, 7),
    (Usart3, C, 4, 5, 7),
    (Usart3, C, 10, 11, 7),
    (Lpuart1, C, 1, 0, 8),
    (Lpuart1, B, 11, 10, 8),
];

use TimId::*;
/// Port, pin, AF, timer and zero-based output channel.
pub const TIMERS: &[(PortId, usize, u32, TimId, usize)] = &[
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
