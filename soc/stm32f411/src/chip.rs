//! STM32F4 integration and the STM32F411 silicon tables.
use crate::{af, dma_map, gpio::PortId, rcc, tim::TimId, usart::UsartId};
pub use mimop_st_ip::dwc2::Instance;
use mimop_stm32_mainline::{MainlineChip, lenient_policy::SiliconMap};

/// Static integration of the shared Cortex-M4F machine with one STM32F4 die.
/// The register bank and interrupt geometry are part of the save-state format.
pub trait F4Chip:
    MainlineChip<Profile = mimop_cortex_m::mainline::CortexM4F> + SiliconMap + Clone + std::fmt::Debug
{
    /// Chip type name used in state diagnostics.
    const OTG_FS: mimop_st_ip::dwc2::Instance = mimop_st_ip::dwc2::Instance::F411Fs;
    const NAME: &'static str;
    const STATE_ID: &'static str;
    const STATE_SCHEMA_VERSION: u32;
    const FLASH_SIZE: u32;
    const SRAM_SIZE: u32;
    /// ADC1 window excluding any other ADCs. The common bank is decoded separately.
    const ADC1_SIZE: u32;
    /// Sparse reset words for unmodelled MMIO.
    const RESET_VALUES: &'static [(u32, u32)];
    /// Strict halts also distinguish non-device silicon from bus holes.
    fn unmodelled_silicon(address: u32) -> bool;

    /// Use [`rcc::Registers`] with the die’s register count.
    type RccRegisters: std::ops::DerefMut<Target = [u32]>
        + Clone
        + std::fmt::Debug
        + serde::Serialize
        + serde::de::DeserializeOwned;
    const RCC_RESET: Self::RccRegisters;
    fn rcc_writable_mask(offset: u32) -> u32;
    /// Optional third PLL, independently gated and locked.
    const AUX_PLL: Option<rcc::AuxPll> = None;
    const MAX_SYSCLK_HZ: u32;
    /// Additional main PLL output divider, if present in PLLCFGR.
    fn pll_r(cfg: u32) -> Option<u32>;

    const PWR_CR_RESET: u32;
    /// CR and CSR write masks, in offset order.
    const PWR_WRITABLE: [u32; 2];
    /// Status bits cleared by writing one instead of storing the written value.
    const PWR_CSR_W1C: u32 = 0;
    /// Apply any transition restrictions after masking CR and locking active VOS.
    fn pwr_cr_write(_old: u32, new: u32, _rcc: Option<&rcc::F4Rcc<Self>>) -> u32 {
        new
    }
    /// Instantaneous CSR status derived from CR and PLL state.
    fn pwr_ready(cr: u32, pll_on: bool) -> u32;
    fn voltage_limit_hz(cr: u32, pll_on: bool) -> u32;
    /// Maximum HCLK at 3.3 V indexed by FLASH_ACR.LATENCY, saturating at the last entry.
    const FLASH_LIMITS_HZ: &'static [u32];
    const DBGMCU_IDCODE: u32;
    /// CR, APB1FZ and APB2FZ write masks, in offset order.
    const DBGMCU_WRITABLE: [u32; 3];

    const SPI: &'static [crate::spi::SpiId];
    fn spi_capabilities(id: crate::spi::SpiId) -> crate::spi::SpiV1Capabilities;
    fn dma_request_spi_i2c(
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<dma_map::SerialRequest>;
    fn dma_request_adc(controller: usize, stream: usize, channel: u32, direction: u32) -> bool;
    fn dma_request_usart(
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<usize>;
    fn bus_af(port: PortId, pin: usize, signal: af::BusSignal, id: u8) -> Option<u32>;
    fn usart_route(port: PortId, pin: usize, signal: af::Signal) -> Option<(UsartId, u32)>;
    fn timer_route(port: PortId, pin: usize, af: u32) -> Option<(TimId, usize)>;
}

/// Selects the shared Mainline glue for this SoC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stm32f411;

impl MainlineChip for Stm32f411 {
    type Profile = mimop_cortex_m::mainline::CortexM4F;
    type Irqs = crate::nvic::Stm32f411Irqs;
    type Core = mimop_stm32_mainline::scs::CortexM4r0p1Scs;
    // RM0383 clock tree, SysTick = AHB/8.
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    // Preserve the F411 model’s 12.5 MHz HCLK/8 calibration despite RM0383 §10.1.2 listing 10500.
    const SYSTICK_CALIB: u32 = 12500;
    const MPU_REGIONS: usize = 8;
    const MPU_RAZ_WI: bool = false;
}

impl F4Chip for Stm32f411 {
    const NAME: &'static str = "Stm32f411";
    const STATE_ID: &'static str = "mimop-stm32f411";
    const STATE_SCHEMA_VERSION: u32 = crate::state::STM32F411_STATE_SCHEMA_VERSION;
    const FLASH_SIZE: u32 = crate::memory_map::FLASH_SIZE;
    const SRAM_SIZE: u32 = crate::memory_map::SRAM_SIZE;
    const ADC1_SIZE: u32 = 0x400;
    const RESET_VALUES: &'static [(u32, u32)] = crate::lenient_reset_values::RESET_VALUES;
    fn unmodelled_silicon(address: u32) -> bool {
        crate::silicon_map::unmodelled_silicon(address)
    }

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
        af::bus_af(port, pin, signal, id)
    }
    fn usart_route(port: PortId, pin: usize, signal: af::Signal) -> Option<(UsartId, u32)> {
        af::route(port, pin, signal)
    }
    fn timer_route(port: PortId, pin: usize, af: u32) -> Option<(TimId, usize)> {
        af::timer_route(port, pin, af)
    }
}
