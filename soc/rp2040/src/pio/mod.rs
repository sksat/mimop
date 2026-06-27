//! RP2040 PIO — thin re-export over `essiun_rp_common::pio`.
//!
//! Phase R-4 / PIO P0: the PIO implementation (block / execute /
//! instruction / registers, ~7000 lines) has been hoisted to
//! `essiun_rp_common::pio` so RP2350 can instantiate the same
//! `PioBlock` for PIO0/PIO1/PIO2. RP2040 keeps the deep paths
//! (`essiun_rp2040::pio::execute::PioFifo`, etc.) live via these
//! sub-module re-exports — existing call sites and tests continue to
//! compile unchanged.
//!
//! RP2040 callers that construct a `PioBlock` keep using
//! `PioBlock::new()`, which defaults to the RP2040 register map.

pub use essiun_rp_common::pio::{
    PioRegMap, RP2040_PIO_MAP, RP2350_PIO_MAP, block, execute, instruction, registers,
};
