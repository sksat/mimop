//! STM32G071RB SoC model (RM0444), with tick-based execution, GPIO EXTI,
//! USART and timer pad routing, and system resets that preserve SRAM and host wires.
//! See the crate README for unsupported blocks and diagnostic behavior.
pub mod adc;
pub mod af;
pub mod bus;
pub mod dma_map;
pub mod elf;
pub mod exti;
pub mod gpio;
pub mod i2c;
mod lenient_policy;
mod lenient_reset_values;
pub mod memory_map;
mod pin_functions;
pub mod rcc;
pub mod snapshot;
pub mod spi;
pub mod state;
pub mod system;
pub mod tim;
pub mod usart;

pub mod board;
pub use board::{Board, Wiring};
