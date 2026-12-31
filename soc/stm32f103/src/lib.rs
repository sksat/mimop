//! Emulator for the STM32F103C8 SoC (RM0008 Rev 21, DS5319 Table 5). One executed instruction is one HCLK tick.
pub mod adc;
pub mod af;
pub mod afio;
pub mod bus;
pub use mimop::components::bus_wiring::PinWiring;
pub mod chip;
pub mod cpu;
pub mod cpu_bus;
pub mod dbgmcu;
pub mod elf;
pub(crate) mod exception;
pub mod exti;
pub mod flash_interface;
pub mod gpio;
pub mod i2c;
pub mod lenient_policy;
#[doc(hidden)]
pub mod lenient_reset_values;
pub mod memory_map;
pub mod nvic;
mod pin_functions;
mod poll_ff;
pub mod pwr;
pub mod rcc;
pub mod scs;
pub mod silicon_map;
pub mod sleep;
pub mod snapshot;
pub mod spi;
pub mod state;
pub mod system;
pub mod tim;
pub mod usart;

pub use mimop_stm32_common::ip::merge;

pub mod board;
pub use board::{Board, Wiring};
