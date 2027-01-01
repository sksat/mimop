//! Arduino Nano (A000005) board profile.
pub use mimop_atmega328p::board::*;
pub struct ArduinoNanoWiring;
include!("generated.rs");
pub type ArduinoNano = Board<ArduinoNanoWiring>;
pub const DEFAULT_VARIANT: mimop::errata::ChipVariant = ArduinoNanoWiring::VARIANT;
