//! Comparable machine state for deterministic run boundary tests.
use crate::state::SleepKind;
use mimop_cortex_m::v6m::{CortexM0Plus, CpuState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub cpu: CpuState<CortexM0Plus>,
    pub tick: u64,
    pub executed: u64,
    pub halt: Option<String>,
    pub scs: String,
    pub flash: Vec<u8>,
    pub sram: Vec<u8>,
    pub rcc: [u32; 25],
    pub usart: [[u32; 12]; 5],
    pub dma: Vec<u32>,
    pub dmamux: Vec<u32>,
    pub adc: crate::adc::Adc,
    pub pin_tx: Vec<mimop_stm32_common::ip::serial::TxFrame>,
    pub bus_state: String,
    pub sleeping: Option<SleepKind>,
    pub event: bool,
    pub observed_nvic_pending: u32,
    pub observed_scb_pending: u32,
}
