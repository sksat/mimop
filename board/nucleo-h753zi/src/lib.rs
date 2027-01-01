//! Board profile for the ST Nucleo-H753ZI (UM2407 §§6–7).
use mimop_stm32h743::{Board, Part, Wiring};
pub enum NucleoH753ziWiring {}
include!("generated.rs");
pub type NucleoH753zi = Board<NucleoH753ziWiring>;
