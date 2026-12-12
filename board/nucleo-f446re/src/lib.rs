//! Nucleo-F446RE with UM1724 LD2, B1 and ST-LINK VCP wiring.
//! HSE is absent because ST-LINK MCO depends on revision and solder bridges.

use essiun_nucleo_f411re::{Nucleo64F4, NucleoProfile};

/// Nucleo-F446RE identity and saved-state schema.
pub struct NucleoF446re;

impl NucleoProfile for NucleoF446re {
    type Chip = essiun_stm32f446::Stm32f446;
    const ID: &'static str = "nucleo-f446re";
    const SCHEMA_VERSION: u32 = 1;
}

/// STM32F446RE machine with Nucleo-64 wiring.
pub type NucleoF446reSystem = Nucleo64F4<NucleoF446re>;
