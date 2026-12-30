//! RM0433 Rev 9 §19.1.2 Table 147 p.760. Interrupt positions, including reserved slots.
use crate::chip::Stm32h743;
use mimop_cortex_m::mainline::nvic::NvicGeometry;
pub const IRQ_COUNT: usize = Stm32h743::IRQ_COUNT;
pub type Nvic = mimop_cortex_m::mainline::nvic::Nvic<Stm32h743>;
pub type NvicState = mimop_cortex_m::mainline::nvic::NvicState<Stm32h743>;
