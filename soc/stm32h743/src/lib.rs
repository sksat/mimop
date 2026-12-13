//! STM32H743ZI rev V. One instruction takes one sys_d1cpre_ck tick.
//! Flash wait states, cache timing and dual issue do not affect virtual time.
pub mod bus;
pub mod chip;
pub mod cpu;
pub mod cpu_bus;
pub mod dbgmcu;
pub mod elf;
mod exception;
pub mod exti;
pub mod flash_interface;
pub mod gpio;
pub mod lenient_policy;
pub mod lenient_reset_values;
pub mod memory_map;
pub mod nvic;
mod poll_ff;
pub mod pwr;
pub mod rcc;
pub mod scs;
pub mod silicon_map;
pub mod sleep;
pub mod snapshot;
pub mod state;
pub mod syscfg;
pub mod system;
pub mod tim;
pub mod usart;
