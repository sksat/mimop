//! STM32H743ZI rev V device bus. One virtual tick is one CPU clock.
pub mod bus;
pub mod chip;
pub mod dbgmcu;
pub mod flash_interface;
pub mod gpio;
pub mod lenient_policy;
pub mod lenient_reset_values;
pub mod memory_map;
pub mod pwr;
pub mod rcc;
pub mod silicon_map;
pub mod syscfg;
pub mod usart;
