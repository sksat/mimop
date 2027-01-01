//! xiao-rp2350 board profile.
pub use mimop::time::Tick;
pub use mimop_rp2350 as rp2350;
pub use rp2350::board::DEFAULT_VARIANT;
use rp2350::{Board, Wiring};
pub struct XiaoRp2350Wiring;
pub type XiaoRp2350 = Board<XiaoRp2350Wiring>;
use mimop::board::{BoardMeta, PinFunction, PinMapping};
pub struct XiaoRp2350Meta;

include!("generated.rs");
#[cfg(test)]
use mimop::board::{Board as BoardTrait, LedStates};
#[cfg(test)]
use rp2350::system::ArchSel;

#[cfg(test)]
mod state;
#[cfg(test)]
include!("lib_tests.rs");
