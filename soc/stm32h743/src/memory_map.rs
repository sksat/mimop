//! DS12110, RM0433 §2.3. Power-up contents of TCM and AXI SRAM are
//! undefined on silicon. Zero fill makes replay deterministic without ECC.
//! Backup SRAM power-loss retention and DBP protection are deferred to stage 2.
pub const ITCM_BASE: u32 = 0;
pub const FLASH_BASE: u32 = 0x0800_0000;
pub const FLASH_SIZE: u32 = 2 * 1024 * 1024;
pub const DTCM_BASE: u32 = 0x2000_0000;
pub const AXI_SRAM_BASE: u32 = 0x2400_0000;
pub const SRAM1_BASE: u32 = 0x3000_0000;
pub const SRAM2_BASE: u32 = 0x3002_0000;
pub const SRAM3_BASE: u32 = 0x3004_0000;
pub const SRAM4_BASE: u32 = 0x3800_0000;
pub const BACKUP_SRAM_BASE: u32 = 0x3880_0000;
pub const FLASH_INTERFACE_BASE: u32 = 0x5200_2000;
pub const EXTI_BASE: u32 = 0x5800_0000;
pub const SYSCFG_BASE: u32 = 0x5800_0400;
pub const GPIOA_BASE: u32 = 0x5802_0000;
pub const RCC_BASE: u32 = 0x5802_4400;
pub const PWR_BASE: u32 = 0x5802_4800;
pub const DBGMCU_BASE: u32 = 0x5c00_1000;
pub const SPI1_BASE: u32 = 0x4001_3000;
pub const SPI2_BASE: u32 = 0x4000_3800;
pub const SPI3_BASE: u32 = 0x4000_3c00;
pub const SPI4_BASE: u32 = 0x4001_3400;
pub const SPI5_BASE: u32 = 0x4001_5000;
pub const SPI6_BASE: u32 = 0x5800_1400;
pub const I2C1_BASE: u32 = 0x4000_5400;
pub const I2C2_BASE: u32 = 0x4000_5800;
pub const I2C3_BASE: u32 = 0x4000_5c00;
pub const I2C4_BASE: u32 = 0x5800_1c00;
pub const USART1_BASE: u32 = 0x4001_1000;
pub const USART2_BASE: u32 = 0x4000_4400;
pub const USART3_BASE: u32 = 0x4000_4800;
pub const UART4_BASE: u32 = 0x4000_4c00;
pub const UART5_BASE: u32 = 0x4000_5000;
pub const USART6_BASE: u32 = 0x4001_1400;
pub const UART7_BASE: u32 = 0x4000_7800;
pub const UART8_BASE: u32 = 0x4000_7c00;

pub(crate) const WINDOWS: [(u32, u32); 7] = [
    (FLASH_BASE, FLASH_SIZE),
    (ITCM_BASE, 64 * 1024),
    (DTCM_BASE, 128 * 1024),
    (AXI_SRAM_BASE, 512 * 1024),
    (SRAM1_BASE, 288 * 1024),
    (SRAM4_BASE, 64 * 1024),
    (BACKUP_SRAM_BASE, 4096),
];
/// Indices into [`WINDOWS`].
pub(crate) const DTCM: usize = 2;
pub(crate) const AXI_SRAM: usize = 3;

/// Direct dispatch keeps flash and TCM fetches independent of MMIO decode.
#[inline]
pub(crate) fn window(address: u32, len: u32) -> Option<(usize, usize)> {
    let i = match address >> 16 {
        0x800..=0x81f => 0,
        0 => 1,
        0x2000..=0x2001 => DTCM,
        0x2400..=0x2407 => AXI_SRAM,
        0x3000..=0x3004 => 4,
        0x3800 => 5,
        0x3880 => 6,
        _ => return None,
    };
    let (base, size) = WINDOWS[i];
    let off = address - base;
    (off < size && len <= size - off).then_some((i, off as usize))
}
pub const DMA1_BASE: u32 = 0x4002_0000;
pub const DMA2_BASE: u32 = 0x4002_0400;
pub const DMAMUX1_BASE: u32 = 0x4002_0800;
pub const QUADSPI_BASE: u32 = 0x5200_5000;
pub const FMC_BASE: u32 = 0x5200_4000;
pub const RNG_BASE: u32 = 0x4802_1800;

pub(crate) fn fmc_external(address: u32) -> Option<u32> {
    match address {
        0x6000_0000..=0x8fff_ffff => Some(0x6000_0000),
        0xc000_0000..=0xdfff_ffff => Some(0xc000_0000),
        _ => None,
    }
}
pub const LPUART1_BASE: u32 = 0x5800_0c00;
pub const BDMA_BASE: u32 = 0x5802_5400;
pub const DMAMUX2_BASE: u32 = 0x5802_5800;
