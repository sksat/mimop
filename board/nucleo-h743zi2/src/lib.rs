//! Board profile for the ST Nucleo-H743ZI2 (UM2407 §§6–7).
use mimop_stm32h743::{Board, Part, Wiring};
pub enum H743zi2 {}
impl Wiring for H743zi2 {
    fn connect(board: &mut Board<Self>) {
        board.connect_mb1364();
    }
    const PART: Part = Part::H743;
    const BOARD_ID: &'static str = "nucleo-h743zi2";
}
pub type NucleoH743zi2System = Board<H743zi2>;
