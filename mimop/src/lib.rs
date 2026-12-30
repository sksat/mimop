//! # mimop
//!
//! mimop is a deterministic microcontroller emulator for the RP2040, the
//! RP2350 (Arm Cortex-M33 and RISC-V Hazard3), STM32F103 (Arm Cortex-M3), STM32F411, STM32F446 and STM32L476 (Arm Cortex-M4F),
//! STM32G071 (Arm Cortex-M0+), STM32H743/H753 (Arm Cortex-M7), nRF52840, CH32X035 and the ATmega328P, built for testing firmware on a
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
//! | [`stm32f4`] | `mimop-stm32f4` | STM32F411 and STM32F446 SoCs (Cortex-M4F) |
//! | [`stm32h743`] | `mimop-stm32h743` | STM32H743/H753 SoC (Cortex-M7) |
//! | [`stm32g071`] | `mimop-stm32g071` | STM32G071 SoC (Cortex-M0+) |
//! | [`stm32l476`] | `mimop-stm32l476` | STM32L476 SoC (Cortex-M4F) |
//! | [`stm32f103`] | `mimop-stm32f103` | STM32F103 SoC (Cortex-M3) |
//! | [`atmega328p`] | `mimop-atmega328p` | ATmega328P SoC (AVR) |
//! | [`nrf52840`] | `mimop-nrf52840` | nRF52840 (Cortex-M4F) |
//! | [`ch32x035`] | `mimop-ch32x035` | CH32X035 (QingKe V4C) |
//! | [`scenario`] | `mimop-scenario` | async Rust scenarios and optional TypeScript |
//! | [`boards`] | `mimop-rp-pico`, `mimop-rp-pico2`, `mimop-xiao-rp2040`, `mimop-xiao-rp2350`, `mimop-arduino-uno`, `mimop-nucleo-f411re`, `mimop-nucleo-f446re`, `mimop-nucleo-g071rb`, `mimop-nucleo-l476rg`, `mimop-nucleo-h743zi2`, `mimop-blue-pill`, `mimop-nrf52840-dk`, `mimop-xiao-nrf52840`, `mimop-xiao-ch32x035` | board profiles |
//! | `coverage` (cli) | `mimop-coverage` | firmware coverage and virtual-time profiling |
//! | [`record`] | `mimop-record` | timed inputs, VCD and pcap recording and replay |

pub use mimop_atmega328p as atmega328p;
pub use mimop_ch32x035 as ch32x035;
pub use mimop_circuit as circuit;
pub use mimop_core as core;
#[cfg(feature = "cli")]
pub use mimop_coverage as coverage;
pub use mimop_nrf52840 as nrf52840;
pub use mimop_record as record;
pub use mimop_rp2040 as rp2040;
pub use mimop_rp2350 as rp2350;
pub use mimop_scenario as scenario;
pub use mimop_stm32f4 as stm32f4;
pub use mimop_stm32f103 as stm32f103;
pub use mimop_stm32g071 as stm32g071;
pub use mimop_stm32h743 as stm32h743;
pub use mimop_stm32l476 as stm32l476;

/// Board profiles: a SoC plus its fixed on-board wiring.
pub mod boards {
    pub use mimop_arduino_uno as arduino_uno;
    pub use mimop_blue_pill as blue_pill;
    pub use mimop_nrf52840_dk as nrf52840_dk;
    pub use mimop_nucleo_f411re as nucleo_f411re;
    pub use mimop_nucleo_f446re as nucleo_f446re;
    pub use mimop_nucleo_g071rb as nucleo_g071rb;
    pub use mimop_nucleo_h743zi2 as nucleo_h743zi2;
    pub use mimop_nucleo_h743zi2 as nucleo_h753zi;
    pub use mimop_nucleo_l476rg as nucleo_l476rg;
    pub use mimop_rp_pico as rp_pico;
    pub use mimop_rp_pico2 as rp_pico2;
    pub use mimop_xiao_ch32x035 as xiao_ch32x035;
    pub use mimop_xiao_nrf52840 as xiao_nrf52840;
    pub use mimop_xiao_rp2040 as xiao_rp2040;
    pub use mimop_xiao_rp2350 as xiao_rp2350;
}

#[path = "manifest.rs"]
pub mod project;
#[doc(hidden)]
pub mod web_json;
