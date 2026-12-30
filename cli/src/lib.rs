//! # mimop
//!
//! mimop is a deterministic microcontroller emulator for the RP2040, the
//! RP2350 (Arm Cortex-M33 and RISC-V Hazard3), STM32F103 (Arm Cortex-M3), STM32F411, STM32F446 and STM32L476 (Arm Cortex-M4F),
//! STM32G071 (Arm Cortex-M0+), STM32H743/H753 (Arm Cortex-M7), and the ATmega328P, built for testing firmware on a
//! host and in the browser (WebAssembly).
//!
//! This crate is the single entry point: it re-exports the SoC, board and
//! circuit crates so that depending on `mimop` is enough, and it also
//! ships the `mimop` command-line runner, debugger and test harness
//! (`cargo install mimop`).
//!
//! | Module | Crate | Contents |
//! |---|---|---|
//! | [`core`] | `mimop-core` | `BoardSystem`, virtual time, bus traits, assert DSL |
//! | [`circuit`] | `mimop-circuit` | external circuit model (LEDs, buttons) |
//! | [`rp2040`] | `mimop-rp2040` | RP2040 SoC (Cortex-M0+ ×2, PIO, DMA, peripherals) |
//! | [`rp2350`] | `mimop-rp2350` | RP2350 SoC (Cortex-M33 ×2 with FPU/DSP and MPU, or Hazard3; PIO, DMA) |
//! | [`stm32f411`] | `mimop-stm32f411` | STM32F411 SoC (Cortex-M4F) |
//! | [`stm32f446`] | `mimop-stm32f446` | STM32F446 SoC (Cortex-M4F) |
//! | [`stm32h743`] | `mimop-stm32h743` | STM32H743/H753 SoC (Cortex-M7) |
//! | [`stm32g071`] | `mimop-stm32g071` | STM32G071 SoC (Cortex-M0+) |
//! | [`stm32l476`] | `mimop-stm32l476` | STM32L476 SoC (Cortex-M4F) |
//! | [`stm32f103`] | `mimop-stm32f103` | STM32F103 SoC (Cortex-M3) |
//! | [`atmega328p`] | `mimop-atmega328p` | ATmega328P SoC (AVR) |
//! | [`boards`] | `mimop-rp-pico`, `mimop-rp-pico2`, `mimop-xiao-rp2040`, `mimop-xiao-rp2350`, `mimop-arduino-uno`, `mimop-nucleo-f411re`, `mimop-nucleo-f446re`, `mimop-nucleo-g071rb`, `mimop-nucleo-l476rg`, `mimop-nucleo-h743zi2`, `mimop-blue-pill` | board profiles |
//! | [`coverage`] | `mimop-coverage` | firmware coverage and virtual-time profiling |
//! | [`wave`] | `mimop-wave` | waveform capture and export |

pub use mimop_atmega328p as atmega328p;
pub use mimop_circuit as circuit;
pub use mimop_core as core;
pub use mimop_coverage as coverage;
pub use mimop_rp2040 as rp2040;
pub use mimop_rp2350 as rp2350;
pub use mimop_stm32f103 as stm32f103;
pub use mimop_stm32f411 as stm32f411;
pub use mimop_stm32f446 as stm32f446;
pub use mimop_stm32g071 as stm32g071;
pub use mimop_stm32h743 as stm32h743;
pub use mimop_stm32l476 as stm32l476;
pub use mimop_wave as wave;

/// Board profiles: a SoC plus its fixed on-board wiring.
pub mod boards {
    pub use mimop_arduino_uno as arduino_uno;
    pub use mimop_blue_pill as blue_pill;
    pub use mimop_nucleo_f411re as nucleo_f411re;
    pub use mimop_nucleo_f446re as nucleo_f446re;
    pub use mimop_nucleo_g071rb as nucleo_g071rb;
    pub use mimop_nucleo_h743zi2 as nucleo_h743zi2;
    pub use mimop_nucleo_h743zi2 as nucleo_h753zi;
    pub use mimop_nucleo_l476rg as nucleo_l476rg;
    pub use mimop_rp_pico as rp_pico;
    pub use mimop_rp_pico2 as rp_pico2;
    pub use mimop_xiao_rp2040 as xiao_rp2040;
    pub use mimop_xiao_rp2350 as xiao_rp2350;
}
