use crate::bus::Stm32g071Bus;
use essiun_core::{board::FaultPolicy, lenient_mmio::LenientMmioState, time::Tick};
use essiun_cortex_m::v6m::{CortexM0Plus, CpuState, scs::Scs};

pub const STM32G071_STATE_SCHEMA_VERSION: u32 = 4;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Stm32g071State {
    pub(crate) cpu: CpuState<CortexM0Plus>,
    pub(crate) bus: Stm32g071Bus,
    pub(crate) scs: Scs<32>,
    pub(crate) mpu: crate::system::Mpu,
    pub(crate) lenient_mmio: Option<LenientMmioState>,
    pub(crate) tick: Tick,
    pub(crate) executed: u64,
    pub(crate) halt: Option<String>,
    pub(crate) hse_hz: Option<u32>,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) sleeping: bool,
    pub(crate) event: bool,
    pub(crate) observed_nvic_pending: u32,
    pub(crate) observed_scb_pending: u32,
}
