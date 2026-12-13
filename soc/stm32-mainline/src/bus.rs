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
    /// Physical flash base. The same array is aliased at zero.
    const FLASH_BASE: u32;
    /// Size of each flash window in bytes.
    const FLASH_SIZE: u32;
    /// Physical SRAM base.
    const SRAM_BASE: u32;
    /// SRAM bytes backed by storage, also bounding the bit-band window.
    const SRAM_SIZE: u32;
    /// Translate a complete SRAM span, including any chip-specific alias.
    fn sram_offset(address: u32, bytes: u32) -> Option<usize> {
        let offset = address.checked_sub(Self::SRAM_BASE)?;
        (offset < Self::SRAM_SIZE && bytes <= Self::SRAM_SIZE - offset).then_some(offset as usize)
    }
    /// Whether a flash store can change interrupt state.
    const FLASH_STORE_MMIO: bool;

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
