//! Board profile for the ST Nucleo-H743ZI2 (UM2407 §§6–7).
use mimop_stm32h743::{Board, Part, Wiring};
pub enum NucleoH743zi2Wiring {}
include!("generated.rs");
pub type NucleoH743zi2 = Board<NucleoH743zi2Wiring>;
