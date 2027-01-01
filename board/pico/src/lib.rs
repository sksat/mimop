//! pico board profile.
pub use mimop::time::Tick;
pub use mimop_rp2040 as rp2040;
pub use rp2040::board::DEFAULT_VARIANT;
use rp2040::{Board, Wiring};
pub struct PicoWiring;
pub type Pico = Board<PicoWiring>;
use mimop::board::{BoardMeta, PinFunction, PinMapping};
pub use rp2040::board::ComponentError as PicoComponentError;
pub struct PicoMeta;

include!("generated.rs");

#[cfg(test)]
mod state;
#[cfg(test)]
include!("lib_tests.rs");

// RP2040 §4.1.2.9. A board snapshot must own both ends of a paired bus.
#[test]
fn missing_usb_companion() {
    use mimop::state::SaveState;
    use rp2040::system::Rp2040System;
    let mut host = Rp2040System::new();
    let _peer = mimop_rp_common::usb::Companion::new(&mut host, Rp2040System::new()).unwrap();
    let bytes = Pico::from_soc(host).save_state().unwrap();
    assert!(Pico::new().restore_state(&bytes).is_err());
}
