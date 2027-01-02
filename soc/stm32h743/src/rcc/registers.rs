//! RM0433 Rev 9 §8.7. C1 views share storage and side effects with the common view.
pub const CR: u32 = 0x00;
pub const HSICFGR: u32 = 0x04;
pub const CSICFGR: u32 = 0x0c;
pub const CFGR: u32 = 0x10;
pub const D1CFGR: u32 = 0x18;
pub const D2CFGR: u32 = 0x1c;
pub const D3CFGR: u32 = 0x20;
pub const PLLCKSELR: u32 = 0x28;
pub const PLLCFGR: u32 = 0x2c;
pub const PLL1DIVR: u32 = 0x30;
pub const PLL1FRACR: u32 = 0x34;
pub const PLL2DIVR: u32 = 0x38;
pub const PLL2FRACR: u32 = 0x3c;
pub const PLL3DIVR: u32 = 0x40;
pub const PLL3FRACR: u32 = 0x44;
pub const D1CCIPR: u32 = 0x4c;
pub const D2CCIP1R: u32 = 0x50;
pub const D2CCIP2R: u32 = 0x54;
pub const D3CCIPR: u32 = 0x58;
pub const CIER: u32 = 0x60;
/// Only HSECSSF is modelled.
pub const CIFR: u32 = 0x64;
pub const CICR: u32 = 0x68;
pub const BDCR: u32 = 0x70;
pub const GCR: u32 = 0xa0;
pub const WW1RSC: u32 = 1;
pub const CSR: u32 = 0x74;
pub const AHB3RSTR: u32 = 0x7c;
pub const AHB1RSTR: u32 = 0x80;
pub const AHB2RSTR: u32 = 0x84;
pub const AHB4RSTR: u32 = 0x88;
pub const APB3RSTR: u32 = 0x8c;
pub const APB1LRSTR: u32 = 0x90;
pub const APB1HRSTR: u32 = 0x94;
pub const APB2RSTR: u32 = 0x98;
pub const APB4RSTR: u32 = 0x9c;
pub const RSR: u32 = 0xd0;
pub const AHB3ENR: u32 = 0xd4;
pub const AHB1ENR: u32 = 0xd8;
pub const AHB2ENR: u32 = 0xdc;
pub const AHB4ENR: u32 = 0xe0;
pub const APB3ENR: u32 = 0xe4;
pub const APB1LENR: u32 = 0xe8;
pub const APB1HENR: u32 = 0xec;
pub const APB2ENR: u32 = 0xf0;
pub const APB4ENR: u32 = 0xf4;
pub const D3AMR: u32 = 0xa8;
pub const AHB3LPENR: u32 = 0xfc;
pub const AHB1LPENR: u32 = 0x100;
pub const AHB2LPENR: u32 = 0x104;
pub const AHB4LPENR: u32 = 0x108;
pub const APB3LPENR: u32 = 0x10c;
pub const APB1LLPENR: u32 = 0x110;
pub const APB1HLPENR: u32 = 0x114;
pub const APB2LPENR: u32 = 0x118;
pub const APB4LPENR: u32 = 0x11c;

/// Reserved on the single-core parts (RM0433 Rev 9 Table 84). ST's flash loader
/// for the STM32H7x sets FLASHITFEN here on every part, so the write is ignored.
pub const C2_AHB3ENR: u32 = 0x194;

pub(super) fn canonical(offset: u32) -> u32 {
    if (0x130..=0x17c).contains(&offset) {
        offset - 0x60
    } else {
        offset
    }
}
pub(super) fn mask(offset: u32) -> Option<u32> {
    Some(match offset {
        CR => 0x150d_129b,
        HSICFGR => 0x7f00_0000,
        CSICFGR => 0x3f00_0000,
        CFGR => 0xfffc_ffc7,
        D1CFGR => 0xf7f,
        D2CFGR => 0x770,
        D3CFGR => 0x70,
        PLLCKSELR => 0x03f3_f3f3,
        PLLCFGR => 0x01ff_0fff,
        PLL1DIVR | PLL2DIVR | PLL3DIVR => 0x7f7f_ffff,
        PLL1FRACR | PLL2FRACR | PLL3FRACR => 0xfff8,
        D1CCIPR => 0x3001_0033,
        D2CCIP1R => 0xb137_71c7,
        D2CCIP2R => 0x70f0_333f,
        D3CCIPR => 0x77e3_ff07,
        CIER => 0x3ff,
        AHB3RSTR => 0x8001_5031,
        AHB1RSTR => 0x0a00_8023,
        AHB2RSTR => 0x271,
        AHB4RSTR => 0x0328_07ff,
        APB3RSTR => 8,
        APB1LRSTR | APB1LENR | APB1LLPENR => 0xe8ff_c3ff,
        APB1HRSTR | APB1HENR | APB1HLPENR => 0x136,
        APB2RSTR | APB2ENR | APB2LPENR => 0x31d7_3033,
        APB4RSTR => 0x20deaa,
        D3AMR => 0x3129_dea9,
        BDCR => 0x1833d,
        GCR => WW1RSC,
        CSR => 1,
        RSR | C2_AHB3ENR | CIFR | CICR => 0,
        AHB3ENR => 0x15031,
        AHB1ENR | AHB1LPENR => 0x1e03_8023,
        AHB2ENR | AHB2LPENR => 0xe000_0271,
        AHB4ENR => 0x1328_07ff,
        APB3ENR | APB3LPENR => 0x48,
        APB4ENR | APB4LPENR => 0x21deaa,
        AHB3LPENR => 0xf001_5131,
        AHB4LPENR => 0x3128_07ff,
        _ => return None,
    })
}
