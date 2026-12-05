//! Standalone Hazard3 RV32IMAC, Zicsr and Zifencei M-mode interpreter.
//!
//! Instruction fetch reads live bus bytes on every step; buses must return
//! stores already made to executable memory. Timing is approximated as one
//! cycle per active step; `mcycle` does not advance during WFI sleep without
//! a wake event. RP2350 integration and its additional Zba/Zbb/Zbs/
//! Zbkb, Zcb/Zcmp, Xh3, U-mode/PMP, Xh3irq and debug features are future work.
//! The real RP2350 reports `misa = 0x40901105` (U and X); this standalone
//! implementation reports only its implemented extensions, `0x40001105`.

mod cache;
mod config;
mod csr;
pub mod decode;
mod exec;
mod hart;

pub use cache::DecodeCache;
pub use config::Hazard3Config;
pub use hart::{Hart, StepOutcome};
