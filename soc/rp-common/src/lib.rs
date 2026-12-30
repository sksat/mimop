//! Shared Raspberry Pi RP-family SoC building blocks.
//!
//! Home for fabric/peripheral logic that is Raspberry Pi *custom* IP
//! shared between RP2040 and RP2350 — distinct from `peripheral-ip`,
//! which hosts industry-standard IP blocks (PL011, ...) per DESIGN.md
//! §10.10. SoC differences are absorbed via constructor parameters
//! (e.g. [`bus::MemoryMap`]); per-SoC register-offset decode stays in
//! the SoC crates (2026-06 refactor, X-B1).
//!
//! Deliberately minimal: extracted along the "RP2350 LED blink" vertical
//! slice, plus the core1 boot ROM launch protocol ([`multicore`]) that both
//! SoCs' ROMs implement identically. `BankTracker`/`ArbitratedBus` (SRAM
//! contention modelling) stay in `soc/rp2040` until RP2350 needs them.

pub mod adc;
pub mod bus;
pub mod dma;
pub mod elf;
pub mod errata;
pub mod gpio;
pub mod io_bank;
pub mod lenient_mmio;
pub mod memory;
pub mod multicore;
pub mod pads;
pub mod pio;
pub mod pwm;
pub mod spi;
pub mod uart;
pub mod usb;
pub mod write_kind;
