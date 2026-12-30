//! Board profile for the ST Nucleo-H753ZI (UM2407 §§6–7).
use mimop_stm32h743::{
    Part,
    mb1364::{Mb1364, Model},
};
pub enum H753zi {}
impl Model for H753zi {
    const PART: Part = Part::H753;
    const BOARD_ID: &'static str = "nucleo-h753zi";
}
pub type NucleoH753ziSystem = Mb1364<H753zi>;
