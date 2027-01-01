//! DS12110 alternate functions for STM32H743ZI (LQFP144).
use crate::gpio::PortId;
use mimop::bus_component::BusSignal;

pub fn bus_af(port: PortId, pin: usize, signal: BusSignal, instance: u8) -> Option<u32> {
    use BusSignal::*;
    use PortId::*;
    match (instance, signal, port, pin) {
        (1..=3, Ws, _, _) => crate::spi::NSS_PINS.iter().find_map(|&(p, n, af, id)| {
            (port == p && pin == n && id.index() + 1 == usize::from(instance)).then_some(af)
        }),
        (1, Mck, C, 4) | (2, Mck, C, 6) => Some(5),
        (3, Mck, C, 7) => Some(6),
        (1..=3, Ck, _, _) => bus_af(port, pin, Sck, instance),
        (1..=3, Sdin, _, _) => bus_af(port, pin, Miso, instance),
        (1..=3, Sdout, _, _) => bus_af(port, pin, Mosi, instance),
        (1, Miso, A, 6) | (1, Miso, B, 4) | (1, Miso, G, 9) => Some(5),
        (1, Mosi, A, 7) | (1, Mosi, B, 5) | (1, Mosi, D, 7) => Some(5),
        (1, Sck, A, 5) | (1, Sck, B, 3) | (1, Sck, G, 11) => Some(5),
        (2, Miso, B, 14) | (2, Miso, C, 2) => Some(5),
        (2, Mosi, B, 15) | (2, Mosi, C, 1) | (2, Mosi, C, 3) => Some(5),
        (2, Sck, A, 9) | (2, Sck, A, 12) | (2, Sck, B, 10) | (2, Sck, B, 13) | (2, Sck, D, 3) => {
            Some(5)
        }
        (3, Miso, B, 4) | (3, Miso, C, 11) => Some(6),
        (3, Mosi, D, 6) => Some(5),
        (3, Mosi, C, 12) => Some(6),
        (3, Mosi, B, 2) | (3, Mosi, B, 5) => Some(7),
        (3, Sck, B, 3) | (3, Sck, C, 10) => Some(6),
        (4, Miso, E, 5) | (4, Miso, E, 13) => Some(5),
        (4, Mosi, E, 6) | (4, Mosi, E, 14) => Some(5),
        (4, Sck, E, 2) | (4, Sck, E, 12) => Some(5),
        (5, Miso, F, 8) => Some(5),
        (5, Mosi, F, 9) | (5, Mosi, F, 11) => Some(5),
        (5, Sck, F, 7) => Some(5),
        (6, Miso, G, 12) => Some(5),
        (6, Miso, A, 6) | (6, Miso, B, 4) => Some(8),
        (6, Mosi, G, 14) => Some(5),
        (6, Mosi, A, 7) | (6, Mosi, B, 5) => Some(8),
        (6, Sck, G, 13) => Some(5),
        (6, Sck, A, 5) | (6, Sck, B, 3) => Some(8),
        (1, Scl, B, 6) | (1, Scl, B, 8) => Some(4),
        (1, Sda, B, 7) | (1, Sda, B, 9) => Some(4),
        (2, Scl, B, 10) | (2, Scl, F, 1) => Some(4),
        (2, Sda, B, 11) | (2, Sda, F, 0) => Some(4),
        (3, Scl, A, 8) => Some(4),
        (3, Sda, C, 9) => Some(4),
        (4, Scl, D, 12) | (4, Scl, F, 14) => Some(4),
        (4, Scl, B, 6) | (4, Scl, B, 8) => Some(6),
        (4, Sda, D, 13) | (4, Sda, F, 15) => Some(4),
        (4, Sda, B, 7) | (4, Sda, B, 9) => Some(6),
        _ => None,
    }
}

/// DS12110 bank 1, CLK, NCS and IO0 through IO3.
pub const QUADSPI: [&[(PortId, usize, u32)]; 6] = {
    use PortId::*;
    [
        &[(B, 2, 9), (F, 10, 9)],
        &[(B, 6, 10), (B, 10, 9), (G, 6, 10)],
        &[(C, 9, 9), (D, 11, 9), (F, 8, 10)],
        &[(C, 10, 9), (D, 12, 9), (F, 9, 10)],
        &[(E, 2, 9), (F, 7, 9)],
        &[(A, 1, 9), (D, 13, 9), (F, 6, 9)],
    ]
};
