//! Peripheral bit-band and plain-register fallback (RM0008 Rev 21 §3.3).
use essiun_core::lenient_mmio::{LenientMmio, LenientPolicy, MmioAccessDirection, MmioWriteKind};

pub struct Stm32Policy;

impl Stm32Policy {
    /// Only the peripheral bit-band region can alias an unmodelled block.
    fn alias(address: u32) -> Option<(u32, u32)> {
        let offset = address.checked_sub(0x42000000)?;
        (offset < 0x2000000).then_some((0x40000000 + (offset >> 5), (offset >> 2) & 7))
    }
    fn target(address: u32) -> u32 {
        Self::alias(address).map_or(address, |(target, _)| target)
    }
    pub(crate) fn decode(address: u32) -> Option<(&'static str, u32, u32)> {
        let target = Self::target(address);
        let block = crate::silicon_map::unmodelled_block(target)?;
        Some((block.name, block.base, target & !3))
    }
    fn record(
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        tick: u64,
        pc: u32,
        direction: MmioAccessDirection,
    ) -> Option<u32> {
        let target = Self::target(address);
        let (name, base, word) = Self::decode(address)?;
        store.record_access(name, base, word, address, direction, width, tick, pc);
        Some(target)
    }
}

impl LenientPolicy for Stm32Policy {
    fn claims(&self, address: u32) -> bool {
        crate::silicon_map::unmodelled_slave(Self::target(address))
    }
    fn read(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        tick: u64,
        pc: u32,
    ) -> Option<u32> {
        let target = Self::record(store, address, width, tick, pc, MmioAccessDirection::Read)?;
        let word = store.read(target & !3);
        if let Some((_, bit)) = Self::alias(address) {
            Some((word >> ((target & 3) * 8 + bit)) & 1)
        } else {
            let shift = (address & 3) * 8;
            let mask = u32::MAX >> (32 - width as u32 * 8);
            Some((word >> shift) & mask)
        }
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
        let Some(target) =
            Self::record(store, address, width, tick, pc, MmioAccessDirection::Write)
        else {
            return false;
        };
        if let Some((_, bit)) = Self::alias(address) {
            let mask = 1 << ((target & 3) * 8 + bit);
            let value = if value & 1 != 0 { mask } else { 0 };
            store.write(target & !3, value, mask, MmioWriteKind::Normal);
        } else {
            let shift = (address & 3) * 8;
            let mask = (u32::MAX >> (32 - width as u32 * 8)) << shift;
            store.write(target & !3, value << shift, mask, MmioWriteKind::Normal);
        }
        true
    }
}
