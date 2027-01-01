const HAS_TIM8: bool = true;
use mimop_stm32f4::{f446::Stm32f446System as System, gpio::PortId};
#[path = "common/adc_trigger.rs"]
mod adc_trigger;
