//! Static board metadata vocabulary.
//!
//! UI-10: the definitions moved to [`mimop_core::board`] so RP2350 board
//! profiles (`board/xiao-rp2350`) can declare a `PIN_MAP` without depending on
//! the RP2040 SoC crate — board profiles are a SoC-agnostic layer (DESIGN.md
//! §7.1). This module keeps re-exporting them under the historical
//! `mimop_rp2040::board::…` path so existing RP2040 board crates and their
//! tests are unaffected.
pub use mimop_core::board::{BoardMeta, PinFunction, PinMapping};
