//! RP2040 SoC emulator (dual Cortex-M0+) for the mimop microcontroller emulator.

pub mod adc;
pub mod bmp_server;
pub mod board;
pub mod boot2;
pub mod bootrom;
pub mod bus;
pub mod clocks;
pub mod core;
pub mod core_debug;
// CPU docs are deferred while these modules move into a shared Cortex-M crate;
// remove this allow when their doc comments are fixed.
#[allow(rustdoc::broken_intra_doc_links)]
pub mod cpu;
pub mod debugger;
pub mod dma;
pub mod elf;
pub mod errata;
pub mod i2c;
pub mod isa_spec;
pub mod leniency;
#[doc(hidden)]
pub mod lenient_reset_values;
pub mod multicore;
pub mod nvic;
pub mod pio;
pub mod pll;
pub mod psm;
pub mod pwm;
pub mod qspi;
pub mod resets;
pub mod rtc;
pub mod silicon_map;
pub mod sio;
pub mod snapshot;
pub mod spi;
pub mod state;
pub mod stubs;
pub mod syscfg;
pub mod system;
pub mod tbman;
pub mod timer;
pub mod uart;
pub mod vreg;
pub mod watchdog;
pub mod xosc;

pub mod semihosting;

pub use board::{Board, Wiring};
