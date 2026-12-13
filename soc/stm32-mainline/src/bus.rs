//! Bus capabilities required by Mainline execution and polling.
use crate::MainlineChip;
use essiun_core::{
    bus::{AccessWidth, BusAccessor},
    time::Tick,
};

/// Side-effect-free observations for speculative execution of one polling lap.
pub trait PollBus {
    /// Determines the CPU profile and matching system registers.
    type Chip: MainlineChip;

    /// Read up to four little-endian bytes of ordinary memory only. Reject
    /// MMIO and unmapped spans so a probe cannot bypass the deadline check.
    fn peek(&self, address: u32, width: usize) -> Option<u32>;

    /// Cheap address/width hint only. Do not read the register or compute
    /// deadlines on the CPU path. The proof may still reject the read.
    fn is_poll_register(&self, address: u32, width: AccessWidth) -> bool;

    /// Predict the CPU-visible lane without mutating the bus. Every real
    /// read from `now` up to the exclusive deadline must yield that value,
    /// and repeated reads must leave the same observable state as one read
    /// (a latched USART SR read qualifies, a consuming DR read does not).
    /// Reject uncertain deadlines, including overflow. Include changes such
    /// as timer flags that can occur without a scheduled interrupt.
    fn poll_value(&self, address: u32, width: AccessWidth, now: Tick) -> Option<(u32, Tick)>;

    /// Earliest bus event that could interrupt a lap or change memory
    /// (including DMA), or None if none is scheduled. Do not service it.
    fn next_event(&self) -> Option<Tick>;
}

/// Raw memory and peripheral transfers below PPB and bit-band translation.
pub trait MainlineBus: BusAccessor<()> + PollBus {
    /// Primary flash base.
    const FLASH_BASE: u32;
    /// Size of each flash window in bytes.
    const FLASH_SIZE: u32;
    /// Primary SRAM base.
    const SRAM_BASE: u32;
    /// Primary SRAM size in bytes.
    const SRAM_SIZE: u32;
    /// Translate a complete SRAM span, including any chip-specific alias.
    fn sram_offset(address: u32, bytes: u32) -> Option<usize> {
        let offset = address.checked_sub(Self::SRAM_BASE)?;
        (offset < Self::SRAM_SIZE && bytes <= Self::SRAM_SIZE - offset).then_some(offset as usize)
    }
    /// Whether a flash store can change interrupt state.
    const FLASH_STORE_MMIO: bool;

    /// Among ordinary addresses, only stores in this window can affect flash
    /// interrupts. The default covers both flash mappings below SRAM.
    const FLASH_STORE_BASE: u32 = 0;
    const FLASH_STORE_SIZE: u32 = Self::SRAM_BASE;

    /// Translate both ARMv7-M bit-band windows.
    const BIT_BAND: bool = true;
    /// Boot vectors need not be visible at zero.
    const BOOT_VECTOR_BASE: u32 = 0;

    /// Accesses that can skip peripheral time synchronization.
    #[inline]
    fn ordinary_memory(address: u32) -> bool {
        address < Self::FLASH_SIZE
            || (Self::FLASH_BASE..Self::FLASH_BASE + Self::FLASH_SIZE).contains(&address)
            || Self::sram_offset(address, 1).is_some()
            || Self::BIT_BAND
                && (0x2200_0000..0x2200_0000 + Self::SRAM_SIZE * 32).contains(&address)
    }

    /// An unaligned transfer must fit entirely within one Normal memory window.
    #[inline(always)]
    fn normal_memory(address: u32, bytes: u32) -> bool {
        let end = address.saturating_add(bytes);
        end <= Self::FLASH_SIZE
            || (Self::FLASH_BASE..Self::FLASH_BASE + Self::FLASH_SIZE).contains(&address)
                && end <= Self::FLASH_BASE + Self::FLASH_SIZE
            || Self::sram_offset(address, bytes).is_some()
            || Self::BIT_BAND
                && (0x2200_0000..0x2200_0000 + Self::SRAM_SIZE * 32).contains(&address)
                && end <= 0x2200_0000 + Self::SRAM_SIZE * 32
    }

    /// Install a validated PT_LOAD span, including any zero-filled RAM tail.
    #[inline]
    fn load_segment(
        &mut self,
        addr: u32,
        end: u32,
        content: &[u8],
    ) -> Result<(), crate::elf::ElfError>
    where
        Self: crate::elf::ElfTarget + Sized,
    {
        crate::elf::load_default_segment(self, addr, end, content)
    }

    /// Advance lazy counters to the instruction tick. Inside a batch
    /// `now < batch_end <= next_event`, so no due event may be serviced.
    fn set_now(&mut self, now: Tick);

