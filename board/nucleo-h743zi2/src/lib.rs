//! Board profile for the ST Nucleo-H743ZI2 (UM2407 §§6–7).
use mimop_stm32h743::{
    Part,
    mb1364::{Mb1364, Model},
};
pub enum H743zi2 {}
impl Model for H743zi2 {
    const PART: Part = Part::H743;
    const BOARD_ID: &'static str = "nucleo-h743zi2";
}
pub type NucleoH743zi2System = Mb1364<H743zi2>;
