//! STM32L476.svd interrupt positions. Slot 79 is reserved.
use mimop_cortex_m::v7m::nvic::NvicGeometry;
pub const IRQ_COUNT: usize = 82;
/// Positions the SoC drives directly; `IRQ_NAMES` pins them to the SVD.
pub mod irq {
    pub const RCC: usize = 5;
    pub const EXTI_GPIO: [usize; 7] = [6, 7, 8, 9, 10, 23, 40];
    pub const USART: [usize; 6] = [37, 38, 39, 70, 52, 53];
}
pub const IMPLEMENTED: [u32; 3] = [!0, !0, 0x37fff];
pub const IRQ_NAMES: [Option<&str>; IRQ_COUNT] = [
    Some("WWDG"),
    Some("PVD_PVM"),
    Some("TAMP_STAMP"),
    Some("RTC_WKUP"),
    Some("FLASH"),
    Some("RCC"),
    Some("EXTI0"),
    Some("EXTI1"),
    Some("EXTI2"),
    Some("EXTI3"),
    Some("EXTI4"),
    Some("DMA1_CH1"),
    Some("DMA1_CH2"),
    Some("DMA1_CH3"),
    Some("DMA1_CH4"),
    Some("DMA1_CH5"),
    Some("DMA1_CH6"),
    Some("DMA1_CH7"),
    Some("ADC1_2"),
    Some("CAN1_TX"),
    Some("CAN1_RX0"),
    Some("CAN1_RX1"),
    Some("CAN1_SCE"),
    Some("EXTI9_5"),
    Some("TIM1_BRK_TIM15"),
    Some("TIM1_UP_TIM16"),
    Some("TIM1_TRG_COM_TIM17"),
    Some("TIM1_CC"),
    Some("TIM2"),
    Some("TIM3"),
    Some("TIM4"),
    Some("I2C1_EV"),
    Some("I2C1_ER"),
    Some("I2C2_EV"),
    Some("I2C2_ER"),
    Some("SPI1"),
    Some("SPI2"),
    Some("USART1"),
    Some("USART2"),
    Some("USART3"),
    Some("EXTI15_10"),
    Some("RTC_ALARM"),
    Some("DFSDM1_FLT3"),
    Some("TIM8_BRK"),
    Some("TIM8_UP"),
    Some("TIM8_TRG_COM"),
    Some("TIM8_CC"),
    Some("ADC3"),
    Some("FMC"),
    Some("SDMMC1"),
    Some("TIM5"),
    Some("SPI3"),
    Some("UART4"),
    Some("UART5"),
    Some("TIM6_DACUNDER"),
    Some("TIM7"),
    Some("DMA2_CH1"),
    Some("DMA2_CH2"),
    Some("DMA2_CH3"),
    Some("DMA2_CH4"),
    Some("DMA2_CH5"),
    Some("DFSDM1_FLT0"),
    Some("DFSDM1_FLT1"),
    Some("DFSDM1_FLT2"),
    Some("COMP"),
    Some("LPTIM1"),
    Some("LPTIM2"),
    Some("OTG_FS"),
    Some("DMA2_CH6"),
    Some("DMA2_CH7"),
    Some("LPUART1"),
    Some("QUADSPI"),
    Some("I2C3_EV"),
    Some("I2C3_ER"),
    Some("SAI1"),
    Some("SAI2"),
    Some("SWPMI1"),
    Some("TSC"),
    Some("LCD"),
    None,
    Some("RNG"),
    Some("FPU"),
];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stm32l476Irqs;

impl NvicGeometry for Stm32l476Irqs {
    type Words = [u32; 3];
    type Priorities = [u8; IRQ_COUNT];
    const IRQ_COUNT: usize = IRQ_COUNT;
    // PM0214 §4.3.7
    const PRIORITY_BITS: u32 = 4;
    const IMPLEMENTED: &'static [u32] = &IMPLEMENTED;
}

/// Model ISER, ICER, ISPR, ICPR, IABR, IPR and STIR for STM32L476.svd positions (DDI 0403E B3.4).
pub type Nvic = mimop_cortex_m::v7m::nvic::Nvic<Stm32l476Irqs>;
/// Raw NVIC register and line state at a snapshot boundary (DDI 0403E B3.4).
pub type NvicState = mimop_cortex_m::v7m::nvic::NvicState<Stm32l476Irqs>;

#[cfg(test)]
mod tests {
    use super::{IRQ_NAMES, irq};

    #[test]
    fn driven_positions_match_svd_names() {
        assert_eq!(IRQ_NAMES[irq::RCC], Some("RCC"));
        let exti = [
            "EXTI0",
            "EXTI1",
            "EXTI2",
            "EXTI3",
            "EXTI4",
            "EXTI9_5",
            "EXTI15_10",
        ];
        for (i, name) in irq::EXTI_GPIO.into_iter().zip(exti) {
            assert_eq!(IRQ_NAMES[i], Some(name));
        }
        for (i, name) in irq::USART
            .into_iter()
            .zip(["USART1", "USART2", "USART3", "LPUART1", "UART4", "UART5"])
        {
            assert_eq!(IRQ_NAMES[i], Some(name));
        }
    }
}