    /// State needed to detect boundary changes across one non-memory read.
    type ReadMark: Copy;
    /// Sample before synchronizing peripheral time, without side effects.
    fn read_mark(&self) -> Self::ReadMark;
    /// Require a boundary if the read could change interrupt or scheduling
    /// state. The original CPU address may be a bit-band alias. This check
    /// must not repeat the read, even on a failed transfer.
    fn read_needs_boundary(&self, mark: Self::ReadMark, address: u32) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cpu_bus::CpuBus,
        scs::{CortexM4r0p1Scs, Scs, tests::TestChip},
    };
    use essiun_core::bus::{BusAccessKind, BusError};

    struct Bus<const BAND: bool>;
    impl<const BAND: bool> MainlineBus for Bus<BAND> {
        const BIT_BAND: bool = BAND;
        const FLASH_BASE: u32 = 0x0800_0000;
        const FLASH_SIZE: u32 = 64 * 1024;
        const SRAM_BASE: u32 = 0x2000_0000;
        const SRAM_SIZE: u32 = 20 * 1024;
        const FLASH_STORE_MMIO: bool = true;
        type ReadMark = ();
        fn set_now(&mut self, _: Tick) {}
        fn read_mark(&self) {}
        fn read_needs_boundary(&self, _: (), _: u32) -> bool {
            false
        }
    }
    impl<const BAND: bool> PollBus for Bus<BAND> {
        type Chip = TestChip<CortexM4r0p1Scs>;
        fn peek(&self, _: u32, _: usize) -> Option<u32> {
            None
        }
        fn is_poll_register(&self, a: u32, _: AccessWidth) -> bool {
            a == 0x4000_0000
        }
        fn poll_value(&self, a: u32, _: AccessWidth, now: Tick) -> Option<(u32, Tick)> {
            Some((a, now))
        }
        fn next_event(&self) -> Option<Tick> {
            None
        }
    }
    impl<const BAND: bool> BusAccessor<()> for Bus<BAND> {
        fn read8(&mut self, _: &(), _: u32) -> Result<u8, BusError> {
            unreachable!()
        }
        fn read16(&mut self, _: &(), _: u32) -> Result<u16, BusError> {
            unreachable!()
        }
        fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
            Ok(a)
        }
        fn write8(&mut self, _: &(), _: u32, _: u8) -> Result<(), BusError> {
            unreachable!()
        }
        fn write16(&mut self, _: &(), _: u32, _: u16) -> Result<(), BusError> {
            unreachable!()
        }
        fn write32(&mut self, _: &(), a: u32, _: u32) -> Result<(), BusError> {
            Err(BusError::Unmapped { address: a })
        }
        fn probe(&self, _: &(), a: u32, _: AccessWidth, _: BusAccessKind) -> Result<(), BusError> {
            Err(BusError::Unmapped { address: a })
        }
    }

    #[test]
    fn default_windows_match_f103() {
        type B = Bus<true>;
        let windows = [
            0..0x10000,
            0x0800_0000..0x0801_0000,
            0x2000_0000..0x2000_5000,
            0x2200_0000..0x220a_0000,
        ];
        for edge in windows.iter().flat_map(|r| [r.start, r.end]).chain([
            0x2400_0000u32,
            0x4200_0000,
            0x4400_0000,
        ]) {
            for delta in -4..=4 {
                let a = edge.wrapping_add_signed(delta);
                assert_eq!(
                    B::ordinary_memory(a),
                    windows.iter().any(|r| r.contains(&a)),
                    "{a:#x}"
                );
                assert_eq!(
                    a.wrapping_sub(B::FLASH_STORE_BASE) < B::FLASH_STORE_SIZE,
                    a < 0x2000_0000
                );
                for n in [1, 2, 4] {
                    assert_eq!(
                        B::normal_memory(a, n),
                        windows
                            .iter()
                            .any(|r| r.contains(&a) && a.saturating_add(n) <= r.end),
                        "{a:#x} + {n}"
                    );
                }
            }
        }
    }

    #[test]
    fn disabled_bit_band_forwards_original_addresses() {
        type B = Bus<false>;
        let mut bus = Bus::<false>;
        let mut scs = Scs::new();
        let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
        for a in [0x2200_0000, 0x23ff_fffc, 0x4200_0000, 0x43ff_fffc] {
            assert!(CpuBus::<Bus<true>>::alias(a).is_some());
            assert_eq!(CpuBus::<B>::alias(a), None);
            assert!(!B::ordinary_memory(a));
            assert!(!B::normal_memory(a, 4));
            assert_eq!(cpu.read32(&(), a), Ok(a));
            assert_eq!(
                cpu.write32(&(), a, 1),
                Err(BusError::Unmapped { address: a })
            );
            assert_eq!(
                cpu.probe(&(), a, AccessWidth::Word, BusAccessKind::Read),
                Err(BusError::Unmapped { address: a })
            );
            assert!(!crate::poll_ff::is_poll_register(
                cpu.bus,
                a,
                AccessWidth::Word
            ));
            assert_eq!(
                crate::poll_ff::poll_value(cpu.bus, cpu.scs, a, AccessWidth::Word, Tick(1)),
                Some((a, Tick(1)))
            );
        }
    }
}
