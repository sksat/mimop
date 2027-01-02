//! STM32F446 silicon tables.
use super::rcc;
use crate::chip::F4Chip;
use crate::{
    af, dma_map,
    rcc::{AuxPll, Registers},
};
use crate::{af::Signal, gpio::PortId, tim::TimId, usart::UsartId};
use mimop_cortex_m::v7m::V7mChip;

/// STM32F446RE silicon profile for the shared STM32F4 machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stm32f446;
impl V7mChip for Stm32f446 {
    const SUPPORTS_DEEP_SLEEP: bool = true;
    type Profile = mimop_cortex_m::v7m::CortexM4F;
    type Irqs = crate::f446::nvic::Stm32f446Irqs;
    type Core = mimop_cortex_m::v7m::scs::CortexM4r0p1Scs;
    const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
    // RM0390 §10.1.2 specifies a fixed calibration independent of SYSCLK.
    const SYSTICK_CALIB: u32 = 18750;
    const MPU_REGIONS: usize = 8;
    const MPU_RAZ_WI: bool = false;
}

const ODEN: u32 = 1 << 16;
const ODSWEN: u32 = 1 << 17;
const OD: u32 = ODEN | ODSWEN;

impl F4Chip for Stm32f446 {
    const TIMER_COUNT: usize = 14;
    const TIMERS: [TimId; 14] = {
        let mut ids = TimId::BANK;
        ids[1] = TimId::Two446;
        ids[3] = TimId::Four446;
        ids[4] = TimId::Five446;
        ids[7] = TimId::Eleven446;
        ids
    };
    const ZERO_RESET_RELOAD: bool = true;
    const OTG_FS: crate::chip::Instance = crate::chip::Instance::F446Fs;
    const RTC_AF2: bool = true;
    const NAME: &'static str = "Stm32f446";
    const PIN_SIGNALS: &'static mimop_stm32_common::pin_functions::Signals =
        crate::f446::pin_functions::SIGNALS;
    const STATE_ID: &'static str = "mimop-stm32f446";
    const STATE_SCHEMA_VERSION: u32 = crate::f446::state::STM32F446_STATE_SCHEMA_VERSION;
    // RM0390 §2.3, F446RE memory map. SRAM2 immediately follows SRAM1.
    const FLASH_SIZE: u32 = 512 * 1024;
    const SRAM_SIZE: u32 = (112 + 16) * 1024;
    const EXTRA_ADCS: usize = 2;
    const RESET_VALUES: &'static [(u32, u32)] = crate::f446::lenient_reset_values::RESET_VALUES;
    fn unmodelled_silicon(address: u32) -> bool {
        crate::f446::silicon_map::unmodelled_silicon(address)
    }

    type Fmc = [mimop_stm32_common::ip::fmc::Fmc; 1];
    type RccRegisters = Registers<38>;
    const RCC_RESET: Self::RccRegisters = rcc::RESET;
    fn rcc_writable_mask(offset: u32) -> u32 {
        rcc::mask(offset)
    }
    const AUX_PLL: Option<AuxPll> = Some(AuxPll {
        config_offset: rcc::reg::PLLSAICFGR,
        enable: 1 << 28,
        ready: 1 << 29,
    });
    const MAX_SYSCLK_HZ: u32 = 180_000_000;
    fn pll_r(cfg: u32) -> Option<u32> {
        Some(cfg >> 28 & 7)
    }

