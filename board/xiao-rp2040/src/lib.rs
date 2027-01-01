//! xiao-rp2040 board profile.
pub use mimop::time::Tick;
pub use mimop_rp2040 as rp2040;
pub use rp2040::board::DEFAULT_VARIANT;
use rp2040::{Board, Wiring};
pub struct XiaoRp2040Wiring;
pub type XiaoRp2040 = Board<XiaoRp2040Wiring>;
use mimop::board::{BoardMeta, PinFunction, PinMapping};
pub use rp2040::board::ComponentError as XiaoRp2040ComponentError;
pub struct XiaoRp2040Meta;

include!("generated.rs");

#[cfg(test)]
mod state;
#[cfg(test)]
include!("lib_tests.rs");
