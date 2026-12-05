/// RP2040 NVIC with 32 external IRQs, including six software IRQs.
pub type Nvic = essiun_cortex_m::v6m::nvic::Nvic<32>;
