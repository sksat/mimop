//! Board profile for the Nordic nRF52840 development kit.

use mimop::board::LedStates;
use mimop_nrf52840::{Board, Wiring};
pub struct Nrf52840DkWiring;
pub type Nrf52840Dk = Board<Nrf52840DkWiring>;
include!("generated.rs");
