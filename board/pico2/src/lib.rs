//! pico2 board profile.
pub use mimop_core::time::Tick;
pub use mimop_rp2350 as rp2350;
pub use rp2350::board::DEFAULT_VARIANT;
use rp2350::{Board, Wiring};
pub struct Pico2Wiring;
pub type Pico2 = Board<Pico2Wiring>;
impl Wiring for Pico2Wiring {
    const ID: &'static str = "pico2";
    const STATE_ID: &'static str = "rp-pico2";
    type Adc = [Option<u32>; 4];
}
#[cfg(test)]
use mimop_core::board::Board as BoardTrait;
#[cfg(test)]
use rp2350::system::ArchSel;

#[cfg(test)]
mod state;
#[cfg(test)]
include!("lib_tests.rs");
