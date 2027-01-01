//! Board profile for the Seeed Studio XIAO nRF52840 board.

use mimop::board::LedStates;
use mimop_nrf52840::{Board, Wiring};
pub struct XiaoNrf52840Wiring;
pub type XiaoNrf52840 = Board<XiaoNrf52840Wiring>;
include!("generated.rs");
