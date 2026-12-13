//! Peripheral bit-band and plain-register fallback.
//! ARMv7-M bit-banding (DDI 0403E B3.4, PM0214, PM0056),
//! STM32 peripheral aliases (RM0383 §2.2.2 and RM0008 Rev 21 §3.3).
use essiun_core::lenient_mmio::{LenientMmio, LenientPolicy, MmioAccessDirection, MmioWriteKind};

/// Device identity used to group diagnostics by register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeripheralBlock {
    /// Block base address, the key for per-block reset values.
    pub base: u32,
    /// SVD peripheral name used in diagnostics.
    pub name: &'static str,
}

/// The SoC distinguishes unmodelled peripheral slaves from bus holes.
pub trait SiliconMap {
    /// Match the CPU bus when resolving diagnostics outside CPU execution.
    const BIT_BAND: bool = true;

    /// Keep unsupported operations on the original unmapped-access halt path.
    fn reject_write(_address: u32, _width: u8, _value: u32) -> bool {
        false
    }

    /// The unmodelled device block containing `target`, if any.
    fn unmodelled_block(target: u32) -> Option<PeripheralBlock>;
    /// Whether `target` lies in an unmodelled device slave.
    fn unmodelled_slave(target: u32) -> bool;
}

/// Lenient MMIO policy for one SoC's silicon map.
pub struct Stm32Policy<M>(std::marker::PhantomData<M>);

impl<M> Stm32Policy<M> {
    /// The policy is stateless; the map is a type parameter.
    pub const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

impl<M> Default for Stm32Policy<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: SiliconMap> Stm32Policy<M> {
    /// Only the peripheral bit-band region can alias an unmodelled block.
    #[inline(always)]
    pub fn alias(address: u32) -> Option<(u32, u32)> {
        if !M::BIT_BAND {
            return None;
        }
        let offset = address.checked_sub(0x4200_0000)?;
        (offset < 0x0200_0000).then_some((0x4000_0000 + (offset >> 5), (offset >> 2) & 7))
    }
    fn target(address: u32) -> u32 {
        Self::alias(address).map_or(address, |(target, _)| target)
    }
    /// Block name, base and word address for diagnostics.
    pub fn decode(address: u32) -> Option<(&'static str, u32, u32)> {
        let target = Self::target(address);
        let block = M::unmodelled_block(target)?;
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

impl<M: SiliconMap> LenientPolicy for Stm32Policy<M> {
    fn claims(&self, address: u32) -> bool {
        M::unmodelled_slave(Self::target(address))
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
        if M::reject_write(address, width, value) {
            return false;
        }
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
