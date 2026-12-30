//! Board profile for the ST Nucleo-H743ZI2 (UM2407 §§6–7).
use mimop_stm32h743::{Board, Part, Wiring};
pub enum NucleoH743zi2Wiring {}
impl Wiring for NucleoH743zi2Wiring {
    fn connect(board: &mut Board<Self>) {
        board.connect_mb1364();
    }
    const PART: Part = Part::H743;
    const BOARD_ID: &'static str = "nucleo-h743zi2";
}
pub type NucleoH743zi2 = Board<NucleoH743zi2Wiring>;
