//! # essiun
//!
//! essiun is a deterministic microcontroller emulator for the RP2040, the
//! RP2350 (Arm cores), STM32F103 (Arm Cortex-M3), STM32F411, STM32F446 and STM32L476 (Arm Cortex-M4F),
//! STM32G071 (Arm Cortex-M0+), STM32H743/H753 (Arm Cortex-M7), and the ATmega328P, built for testing firmware on a
//! host and in the browser (WebAssembly).
//!
//! This crate is the single entry point: it re-exports the SoC, board and
//! circuit crates so that depending on `essiun` is enough, and it also
//! ships the `essiun` command-line runner, debugger and test harness
//! (`cargo install essiun`).
//!
//! | Module | Crate | Contents |
//! |---|---|---|
//! | [`core`] | `essiun-core` | `BoardSystem`, virtual time, bus traits, assert DSL |
//! | [`circuit`] | `essiun-circuit` | external circuit model (LEDs, buttons) |
//! | [`rp2040`] | `essiun-rp2040` | RP2040 SoC (Cortex-M0+ ×2, PIO, DMA, peripherals) |
//! | [`rp2350`] | `essiun-rp2350` | RP2350 SoC (Cortex-M33 ×2, FPU/DSP, MPU, PIO, DMA) |
//! | [`stm32f411`] | `essiun-stm32f411` | STM32F411 SoC (Cortex-M4F) |
//! | [`stm32f446`] | `essiun-stm32f446` | STM32F446 SoC (Cortex-M4F) |
//! | [`stm32h743`] | `essiun-stm32h743` | STM32H743/H753 SoC (Cortex-M7) |
//! | [`stm32g071`] | `essiun-stm32g071` | STM32G071 SoC (Cortex-M0+) |
//! | [`stm32l476`] | `essiun-stm32l476` | STM32L476 SoC (Cortex-M4F) |
//! | [`stm32f103`] | `essiun-stm32f103` | STM32F103 SoC (Cortex-M3) |
//! | [`atmega328p`] | `essiun-atmega328p` | ATmega328P SoC (AVR) |
//! | [`boards`] | `essiun-rp-pico`, `essiun-rp-pico2`, `essiun-xiao-rp2040`, `essiun-xiao-rp2350`, `essiun-arduino-uno`, `essiun-nucleo-f411re`, `essiun-nucleo-f446re`, `essiun-nucleo-g071rb`, `essiun-nucleo-l476rg`, `essiun-nucleo-h743zi2`, `essiun-blue-pill` | board profiles |
//! | [`coverage`] | `essiun-coverage` | firmware coverage and virtual-time profiling |
//! | [`wave`] | `essiun-wave` | waveform capture and export |

pub use essiun_atmega328p as atmega328p;
pub use essiun_circuit as circuit;
pub use essiun_core as core;
pub use essiun_coverage as coverage;
pub use essiun_rp2040 as rp2040;
pub use essiun_rp2350 as rp2350;
pub use essiun_stm32f103 as stm32f103;
pub use essiun_stm32f411 as stm32f411;
pub use essiun_stm32f446 as stm32f446;
pub use essiun_stm32g071 as stm32g071;
pub use essiun_stm32h743 as stm32h743;
pub use essiun_stm32l476 as stm32l476;
pub use essiun_wave as wave;

/// Board profiles: a SoC plus its fixed on-board wiring.
pub mod boards {
    pub use essiun_arduino_uno as arduino_uno;
    pub use essiun_blue_pill as blue_pill;
    pub use essiun_nucleo_f411re as nucleo_f411re;
    pub use essiun_nucleo_f446re as nucleo_f446re;
    pub use essiun_nucleo_g071rb as nucleo_g071rb;
    pub use essiun_nucleo_h743zi2 as nucleo_h743zi2;
    pub use essiun_nucleo_h743zi2 as nucleo_h753zi;
    pub use essiun_nucleo_l476rg as nucleo_l476rg;
    pub use essiun_rp_pico as rp_pico;
    pub use essiun_rp_pico2 as rp_pico2;
    pub use essiun_xiao_rp2040 as xiao_rp2040;
    pub use essiun_xiao_rp2350 as xiao_rp2350;
}
