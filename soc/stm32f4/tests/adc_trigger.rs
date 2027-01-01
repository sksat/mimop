const HAS_TIM8: bool = false;
use mimop_stm32f4::{gpio::PortId, system::Stm32f411System as System};
#[path = "common/adc_trigger.rs"]
mod adc_trigger;
