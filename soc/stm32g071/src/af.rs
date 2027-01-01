use crate::gpio::PortId;
use PortId::*;
use mimop::bus_component::BusSignal;

/// DS12232 alternate functions on LQFP64.
pub fn bus_af(port: PortId, pin: usize, signal: BusSignal, instance: u8) -> Option<u32> {
    if let Some(af) = mimop_stm32_common::pin_functions::i2s_af(
        crate::pin_functions::SIGNALS,
        crate::gpio::pad_key((port, pin)),
        signal,
        instance,
    ) {
        return Some(af);
    }
    use BusSignal::*;
    Some(match (port, pin, signal, instance) {
        (A, 9, Scl, 1) => 6,
        (B, 6, Scl, 1) => 6,
        (B, 8, Scl, 1) => 6,
        (A, 10, Sda, 1) => 6,
        (B, 7, Sda, 1) => 6,
        (B, 9, Sda, 1) => 6,
        (A, 11, Scl, 2) => 6,
        (B, 10, Scl, 2) => 6,
        (B, 13, Scl, 2) => 6,
        (A, 12, Sda, 2) => 6,
        (B, 11, Sda, 2) => 6,
        (B, 14, Sda, 2) => 6,
        (A, 6, Miso, 1) => 0,
        (A, 11, Miso, 1) => 0,
        (B, 4, Miso, 1) => 0,
        (D, 5, Miso, 1) => 1,
        (A, 2, Mosi, 1) => 0,
        (A, 7, Mosi, 1) => 0,
        (A, 12, Mosi, 1) => 0,
        (B, 5, Mosi, 1) => 0,
        (D, 6, Mosi, 1) => 1,
        (A, 1, Sck, 1) => 0,
        (A, 5, Sck, 1) => 0,
        (B, 3, Sck, 1) => 0,
        (D, 8, Sck, 1) => 1,
        (A, 3, Miso, 2) => 0,
        (A, 9, Miso, 2) => 4,
        (B, 2, Miso, 2) => 1,
        (B, 6, Miso, 2) => 4,
        (B, 14, Miso, 2) => 0,
        (C, 2, Miso, 2) => 1,
        (D, 3, Miso, 2) => 1,
        (A, 4, Mosi, 2) => 1,
        (A, 10, Mosi, 2) => 0,
        (B, 7, Mosi, 2) => 1,
        (B, 11, Mosi, 2) => 0,
        (B, 15, Mosi, 2) => 0,
        (C, 3, Mosi, 2) => 1,
        (D, 4, Mosi, 2) => 1,
        (A, 0, Sck, 2) => 0,
        (B, 8, Sck, 2) => 1,
        (B, 10, Sck, 2) => 5,
        (B, 13, Sck, 2) => 0,
        (D, 1, Sck, 2) => 1,
        _ => return None,
    })
}
