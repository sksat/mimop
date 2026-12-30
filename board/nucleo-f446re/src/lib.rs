//! Nucleo-F446RE with UM1724 LD2, B1 and ST-LINK VCP wiring.
//! UM1724 Rev 17 §7.9.1: MB1136 C-02 and later route the 8 MHz ST-LINK MCO to OSC_IN.

use mimop_nucleo_f411re::{Nucleo64F4, NucleoProfile};

/// Nucleo-F446RE identity and saved-state schema.
pub struct NucleoF446re;

impl NucleoProfile for NucleoF446re {
    type Chip = mimop_stm32f446::Stm32f446;
    const ID: &'static str = "nucleo-f446re";
    const SCHEMA_VERSION: u32 = 6;
}

/// STM32F446RE machine with Nucleo-64 wiring.
pub type NucleoF446reSystem = Nucleo64F4<NucleoF446re>;
