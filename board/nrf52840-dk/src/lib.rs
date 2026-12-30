//! Board profile for the Nordic nRF52840 development kit.

use mimop_core::board::LedStates;
use mimop_nrf52840::{Board, Wiring};
pub struct DkWiring;
pub type Dk = Board<DkWiring>;
pub const LEDS: [u8; 4] = [13, 14, 15, 16];
impl Wiring for DkWiring {
    const ID: &'static str = "nrf52840-dk";
    const BUTTONS: &'static [u8] = &[11, 12, 24, 25];
    const ALIASES: &'static [(&'static str, u8)] =
        &[("LED1", 13), ("LED2", 14), ("LED3", 15), ("LED4", 16)];
    fn leds(low: u64) -> LedStates {
        LedStates::Quad(LEDS.map(|pin| low & (1 << pin) != 0))
    }
}
