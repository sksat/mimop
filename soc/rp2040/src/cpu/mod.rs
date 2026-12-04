pub mod exception;
pub use essiun_cortex_m::v6m::{decode, decode_cache, execute};

pub mod state {
    use essiun_cortex_m::v6m::CortexM0Plus;
    pub use essiun_cortex_m::v6m::state::*;

    pub type Apsr = essiun_cortex_m::v6m::state::Apsr<CortexM0Plus>;
    pub type Registers = essiun_cortex_m::v6m::state::Registers<CortexM0Plus>;
    pub type CpuState = essiun_cortex_m::v6m::state::CpuState<CortexM0Plus>;
}

pub use state::{Apsr, CpuState, ExecMode, Registers};
