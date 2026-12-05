//! Standalone Hazard3 RV32IMAC, Zicsr and Zifencei M/U-mode interpreter.
//!
//! Instruction fetch reads live bus bytes on every step; buses must return
//! stores already made to executable memory. Timing is approximated as one
//! cycle per active step; `mcycle` does not advance during WFI sleep without
//! a wake event. RP2350 integration and its additional Zba/Zbb/Zbs/
//! Zbkb, Zcb/Zcmp, Xh3irq and debug features are future work.
//! The reported `misa` is the RP2350 value, `0x40901105`.
//!
//! Hazard3 RTL behavior that differs from the RISC-V privileged specification:
//! - U-mode interrupts still require `mstatus.MIE` (`hazard3_csr.v:1271`).
//! - NAPOT `pmpaddr` readback clears hidden low bits (`hazard3_pmp.v:132-143`).
//! - Data PMP matches the first byte only (`hazard3_pmp.v:204-213`); this is
//!   exact for the naturally aligned accesses issued by this interpreter.
//! - RP2350-E6 implements PMP permissions as X/W/R in bits 0/1/2, rather
//!   than the later corrected Hazard3 order (RP2350 datasheet erratum E6;
//!   upstream Hazard3 commit 7d37029). Hardwired config `0x1f` grants all
//!   three permissions and is order independent.

mod cache;
mod config;
mod csr;
pub mod decode;
mod exec;
mod hart;
mod pmp;

pub use cache::DecodeCache;
pub use config::{Hazard3Config, PmpHardwiredRegion};
pub use hart::{Hart, Priv, StepOutcome};
