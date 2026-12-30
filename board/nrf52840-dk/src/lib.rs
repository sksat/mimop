use mimop_core::board::LedStates;
use mimop_nrf52840::{Board, Wiring};
pub struct DkWiring;
pub type Dk = Board<DkWiring>;
pub const LEDS: [u8; 4] = [13, 14, 15, 16];
impl Wiring for DkWiring {
    fn leds(low: u64) -> LedStates {
        LedStates::Quad(LEDS.map(|pin| low & (1 << pin) != 0))
    }
}
