//! RM0433 Rev 9 §19.1.2 Table 147 p.760. Interrupt positions, including reserved slots.
use crate::chip::Stm32h743;
use essiun_stm32_mainline::nvic::NvicGeometry;
pub const IRQ_COUNT: usize = Stm32h743::IRQ_COUNT;
pub type Nvic = essiun_stm32_mainline::nvic::Nvic<Stm32h743>;
pub type NvicState = essiun_stm32_mainline::nvic::NvicState<Stm32h743>;