    const PWR_CR_RESET: u32 = 0xc000;
    const PWR_WRITABLE: [u32; 2] = [0x003f_efff, 0x000c_0380];
    // UDRDY requires a Stop exit, not just UDEN (RM0390 §5.4.2).
    const PWR_CSR_W1C: u32 = 3 << 18;
    fn pwr_cr_write(old: u32, new: u32, rcc: Option<&rcc::Rcc>) -> u32 {
        // RM0390 §5.1.3 and §5.4.1 require HSI/HSE and ODRDY before switching.
        if rcc.is_some_and(|r| r.read(rcc::reg::CFGR) & (1 << 3) != 0) {
            (new & !OD) | (old & OD)
        } else if old & new & ODEN == 0 {
            new & !ODSWEN
        } else {
            new
        }
    }
    fn pwr_ready(cr: u32, pll_on: bool) -> u32 {
        (cr & OD) | (u32::from(pll_on) << 14)
    }
    // RM0390 §3.4.1, Table 5 at 2.7–3.6 V. Scale 3 applies with PLL off.
    fn voltage_limit_hz(cr: u32, pll_on: bool) -> u32 {
        let scale = if pll_on { cr >> 14 & 3 } else { 1 };
        match (scale, cr & OD == OD) {
            (3, true) => 180_000_000,
            (3, false) | (2, true) => 168_000_000,
            (2, false) => 144_000_000,
            _ => 120_000_000,
        }
    }
    const FLASH_LIMITS_HZ: &'static [u32] = &[
        30_000_000,
        60_000_000,
        90_000_000,
        120_000_000,
        150_000_000,
        180_000_000,
    ];
    // RM0390 §33.6.1: revision 1 shares REV_ID with A. Preserve the SVD reserved nibble.
    const DBGMCU_IDCODE: u32 = 0x1000_6421;
    const DBGMCU_WRITABLE: [u32; 3] = [0xe7, 0x07e0_1dff, 0x0007_0003];

    // RM0390 Tables 28–29. FMPI2C1 at 0x4000_6000 remains unmodelled.
    const USART_IRQS: &'static [usize] = &[37, 38, 71, 39, 52, 53];
    const SPI: &'static [crate::spi::SpiId] = &[
        crate::spi::SpiId::One,
        crate::spi::SpiId::Two,
        crate::spi::SpiId::Three,
        crate::spi::SpiId::Four,
    ];
    fn spi_capabilities(id: crate::spi::SpiId) -> crate::spi::SpiV1Capabilities {
        if id == crate::spi::SpiId::Four {
            return crate::spi::SpiV1Capabilities::F446_SPI4;
        }
        crate::spi::SpiV1Capabilities::I2S
    }
    fn dma_request_spi_i2c(
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<dma_map::SerialRequest> {
        dma_map::dma_request_spi_i2c(controller, stream, channel, direction, false)
    }
    fn dma_request_adc(controller: usize, stream: usize, channel: u32, direction: u32) -> bool {
        dma_map::dma_request_adc(controller, stream, channel, direction)
            || matches!(
                (controller, stream, channel, direction),
                (1, 2 | 3, 1, 0) | (1, 0 | 1, 2, 0)
            )
    }
    fn dma_request_usart(
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<usize> {
        match (controller, stream, channel, direction) {
            (0, 7, 6, _) => None,
            (0, 1, 4, 0) | (0, 3, 4, 1) | (0, 4, 7, 1) => Some(UsartId::Three.index()),
            (0, 2, 4, 0) | (0, 4, 4, 1) => Some(UsartId::Four.index()),
            (0, 0, 4, 0) | (0, 7, 4, 1) => Some(UsartId::Five.index()),
            _ => dma_map::dma_request_usart(controller, stream, channel, direction),
        }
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
        // DS10693 Table 10, LQFP64.
        use PortId::*;
        use af::BusSignal::*;
        match (port, pin, signal, id) {
            (A, 9, Sck, 2) | (C, 1, Mosi, 3) => Some(5),
            (B, 0 | 2, Mosi, 3) | (C, 1, Mosi, 2) => Some(7),
            (B, 3, Sda, 2) | (C, 12, Sda, 2) | (B, 4, Sda, 3) => Some(4),
            _ => af::common_bus_af(port, pin, signal, id),
        }
    }
    // GPIO-STM32F446_gpio_v1_0_Modes.xml describes the die, including unbonded pads.
    fn usart_route(port: PortId, pin: usize, signal: Signal) -> Option<(UsartId, u32)> {
        use {PortId::*, Signal::*, UsartId::*};
        match (port, pin, signal) {
            (A, 11 | 12 | 15, _) | (B, 3, _) => None,
            (B | C, 10, Tx) | (C, 5 | 11, Rx) => Some((Three, 7)),
            (A, 0, Tx) | (A, 1, Rx) => Some((Four, 8)),
            (C, 12, Tx) | (D, 2, Rx) => Some((Five, 8)),
            _ => af::route(port, pin, signal),
        }
    }
    fn usart_at(port: PortId, pin: usize, signal: Signal, selected: u32) -> Option<UsartId> {
        // PC10 and PC11 can select either USART3 or UART4.
        if selected == 8 && port == PortId::C && pin == 10 + usize::from(signal == Signal::Rx) {
            return Some(UsartId::Four);
        }
        let (id, af) = Self::usart_route(port, pin, signal)?;
        (af == selected).then_some(id)
    }
    fn timer_route(port: PortId, pin: usize, af: u32) -> Option<(TimId, usize)> {
        match (port, pin, af) {
            (PortId::B, 2 | 11, 1) => Some((TimId::Two, 3)),
            (PortId::B, 8 | 9, 1) => Some((TimId::Two, pin - 8)),
            (PortId::C, 6..=9, 3) => Some((TimId::Eight, pin - 6)),
            (PortId::A, 5 | 7, 3) => Some((TimId::Eight, 4)),
            (PortId::B, 0 | 14, 3) => Some((TimId::Eight, 5)),
            (PortId::B, 1 | 15, 3) => Some((TimId::Eight, 6)),
            (PortId::B, 14 | 15, 9) => Some((TimId::Twelve, pin - 14)),
            (PortId::A, 6, 9) => Some((TimId::Thirteen, 0)),
            (PortId::A, 7, 9) => Some((TimId::Fourteen, 0)),
            _ => af::timer_route(port, pin, af),
        }
    }
}
