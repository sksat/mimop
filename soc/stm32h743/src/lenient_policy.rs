//! Lenient MMIO for the STM32H743 and STM32H753 peripheral maps.
use crate::{Part, chip::Stm32h743, silicon_map};
use essiun_core::lenient_mmio::{LenientMmio, LenientPolicy};
use essiun_stm32_mainline::lenient_policy::{PeripheralBlock, SiliconMap, Stm32Policy as Policy};

impl SiliconMap for Stm32h743 {
    const BIT_BAND: bool = false;
    fn unmodelled_block(target: u32) -> Option<PeripheralBlock> {
        silicon_map::unmodelled_block(target)
    }

    fn unmodelled_slave(target: u32) -> bool {
        silicon_map::unmodelled_slave(target)
    }
}

/// Lenient MMIO policy over the STM32H743 silicon map.
pub type Stm32Policy = Policy<Stm32h743>;

struct H753;
impl SiliconMap for H753 {
    const BIT_BAND: bool = false;
    fn unmodelled_block(target: u32) -> Option<PeripheralBlock> {
        Part::H753.unmodelled_block(target)
    }
    fn unmodelled_slave(target: u32) -> bool {
        Self::unmodelled_block(target).is_some()
    }
}
impl Part {
    pub fn decode(self, address: u32) -> Option<(&'static str, u32, u32)> {
        self.unmodelled_block(address)
            .map(|b| (b.name, b.base, address & !3))
    }
    fn policy(self) -> &'static dyn LenientPolicy {
        static BASE: Stm32Policy = Stm32Policy::new();
        static EXT: Policy<H753> = Policy::new();
        match self {
            Self::H743 => &BASE,
            Self::H753 => &EXT,
        }
    }
}
impl LenientPolicy for Part {
    fn claims(&self, address: u32) -> bool {
        self.unmodelled_block(address).is_some()
    }
    fn read(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        tick: u64,
        pc: u32,
    ) -> Option<u32> {
        self.policy().read(store, address, width, tick, pc)
    }
    fn write(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        value: u32,
        tick: u64,
        pc: u32,
    ) -> bool {
        self.policy().write(store, address, width, value, tick, pc)
    }
}
