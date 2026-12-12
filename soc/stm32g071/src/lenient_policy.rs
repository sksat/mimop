use essiun_core::lenient_mmio::{LenientMmio, LenientPolicy, MmioAccessDirection, MmioWriteKind};

pub(crate) struct Stm32Policy;

impl Stm32Policy {
    pub(crate) fn decode(address: u32) -> Option<(&'static str, u32, u32)> {
        let (name, base) = crate::memory_map::UNIMPLEMENTED
            .iter()
            .copied()
            .find(|&(_, base)| (base..base + 0x400).contains(&address))?;
        Some((name, base, address & !3))
    }
    fn record(
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        tick: u64,
        pc: u32,
        direction: MmioAccessDirection,
    ) -> Option<()> {
        let (name, base, word) = Self::decode(address)?;
        store.record_access(name, base, word, address, direction, width, tick, pc);
        Some(())
    }
}

impl LenientPolicy for Stm32Policy {
    fn claims(&self, address: u32) -> bool {
        Self::decode(address).is_some()
    }
    fn read(
        &self,
        store: &mut LenientMmio,
        address: u32,
        width: u8,
        tick: u64,
        pc: u32,
    ) -> Option<u32> {
        Self::record(store, address, width, tick, pc, MmioAccessDirection::Read)?;
        let shift = (address & 3) * 8;
        let mask = u32::MAX >> (32 - width as u32 * 8);
        Some((store.read(address & !3) >> shift) & mask)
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
        if Self::record(store, address, width, tick, pc, MmioAccessDirection::Write).is_none() {
            return false;
        }
        let shift = (address & 3) * 8;
        let mask = (u32::MAX >> (32 - width as u32 * 8)) << shift;
        store.write(address & !3, value << shift, mask, MmioWriteKind::Normal);
        true
    }
}
