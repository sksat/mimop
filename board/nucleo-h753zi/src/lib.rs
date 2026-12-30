//! Board profile for the ST Nucleo-H753ZI (UM2407 §§6–7).
use mimop_stm32h743::{Board, Part, Wiring};
pub enum H753zi {}
impl Wiring for H753zi {
    fn connect(board: &mut Board<Self>) {
        board.connect_mb1364();
    }
    const PART: Part = Part::H753;
    const BOARD_ID: &'static str = "nucleo-h753zi";
}
pub type NucleoH753ziSystem = Board<H753zi>;
