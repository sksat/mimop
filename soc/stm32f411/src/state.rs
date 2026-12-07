//! Version 1 STM32F411 architectural state.
use crate::{bus::Stm32f411Bus, cpu::CpuState, scs::Scs, sleep::SleepState};
use essiun_core::{board::FaultPolicy, time::Tick};

pub const STM32F411_STATE_SCHEMA_VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Stm32f411StateV1 {
    pub(crate) cpu: CpuState,
    pub(crate) bus: Stm32f411Bus,
    pub(crate) scs: Scs,
    pub(crate) tick: Tick,
    pub(crate) halt: Option<String>,
    pub(crate) executed: u64,
    pub(crate) hse_hz: Option<u32>,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) sleep: SleepState,
}
