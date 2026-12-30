//! Standalone Hazard3 RV32IMAC, Zicsr, Zifencei, Zba, Zbb, Zbs,
//! Zbkb, Zcb, Zcmp and Xh3bextm M/U-mode interpreter.
//!
//! Instruction fetch reads live bus bytes on every step; buses must return
//! stores already made to executable memory. Timing is approximated as one
//! cycle per active step; `mcycle` does not advance during WFI or block sleep
//! without a wake event. Xh3irq and Xh3power model RP2350's 52 level interrupt
//! inputs, software dispatch, and block/unblock. Debug mode and triggers remain
//! unsupported. External power-controller handshakes are not modelled.
//! The reported `misa` is the RP2350 value, `0x40901105`.
//!
//! Zcmp executes one entire `cm.*` instruction per step. Hazard3 can take an
//! interrupt between its memory micro-ops and restart from the instruction
//! PC; this interpreter takes interrupts only between complete instructions.
//! Faults still retain earlier memory and register effects. Here each `cm.*`
//! advances `mcycle` and `minstret` by one. In RTL, `mcycle` counts clock
//! cycles (`hazard3_csr.v:430-431`) and `minstret` counts retiring micro-ops
//! (`hazard3_core.v:950`, `hazard3_csr.v:432-433`).
//!
//! Hazard3 RTL behavior that differs from the RISC-V specifications:
//! - U-mode interrupts still require `mstatus.MIE` (`hazard3_csr.v:1271`).
//! - NAPOT `pmpaddr` readback clears hidden low bits (`hazard3_pmp.v:132-143`).
//! - A 16-bit fetch can use the permission of a region matched only by `pc+2`
//!   (`hazard3_pmp.v` `check_i_match`), unlike the privileged specification.
//! - Data PMP matches the first byte only (`hazard3_pmp.v:204-213`); this is
//!   exact for the naturally aligned accesses issued by this interpreter.
//! - `cm.mvsa01` with equal saved registers runs both RTL micro-ops, leaving
//!   the register with `a1` (`hazard3_instr_decompress.v:392-405`); the Zcmp
//!   specification reserves this encoding.
//! - RP2350-E6 implements PMP permissions as X/W/R in bits 0/1/2; the default
//!   models this order. `Hazard3Config::pmp_standard_permissions` selects the
//!   standard R/W/X order corrected in Hazard3 7d37029. Hardwired config
//!   `0x1f` grants all three permissions in either order.

mod cache;
mod config;
mod csr;
pub mod decode;
pub mod exec;
mod hart;
mod irq;
mod pmp;

pub use cache::DecodeCache;
pub use config::{Hazard3Config, PmpHardwiredRegion};
pub use hart::{Hart, Priv, SleepMode, SleepState, StepOutcome};
