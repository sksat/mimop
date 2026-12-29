pub mod exception;
pub use mimop_cortex_m::v6m::{decode, decode_cache, execute};

pub mod state {
    use mimop_cortex_m::v6m::CortexM0Plus;
    pub use mimop_cortex_m::v6m::state::*;

    pub type Apsr = mimop_cortex_m::v6m::state::Apsr<CortexM0Plus>;
    pub type Registers = mimop_cortex_m::v6m::state::Registers<CortexM0Plus>;
    pub type CpuState = mimop_cortex_m::v6m::state::CpuState<CortexM0Plus>;
}

pub use state::{Apsr, CpuState, ExecMode, Registers};
