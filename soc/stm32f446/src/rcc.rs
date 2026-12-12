//! RM0390 §6.3. Reset and writable fields differ from the F411 even at shared offsets.
use essiun_stm32f411::rcc::Registers;
pub type Rcc = essiun_stm32f411::rcc::F4Rcc<crate::Stm32f446>;
pub use essiun_stm32f411::rcc::{Clocks, PeripheralId, PllConfigError};
pub mod reg {
    pub use essiun_stm32f411::rcc::reg::*;
    pub const AHB3RSTR: u32 = 0x18;
    pub const AHB3ENR: u32 = 0x38;
    pub const AHB3LPENR: u32 = 0x58;
    pub const PLLSAICFGR: u32 = 0x88;
    pub const CKGATENR: u32 = 0x90;
    pub const DCKCFGR2: u32 = 0x94;
}
use reg::*;

pub(crate) const RESET: Registers<38> = {
    let mut regs = [0; 38];
    regs[CR as usize / 4] = 0x83;
    regs[PLLCFGR as usize / 4] = 0x2400_3010;
    regs[AHB1LPENR as usize / 4] = 0x6067_90ff;
    regs[AHB2LPENR as usize / 4] = 0x81;
    regs[AHB3LPENR as usize / 4] = 3;
    regs[APB1LPENR as usize / 4] = 0x3fff_c9ff;
    regs[APB2LPENR as usize / 4] = 0x00c7_7f33;
    regs[CSR as usize / 4] = 0x0e00_0000;
    regs[PLLI2SCFGR as usize / 4] = 0x2400_3010;
    regs[PLLSAICFGR as usize / 4] = 0x0400_3010;
    Registers(regs)
};

pub(crate) fn mask(offset: u32) -> u32 {
    match offset {
        CR => 0x150d_00f9,
        PLLCFGR => 0x7f43_7fff,
        CFGR => 0xff7f_fcf3,
        CIR => 0x00ff_7f00,
        AHB1RSTR => 0x2060_10ff,
        AHB2RSTR | AHB2ENR | AHB2LPENR => 0x81,
        AHB3RSTR | AHB3ENR | AHB3LPENR => 3,
        APB1RSTR | APB1ENR | APB1LPENR => 0x3fff_c9ff,
        APB2RSTR => 0x00c7_7933,
        AHB1ENR => 0x6064_10ff,
        APB2ENR | APB2LPENR => 0x00c7_7f33,
        AHB1LPENR => 0x6067_90ff,
        BDCR => 0x0001_830d,
        CSR => 0x0100_0001,
        SSCGR => 0xcfff_ffff,
        PLLI2SCFGR => 0x7f03_7fff,
        PLLSAICFGR => 0x0f03_7fff,
        DCKCFGR => 0x1ff0_1f1f,
        CKGATENR => 0x7f,
        DCKCFGR2 => 0x3cc0_0000,
        _ => 0,
    }
}
