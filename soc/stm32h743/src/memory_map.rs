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
pub const SYSCFG_BASE: u32 = 0x5800_0400;
pub const GPIOA_BASE: u32 = 0x5802_0000;
pub const RCC_BASE: u32 = 0x5802_4400;
pub const PWR_BASE: u32 = 0x5802_4800;
pub const DBGMCU_BASE: u32 = 0x5c00_1000;
pub const USART1_BASE: u32 = 0x4001_1000;
pub const USART2_BASE: u32 = 0x4000_4400;
pub const USART3_BASE: u32 = 0x4000_4800;
pub const UART4_BASE: u32 = 0x4000_4c00;
pub const UART5_BASE: u32 = 0x4000_5000;
pub const USART6_BASE: u32 = 0x4001_1400;
pub const UART7_BASE: u32 = 0x4000_7800;
pub const UART8_BASE: u32 = 0x4000_7c00;

pub(crate) const WINDOWS: [(u32, u32); 9] = [
    (FLASH_BASE, FLASH_SIZE),
    (ITCM_BASE, 64 * 1024),
    (DTCM_BASE, 128 * 1024),
    (AXI_SRAM_BASE, 512 * 1024),
    (SRAM1_BASE, 128 * 1024),
    (SRAM2_BASE, 128 * 1024),
    (SRAM3_BASE, 32 * 1024),
    (SRAM4_BASE, 64 * 1024),
    (BACKUP_SRAM_BASE, 4096),
];

/// Direct dispatch keeps flash and TCM fetches independent of MMIO decode.
#[inline]
pub(crate) fn window(address: u32, len: u32) -> Option<(usize, usize)> {
    let i = match address >> 16 {
        0x800..=0x81f => 0,
        0 => 1,
        0x2000..=0x2001 => 2,
        0x2400..=0x2407 => 3,
        0x3000..=0x3001 => 4,
        0x3002..=0x3003 => 5,
        0x3004 => 6,
        0x3800 => 7,
        0x3880 => 8,
        _ => return None,
    };
    let (base, size) = WINDOWS[i];
    let off = address - base;
    (off < size && len <= size - off).then_some((i, off as usize))
}
