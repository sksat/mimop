//! Board profile for the Nordic nRF52840 Dongle (PCA10059).

use mimop::board::LedStates;
pub use mimop_nrf52840::{Board, Wiring};
pub struct Nrf52840DongleWiring;
include!("generated.rs");
pub type Nrf52840Dongle = Board<Nrf52840DongleWiring>;
