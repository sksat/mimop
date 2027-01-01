//! STM32F4 integration.
use crate::{af, dma_map, gpio::PortId, rcc, tim::TimId, usart::UsartId};
use mimop_cortex_m::v7m::V7mChip;
pub use mimop_stm32_common::ip::dwc2::Instance;
use mimop_stm32_common::lenient_policy::SiliconMap;

/// Static integration of the shared Cortex-M4F machine with one STM32F4 die.
/// The register bank and interrupt geometry are part of the save-state format.
pub trait F4Chip:
    V7mChip<Profile = mimop_cortex_m::v7m::CortexM4F> + SiliconMap + Clone + std::fmt::Debug
{
    /// Chip type name used in state diagnostics.
    const OTG_FS: mimop_stm32_common::ip::dwc2::Instance =
        mimop_stm32_common::ip::dwc2::Instance::F411Fs;
    const RTC_AF2: bool = false;
    const USART_HALFWORD: bool = false;
    const ZERO_RESET_RELOAD: bool = false;
    const NAME: &'static str;
    /// Signals of each pin's alternate functions.
    const PIN_SIGNALS: &'static mimop_stm32_common::pin_functions::Signals;
    const STATE_ID: &'static str;
    const STATE_SCHEMA_VERSION: u32;
    const FLASH_SIZE: u32;
    const SRAM_SIZE: u32;
    type AdditionalAdcs: Default
        + Clone
        + AsRef<[crate::adc::Adc]>
        + AsMut<[crate::adc::Adc]>
        + serde::Serialize
        + serde::de::DeserializeOwned;
    /// Sparse reset words for unmodelled MMIO.
    const RESET_VALUES: &'static [(u32, u32)];
    /// Strict halts also distinguish non-device silicon from bus holes.
    fn unmodelled_silicon(address: u32) -> bool;

    type Fmc: Default
        + Clone
        + std::fmt::Debug
        + serde::Serialize
        + serde::de::DeserializeOwned
        + AsRef<[mimop_stm32_common::ip::fmc::Fmc]>
        + AsMut<[mimop_stm32_common::ip::fmc::Fmc]>;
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

    const TIMER_COUNT: usize = 8;
    const TIMERS: [TimId; 14] = TimId::BANK;
    const USART_IRQS: &'static [usize] = &[37, 38, 71];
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
    fn usart_at(port: PortId, pin: usize, signal: af::Signal, selected: u32) -> Option<UsartId> {
        let (id, af) = Self::usart_route(port, pin, signal)?;
        (af == selected).then_some(id)
    }
    fn timer_route(port: PortId, pin: usize, af: u32) -> Option<(TimId, usize)>;
}
