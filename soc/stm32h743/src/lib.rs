//! Emulator for the STM32H743ZI and STM32H753ZI rev V. One instruction takes one sys_d1cpre_ck tick.
//! Flash wait states, cache timing and dual issue do not affect virtual time.
pub mod adc;
pub mod af;
mod axi;
pub mod bus;
mod dac;
mod hrtim;
pub use mimop::components::bus_wiring::PinWiring;
pub mod chip;
pub mod cpu;
pub mod cpu_bus;
pub mod dbgmcu;
pub mod elf;
mod exception;
pub mod exti;
pub mod flash_interface;
pub mod gpio;
pub mod i2c;
pub mod lenient_policy;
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
pub mod syscfg;
pub mod system;
pub mod tim;
pub mod usart;

/// RM0433 device line, independent of the shared Cortex-M7 machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Part {
    H743,
    H753,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Package {
    Lqfp144,
    Tfbga240,
}

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub part: Part,
    pub package: Package,
    pub hse_hz: Option<u32>,
    pub hse_bypass: bool,
    pub lse_hz: Option<u32>,
}

pub mod mb1364;
pub use mb1364::{Mb1364 as Board, Model as Wiring};
