//! Board profile for the Nucleo-F446RE with UM1724 LD2, B1 and ST-LINK VCP wiring.
//! UM1724 Rev 17 §7.9.1: MB1136 C-02 and later route the 8 MHz ST-LINK MCO to OSC_IN.

use mimop_stm32f4::nucleo::{Nucleo64F4, NucleoF446re};
pub type NucleoF446reSystem = Nucleo64F4<NucleoF446re>;
