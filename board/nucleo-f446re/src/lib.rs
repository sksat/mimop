//! Board profile for the Nucleo-F446RE with UM1724 LD2, B1 and ST-LINK VCP wiring.
//! UM1724 Rev 17 §7.9.1: MB1136 C-02 and later route the 8 MHz ST-LINK MCO to OSC_IN.

use mimop_stm32f4::{Board, Wiring};

pub struct NucleoF446re;

impl Wiring for NucleoF446re {
    type Chip = mimop_stm32f4::f446::Stm32f446;
    const ID: &'static str = "nucleo-f446re";
    const SCHEMA_VERSION: u32 = 10;
}

pub type NucleoF446reSystem = Board<NucleoF446re>;
