//! ARMv6-M core state, Thumb execution, and exception behavior (ARM ARM B1.5).
//! This module owns the SCS, pending-exception arbitration, and exception entry
//! and return. The embedding SoC owns PPB address routing, virtual time and
//! deadlines, debug halt, reset, and fused execution loops. It supplies the
//! SysTick external-reference period and SYST_CALIB value when creating an SCS.

pub mod decode;
pub mod decode_cache;
pub mod exc_return;
pub mod exception;
pub mod execute;
pub mod fault;
pub mod nvic;
pub mod pmsav6;
pub mod protection;
pub mod scs;
pub mod state;
pub mod systick;

/// Static core profile for monomorphized ARMv6-M execution in an embedding SoC.
pub trait V6mProfile: 'static + Copy + std::fmt::Debug + Eq + Default {}

/// Cortex-M0+ profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct CortexM0Plus;

impl V6mProfile for CortexM0Plus {}

/// Architectural register and execution state used by the embedding SoC.
pub use state::{Apsr, CpuState, ExecMode, Registers};

pub mod debug_regs;
