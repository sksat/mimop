//! STM32F411 silicon tables.
mod lenient_policy;
mod lenient_reset_values;
pub mod nvic;
pub mod silicon_map;
use crate::chip::F4Chip;
use crate::{af, dma_map, gpio::PortId, rcc, tim::TimId, usart::UsartId};
use mimop_cortex_m::v7m::V7mChip;
/// Selects the shared Mainline glue for this SoC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stm32f411;

impl V7mChip for Stm32f411 {
    const SUPPORTS_DEEP_SLEEP: bool = true;
    type Profile = mimop_cortex_m::v7m::CortexM4F;
    type Irqs = crate::f411::nvic::Stm32f411Irqs;
    type Core = mimop_cortex_m::v7m::scs::CortexM4r0p1Scs;
    // RM0383 clock tree, SysTick = AHB/8.
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    // Preserve the F411 model’s 12.5 MHz HCLK/8 calibration despite RM0383 §10.1.2 listing 10500.
    const SYSTICK_CALIB: u32 = 12500;
    const MPU_REGIONS: usize = 8;
    const MPU_RAZ_WI: bool = false;
}

mod pin_functions;

impl F4Chip for Stm32f411 {
    const USART_HALFWORD: bool = true;
    const NAME: &'static str = "Stm32f411";
    const PIN_SIGNALS: &'static mimop_stm32_common::pin_functions::Signals = pin_functions::SIGNALS;
    const STATE_ID: &'static str = "mimop-stm32f411";
    const STATE_SCHEMA_VERSION: u32 = crate::state::STM32F411_STATE_SCHEMA_VERSION;
    const FLASH_SIZE: u32 = crate::memory_map::FLASH_SIZE;
    const SRAM_SIZE: u32 = crate::memory_map::SRAM_SIZE;
    const EXTRA_ADCS: usize = 0;
    const RESET_VALUES: &'static [(u32, u32)] = lenient_reset_values::RESET_VALUES;
    fn unmodelled_silicon(address: u32) -> bool {
        silicon_map::unmodelled_silicon(address)
    }

    type Fmc = [mimop_stm32_common::ip::fmc::Fmc; 0];
    type RccRegisters = rcc::Registers<36>;
    const RCC_RESET: Self::RccRegisters = rcc::F411_RESET;
    fn rcc_writable_mask(offset: u32) -> u32 {
        rcc::f411_mask(offset)
    }
    const MAX_SYSCLK_HZ: u32 = 100_000_000;
    fn pll_r(_: u32) -> Option<u32> {
        None
    }

    // RM0383 §5.4 and §5.1.3.
    const PWR_CR_RESET: u32 = 0x8000;
    const PWR_WRITABLE: [u32; 2] = [0x0030_efff, 0x300];
    fn pwr_ready(_: u32, pll_on: bool) -> u32 {
        if pll_on { 1 << 14 } else { 0 }
    }
    fn voltage_limit_hz(cr: u32, pll_on: bool) -> u32 {
        const VOS_HZ: [u32; 4] = [64_000_000, 64_000_000, 84_000_000, 100_000_000];
        let vos = if pll_on { cr >> 14 & 3 } else { 1 };
        VOS_HZ[vos as usize]
    }
    // RM0383 Table 5.
    const FLASH_LIMITS_HZ: &'static [u32] = &[30_000_000, 64_000_000, 90_000_000, 100_000_000];
    const DBGMCU_IDCODE: u32 = 0x1000_6431;
    const DBGMCU_WRITABLE: [u32; 3] = [0xe7, 0x00e0_1c0f, 0x0007_0001];

    const SPI: &'static [crate::spi::SpiId] = &crate::spi::SpiId::ALL;
    fn spi_capabilities(_: crate::spi::SpiId) -> crate::spi::SpiV1Capabilities {
        crate::spi::SpiV1Capabilities::I2S
    }
    fn dma_request_spi_i2c(
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<dma_map::SerialRequest> {
        dma_map::dma_request_spi_i2c(controller, stream, channel, direction, true)
    }
    fn dma_request_adc(controller: usize, stream: usize, channel: u32, direction: u32) -> bool {
        dma_map::dma_request_adc(controller, stream, channel, direction)
    }
    fn dma_request_usart(
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<usize> {
        dma_map::dma_request_usart(controller, stream, channel, direction)
    }
    fn bus_af(port: PortId, pin: usize, signal: af::BusSignal, id: u8) -> Option<u32> {
        if let Some(af) = mimop_stm32_common::pin_functions::i2s_af(
            Self::PIN_SIGNALS,
            crate::gpio::pad_key((port, pin)),
            signal,
            id,
        ) {
            return Some(af);
        }
        mimop_stm32_common::pin_functions::i2s_ext_af(
            Self::PIN_SIGNALS,
            crate::gpio::pad_key((port, pin)),
            signal,
            id,
        )
        .or_else(|| af::bus_af(port, pin, signal, id))
    }
    fn usart_route(port: PortId, pin: usize, signal: af::Signal) -> Option<(UsartId, u32)> {
        af::route(port, pin, signal)
    }
    fn timer_route(port: PortId, pin: usize, af: u32) -> Option<(TimId, usize)> {
        af::timer_route(port, pin, af)
    }
}
