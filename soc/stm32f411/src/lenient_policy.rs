use essiun_core::lenient_mmio::{LenientMmio, LenientPolicy, MmioAccessDirection, MmioWriteKind};

pub(crate) struct Stm32Policy;

impl Stm32Policy {
    /// Only the peripheral bit-band region can alias an unmodelled block.
    fn alias(address: u32) -> Option<(u32, u32)> {
        crate::cpu_bus::CpuBus::alias(address).filter(|&(target, _)| target >= 0x4000_0000)
    }
    fn target(address: u32) -> u32 {
        Self::alias(address).map_or(address, |(target, _)| target)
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
        let block = crate::silicon_map::unmodelled_block(target)?;
        store.record_access(
            block.name,
            block.base,
            target & !3,
            target,
            direction,
            width,
            tick,
            pc,
        );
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
