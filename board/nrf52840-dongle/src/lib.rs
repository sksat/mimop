//! Board profile for the Nordic nRF52840 Dongle (PCA10059).

pub use mimop_nrf52840::{Board, Wiring};

pub struct Nrf52840DongleWiring;
impl Wiring for Nrf52840DongleWiring {
    const ID: &'static str = "nrf52840-dongle";

    fn leds(_: u64) -> mimop::board::LedStates {
        mimop::board::LedStates::None
    }
}

pub type Nrf52840Dongle = Board<Nrf52840DongleWiring>;
