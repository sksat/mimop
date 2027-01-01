//! ATmega328P (AVR) SoC emulator for the mimop microcontroller emulator.

pub mod adc;
pub mod analog_comparator;
pub mod bus;
pub mod cpu;
pub mod eeprom;
pub mod errata;
pub mod extint;
pub mod flash_controller;
pub mod gpio;
pub mod interrupt;
mod pin_functions;
pub mod reset;
pub mod spi;
pub mod state;
pub mod system;
pub mod timer;
pub mod twi;
pub mod usart;
pub mod watchdog;

pub mod board;
pub use board::{Board, Wiring};
