//! ARMv6-M (Cortex-M0 / M0+) core: register state, Thumb decoder, PC-tagged
//! decode cache, executor, exception entry / return, and per-core SCS.
//! Fused loops belong to the embedding SoC (DESIGN.md §10.13).

pub mod decode;
pub mod decode_cache;
pub mod exc_return;
pub mod exception;
pub mod execute;
pub mod nvic;
pub mod scs;
pub mod state;
pub mod systick;

/// Static ARMv6-M implementation profile. Cortex-M0 and M0+ differ in
/// optional features (unprivileged Thread mode, VTOR, MPU); STM32 M0 parts
/// will express those here as associated constants, without `dyn`.
///
/// Being generic over the profile also keeps the state and executor code
/// monomorphized in the embedding SoC crate's codegen unit, as it was before
/// the core left the SoC crate; non-generic code would reach the SoC's fused
/// loops only through thin-LTO import (DESIGN.md §10.13).
pub trait V6mProfile: 'static + Copy + std::fmt::Debug + Eq + Default {}

/// Cortex-M0+ profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CortexM0Plus;

impl V6mProfile for CortexM0Plus {}

pub use state::{Apsr, CpuState, ExecMode, Registers};
