/// RP2040/RP2350 DMA controller (12/16 channels).
///
/// Base address: 0x50000000, 4KB block.
/// Each channel has a 0x40 stride with 4 alias groups.
/// DMA is both a peripheral (CPU accesses MMIO via SystemBus) and a bus master
/// (reads/writes memory and other peripherals via DmaBus).
///
/// EN, DATA_SIZE, INCR_READ, INCR_WRITE, TREQ_SEL, IRQ_QUIET and BUSY are
/// modelled. CHAIN_TO is decoded for a later step. RING_SIZE, BSWAP and
/// INCR_READ_REV/INCR_WRITE_REV read back but do not affect data movement yet;
/// HIGH_PRIORITY, RING_SEL and SNIFF_EN are also unmodelled. RP2350
/// TRANS_COUNT.MODE is readable but only its low 28 COUNT bits execute.
///
/// Reference: RP2040 Datasheet Table 125; RP2350 Datasheet Table 1259.
use crate::write_kind::WriteKind;
use essiun_core::time::Tick;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

pub const NUM_CHANNELS: usize = 12;
const CH_STRIDE: u32 = 0x40;

// Per-channel register offsets within the 0x40 block
const CH_READ_ADDR: u32 = 0x00;
const CH_WRITE_ADDR: u32 = 0x04;
const CH_TRANS_COUNT: u32 = 0x08;
const CH_CTRL_TRIG: u32 = 0x0C;
// Alias group 1
const CH_AL1_CTRL: u32 = 0x10;
const CH_AL1_READ_ADDR: u32 = 0x14;
const CH_AL1_WRITE_ADDR: u32 = 0x18;
const CH_AL1_TRANS_COUNT_TRIG: u32 = 0x1C;
// Alias group 2
const CH_AL2_CTRL: u32 = 0x20;
const CH_AL2_TRANS_COUNT: u32 = 0x24;
const CH_AL2_READ_ADDR: u32 = 0x28;
const CH_AL2_WRITE_ADDR_TRIG: u32 = 0x2C;
// Alias group 3
const CH_AL3_CTRL: u32 = 0x30;
const CH_AL3_WRITE_ADDR: u32 = 0x34;
const CH_AL3_TRANS_COUNT: u32 = 0x38;
const CH_AL3_READ_ADDR_TRIG: u32 = 0x3C;

// Global DMA registers
const INTR: u32 = 0x400;
const INTE0: u32 = 0x404;
const INTF0: u32 = 0x408;
const INTS0: u32 = 0x40C;
const INTE1: u32 = 0x414;
const INTF1: u32 = 0x418;
const INTS1: u32 = 0x41C;
// IRQ 2 and IRQ 3 are RP2350-only. These offsets reflect the **RP2350**
// global-register layout (INTE2..INTS3 at 0x424..0x43C). On RP2040 the
// same byte offsets are TIMER1/2/3 + SNIFF_CTRL/DATA, which this
// emulator does not implement — so the RP2040 build must NOT decode them
// as IRQ2/3. The SoC-specific [`DmaRegMap`] (keyed by channel count `N`)
// gates these registers via `has_irq23` and relocates N_CHANNELS, so the
// shared `read_reg`/`write_reg` stay correct for both SoCs. On RP2350
// these four registers gate IRQs to the upper four channels — wiring
// them to the per-core NVIC is future-work.
const INTE2: u32 = 0x424;
const INTF2: u32 = 0x428;
const INTS2: u32 = 0x42C;
const INTE3: u32 = 0x434;
const INTF3: u32 = 0x438;
const INTS3: u32 = 0x43C;

// ---------------------------------------------------------------------------
// SoC-specific register map
// ---------------------------------------------------------------------------

/// SoC-specific differences in the DMA register block.
///
/// Channel offsets and the common interrupt registers are shared. The CTRL
/// field positions and TRANS_COUNT width differ between the two SoCs.
///
/// - `has_irq23`: RP2350 adds DMA_IRQ_2/3 (INTE2..INTS3 @ 0x424..0x43C);
///   RP2040 reuses those byte offsets for TIMER/SNIFF (unimplemented here).
/// - `n_channels_offset`: RP2040 reports N_CHANNELS at 0x448, RP2350 at 0x468
///   (the intervening 0x440..0x468 holds TIMER0-3 / MULTI_CHAN_TRIGGER /
///   SNIFF_CTRL/DATA on RP2350, all unimplemented).
///
/// In this codebase the const-generic channel count `N` uniquely identifies
/// the SoC (12 = RP2040, 16 = RP2350), so [`reg_map`] keys the full offset map
/// on `N`. If a future SoC ever reuses `N == 16` with a
/// different layout, promote `reg_map` to take an explicit map argument.
#[derive(Debug, Clone, Copy)]
struct DmaRegMap {
    /// True when DMA_IRQ_2/3 (INTE2..INTS3) exist as IRQ registers.
    has_irq23: bool,
    /// Byte offset of the read-only N_CHANNELS register.
    n_channels_offset: u32,
    ctrl_writable: u32,
    incr_write_bit: u32,
    treq_shift: u32,
    irq_quiet_bit: u32,
    chain_shift: u32,
    busy_bit: u32,
    count_mask: u32,
}

const RP2040_DMA_MAP: DmaRegMap = DmaRegMap {
    has_irq23: false,
    n_channels_offset: 0x448,
    ctrl_writable: 0x00ff_ffff,
    incr_write_bit: 1 << 5,
    treq_shift: 15,
    irq_quiet_bit: 1 << 21,
    chain_shift: 11,
    busy_bit: 1 << 24,
    count_mask: u32::MAX,
};
const RP2350_DMA_MAP: DmaRegMap = DmaRegMap {
    has_irq23: true,
    n_channels_offset: 0x468,
    ctrl_writable: 0x03ff_ffff,
    incr_write_bit: 1 << 6,
    treq_shift: 17,
    irq_quiet_bit: 1 << 23,
    chain_shift: 13,
    busy_bit: 1 << 26,
    count_mask: 0x0fff_ffff,
};

/// Select the SoC-specific [`DmaRegMap`] from the channel count `N`.
/// `const fn` so the choice folds away at monomorphisation time (zero cost).
const fn reg_map<const N: usize>() -> DmaRegMap {
    if N >= 16 {
        RP2350_DMA_MAP
    } else {
        RP2040_DMA_MAP
    }
}

// CTRL bit positions
const CTRL_EN: u32 = 1 << 0;
const CTRL_DATA_SIZE_SHIFT: u32 = 2;
const CTRL_DATA_SIZE_MASK: u32 = 0x3 << CTRL_DATA_SIZE_SHIFT;
const CTRL_INCR_READ: u32 = 1 << 4;
#[cfg(test)]
const CTRL_INCR_WRITE: u32 = 1 << 5;
#[cfg(test)]
const CTRL_TREQ_SEL_SHIFT: u32 = 15;
#[cfg(test)]
const CTRL_TREQ_SEL_MASK: u32 = 0x3F << CTRL_TREQ_SEL_SHIFT;
#[cfg(test)]
const CTRL_IRQ_QUIET: u32 = 1 << 21;
#[cfg(test)]
const CTRL_BUSY: u32 = 1 << 24;

/// TREQ_SEL value for unpaced (permanent request) transfers.
pub const TREQ_UNPACED: u8 = 0x3F;

/// DREQ index for the ADC FIFO (RP2040 Datasheet §2.5.3.1, DREQ table).
/// A channel with `TREQ_SEL == DREQ_ADC` is paced by the ADC FIFO DREQ.
pub const DREQ_ADC: u8 = 36;

#[derive(Debug, Clone, Copy, Default)]
struct DecodedCtrl {
    en: bool,
    data_size: u32,
    incr_read: bool,
    incr_write: bool,
    treq_sel: u8,
    irq_quiet: bool,
    #[allow(dead_code)]
    chain_to: u8,
}

// ---------------------------------------------------------------------------
// DMA Channel
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DmaChannel {
    /// Read address register (live pointer, advances during transfer).
    read_addr: u32,
    /// Write address register (live pointer, advances during transfer).
    write_addr: u32,
    /// Reload value for transfer count.
    trans_count_reload: u32,
    /// Control register bits.
    ctrl: u32,
    decoded: DecodedCtrl,
    /// Remaining transfer count (live counter).
    remaining: u32,
    /// Channel is busy (transfer in progress or paused).
    busy: bool,
}

impl DmaChannel {
    fn new() -> Self {
        Self {
            read_addr: 0,
            write_addr: 0,
            trans_count_reload: 0,
            ctrl: 0,
            decoded: DecodedCtrl::default(),
            remaining: 0,
            busy: false,
        }
    }

    /// Is EN bit set in CTRL?
    fn enabled(&self) -> bool {
        self.decoded.en
    }

    /// Data size in bytes (1, 2, or 4).
    fn data_size(&self) -> u32 {
        self.decoded.data_size
    }

    fn incr_read(&self) -> bool {
        self.decoded.incr_read
    }

    fn incr_write(&self) -> bool {
        self.decoded.incr_write
    }

    fn treq_sel(&self) -> u8 {
        self.decoded.treq_sel
    }

    fn irq_quiet(&self) -> bool {
        self.decoded.irq_quiet
    }

    /// Start a transfer: copy reload count to live state.
    /// READ_ADDR and WRITE_ADDR are live registers — they are NOT reloaded.
    /// Only TRANS_COUNT has a reload value.
    /// Returns `true` if COUNT is zero, including an RP2350 MODE-only write.
    fn trigger(&mut self, count_mask: u32) -> bool {
        let count = self.trans_count_reload & count_mask;
        if count == 0 {
            // Null trigger: channel completes immediately without transferring.
            // BUSY is not set.
            return true;
        }
        self.remaining = count;
        self.busy = true;
        false
    }

    /// Read the CTRL register value (with BUSY reflected).
    fn read_ctrl(&self, map: DmaRegMap) -> u32 {
        let mut val = self.ctrl;
        if self.busy {
            val |= map.busy_bit;
        }
        val
    }

    /// Write CTRL register bits (without trigger).
    fn write_ctrl(&mut self, value: u32, map: DmaRegMap) {
        self.ctrl = value & map.ctrl_writable;
        self.decoded = DecodedCtrl {
            en: self.ctrl & CTRL_EN != 0,
            data_size: match (self.ctrl & CTRL_DATA_SIZE_MASK) >> CTRL_DATA_SIZE_SHIFT {
                0 => 1,
                1 => 2,
                _ => 4,
            },
            incr_read: self.ctrl & CTRL_INCR_READ != 0,
            incr_write: self.ctrl & map.incr_write_bit != 0,
            treq_sel: ((self.ctrl >> map.treq_shift) & 0x3f) as u8,
            irq_quiet: self.ctrl & map.irq_quiet_bit != 0,
            chain_to: ((self.ctrl >> map.chain_shift) & 0xf) as u8,
        };
    }

    /// Keep RP2350 MODE readable while BUSY exposes the live COUNT.
    fn read_trans_count(&self, count_mask: u32) -> u32 {
        if self.busy {
            (self.trans_count_reload & !count_mask) | self.remaining
        } else {
            self.trans_count_reload
        }
    }
}

// ---------------------------------------------------------------------------
// DMA Controller
// ---------------------------------------------------------------------------

/// DMA controller with `N` channels.
///
/// Phase R-4 follow-up: parameterised over the channel count so the same
/// implementation backs both RP2040 (12 channels, public alias
/// [`DmaController`]) and RP2350 (16 channels — wired separately). All
/// per-channel state is held inline in `[DmaChannel; N]`; the global
/// interrupt registers remain u32 since both 12-bit and 16-bit
/// channel-bitmaps fit there.
#[derive(Debug, Clone)]
pub struct DmaControllerN<const N: usize> {
    channels: [DmaChannel; N],
    /// Busy channels; channel number is the bit index.
    busy_mask: u32,
    /// Raw interrupt status (W1C). Bit n = channel n completed.
    intr: u32,
    /// IRQ0 enable mask.
    inte0: u32,
    /// IRQ0 force bits.
    intf0: u32,
    /// IRQ1 enable mask.
    inte1: u32,
    /// IRQ1 force bits.
    intf1: u32,
    /// IRQ2 enable mask (RP2350-only; stub on RP2040).
    inte2: u32,
    /// IRQ2 force bits (RP2350-only).
    intf2: u32,
    /// IRQ3 enable mask (RP2350-only).
    inte3: u32,
    /// IRQ3 force bits (RP2350-only).
    intf3: u32,
    /// Cached: true when any inte/intf is non-zero.
    irq_any_enabled: bool,
}

/// Public type alias for the RP2040 DMA controller (12 channels). All
/// existing call sites continue to compile unchanged; the underlying
/// generic [`DmaControllerN`] is `pub` so a future RP2350 wiring can
/// instantiate `DmaControllerN<16>` from the same module.
pub type DmaController = DmaControllerN<NUM_CHANNELS>;

impl<const N: usize> Default for DmaControllerN<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> DmaControllerN<N> {
    pub fn new() -> Self {
        Self {
            channels: std::array::from_fn(|_| DmaChannel::new()),
            busy_mask: 0,
            intr: 0,
            inte0: 0,
            intf0: 0,
            inte1: 0,
            intf1: 0,
            inte2: 0,
            intf2: 0,
            inte3: 0,
            intf3: 0,
            irq_any_enabled: false,
        }
    }

    /// Returns `Some(current_tick)` if any channel is busy, `None` otherwise.
    /// The caller provides `current_tick` because DMA doesn't track its own tick.
    pub fn next_due(&self, current_tick: Tick) -> Option<Tick> {
        if self.busy_mask != 0 {
            Some(current_tick)
        } else {
            None
        }
    }

    /// Check if DMA needs to be stepped at the given tick.
    /// Returns true if any channel is busy.
    #[inline]
    pub fn has_active_channels(&self) -> bool {
        self.busy_mask != 0
    }

    /// Returns the next ready transfer WITHOUT modifying channel state.
    /// Returns (channel_index, DmaTransfer).
    pub fn peek_transfer(&self, dreq_state: u64) -> Option<(usize, DmaTransfer)> {
        self.peek_transfer_with(|treq| dreq_state & (1u64 << treq) != 0)
    }

    /// Query busy, enabled channels in priority order, asking about only their TREQ.
    /// The unpaced TREQ is ready without calling the predicate.
    pub fn peek_transfer_with(
        &self,
        mut dreq_asserted: impl FnMut(u8) -> bool,
    ) -> Option<(usize, DmaTransfer)> {
        let mut candidates = self.busy_mask;
        while candidates != 0 {
            let ch_idx = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            let ch = &self.channels[ch_idx];
            if !ch.enabled() {
                continue;
            }
            let treq = ch.treq_sel();
            if treq != TREQ_UNPACED && !dreq_asserted(treq) {
                continue;
            }
            return Some((
                ch_idx,
                DmaTransfer {
                    read_addr: ch.read_addr,
                    write_addr: ch.write_addr,
                    data_size: ch.data_size(),
                    incr_read: ch.incr_read(),
                    incr_write: ch.incr_write(),
                },
            ));
        }
        None
    }

    /// Apply state changes for a previously peeked transfer.
    /// Increments addresses, decrements remaining, handles completion/IRQ.
    pub fn commit_transfer(&mut self, ch_idx: usize) {
        let ch = &mut self.channels[ch_idx];
        let size = ch.data_size();
        if ch.incr_read() {
            ch.read_addr = ch.read_addr.wrapping_add(size);
        }
        if ch.incr_write() {
            ch.write_addr = ch.write_addr.wrapping_add(size);
        }
        ch.remaining -= 1;

        if ch.remaining == 0 {
            ch.busy = false;
            self.busy_mask &= !(1 << ch_idx);
            if !ch.irq_quiet() {
                self.intr |= 1 << ch_idx;
            }
        }
    }

    /// Execute one DMA step: transfer at most one unit from the highest-priority
    /// ready channel (lowest channel number wins).
    ///
    /// `dreq_state`: bitmask where bit N indicates DREQ N is asserted.
    ///
    /// Returns `Some(DmaTransfer)` describing the transfer that should be
    /// performed by the caller (via DmaBus). Returns None if no channel is ready.
    pub fn step(&mut self, dreq_state: u64) -> Option<DmaTransfer> {
        let (ch_idx, transfer) = self.peek_transfer(dreq_state)?;
        self.commit_transfer(ch_idx);
        Some(transfer)
    }

    /// Returns true if any DMA interrupt enable or force bits are set.
    /// When false, all four masked-status aggregators (INTS0/INTS1 plus the
    /// RP2350-only INTS2/INTS3) are guaranteed to be 0.
    #[inline]
    pub fn has_irq_enabled(&self) -> bool {
        self.irq_any_enabled
    }

    /// Predict whether this transfer's completion asserts a DMA IRQ.
    /// Forced bits already contribute to INTS, but do not make a non-completing
    /// or quiet transfer a completion that raises an IRQ.
    pub fn completion_would_raise_irq(&self, ch_idx: usize) -> bool {
        if self.channels[ch_idx].remaining != 1 || self.channels[ch_idx].irq_quiet() {
            return false;
        }
        let bit = 1u32 << ch_idx;
        let pending = self.intr | bit;
        ((pending | self.intf0) & self.inte0)
            | ((pending | self.intf1) & self.inte1)
            | ((pending | self.intf2) & self.inte2)
            | ((pending | self.intf3) & self.inte3)
            != 0
    }

    /// Recompute the irq_any_enabled cache. Call after inte/intf writes.
    #[inline]
    fn refresh_irq_cache(&mut self) {
        self.irq_any_enabled = self.inte0 != 0
            || self.intf0 != 0
            || self.inte1 != 0
            || self.intf1 != 0
            || self.inte2 != 0
            || self.intf2 != 0
            || self.inte3 != 0
            || self.intf3 != 0;
    }

    /// Compute INTS0 = (INTR | INTF0) & INTE0.
    pub fn ints0(&self) -> u32 {
        (self.intr | self.intf0) & self.inte0
    }

    /// Compute INTS1 = (INTR | INTF1) & INTE1.
    pub fn ints1(&self) -> u32 {
        (self.intr | self.intf1) & self.inte1
    }

    /// Compute INTS2 = (INTR | INTF2) & INTE2 (RP2350 IRQ 2).
    pub fn ints2(&self) -> u32 {
        (self.intr | self.intf2) & self.inte2
    }

    /// Compute INTS3 = (INTR | INTF3) & INTE3 (RP2350 IRQ 3).
    pub fn ints3(&self) -> u32 {
        (self.intr | self.intf3) & self.inte3
    }

    /// Raw INTR (W1C, per-channel "completed" flags). Useful for snapshot
    /// recorders that want the raw status without the INTE/INTF mask. Masked
    /// to the architecturally-visible low 16 bits so the snapshot value
    /// matches what firmware reads at the MMIO offset (`read_reg(INTR)`),
    /// rather than internal book-keeping bits beyond ch15.
    #[inline]
    pub fn intr_raw(&self) -> u32 {
        self.intr & 0xFFFF
    }

    /// Read-only point-in-time snapshot of a single DMA channel.
    ///
    /// Built for debug / test code (e.g. RP2350 `SnapshotRecorder` in UI-2)
    /// that needs the live channel state without making the underlying
    /// [`DmaChannel`] fields `pub`. The returned struct is `Copy + Eq` so
    /// callers can diff snapshots cheaply.
    ///
    /// Panics if `idx >= N` (mirrors `[T; N]` indexing).
    pub fn channel_snapshot(&self, idx: usize) -> DmaChannelSnapshot {
        let ch = &self.channels[idx];
        DmaChannelSnapshot {
            read_addr: ch.read_addr,
            write_addr: ch.write_addr,
            // TRANS_COUNT semantic: while busy, the live counter is the
            // "remaining transfers" view (matches `read_trans_count()`);
            // otherwise it is the reload value last written by firmware.
            trans_count: ch.read_trans_count(reg_map::<N>().count_mask),
            ctrl: ch.read_ctrl(reg_map::<N>()),
            busy: ch.busy,
            en: ch.enabled(),
            remaining: ch.remaining,
        }
    }

    // -----------------------------------------------------------------------
    // Register interface (MMIO)
    // -----------------------------------------------------------------------

    /// Read a DMA register. `offset` is relative to DMA base (0x50000000).
    pub fn read_reg(&self, offset: u32) -> u32 {
        // Per-channel registers: `N` channels of `CH_STRIDE` each
        // (RP2040: 12 ch → 0x000..0x300; RP2350: 16 ch → 0x000..0x400).
        if offset < (N as u32) * CH_STRIDE {
            let ch_idx = (offset / CH_STRIDE) as usize;
            let ch_offset = offset % CH_STRIDE;
            return self.read_ch_reg(ch_idx, ch_offset);
        }

        let map = reg_map::<N>();
        match offset {
            INTR => self.intr & 0xFFFF,
            INTE0 => self.inte0 & 0xFFFF,
            INTF0 => self.intf0 & 0xFFFF,
            INTS0 => self.ints0() & 0xFFFF,
            INTE1 => self.inte1 & 0xFFFF,
            INTF1 => self.intf1 & 0xFFFF,
            INTS1 => self.ints1() & 0xFFFF,
            // IRQ2/3 only exist on RP2350. On RP2040 these offsets are
            // TIMER/SNIFF (unimplemented) and must read as 0.
            INTE2 if map.has_irq23 => self.inte2 & 0xFFFF,
            INTF2 if map.has_irq23 => self.intf2 & 0xFFFF,
            INTS2 if map.has_irq23 => self.ints2() & 0xFFFF,
            INTE3 if map.has_irq23 => self.inte3 & 0xFFFF,
            INTF3 if map.has_irq23 => self.intf3 & 0xFFFF,
            INTS3 if map.has_irq23 => self.ints3() & 0xFFFF,
            // N_CHANNELS lives at a SoC-specific offset (RP2040 0x448,
            // RP2350 0x468); match it by value rather than a const arm.
            _ if offset == map.n_channels_offset => N as u32,
            _ => 0, // unimplemented registers read as 0
        }
    }

    /// Read a DMA register (mutable self needed for side-effect registers).
    /// Currently no side-effect reads, so delegates to read_reg.
    pub fn read_reg_mut(&mut self, offset: u32) -> u32 {
        self.read_reg(offset)
    }

    /// Write a DMA register. `offset` is relative to DMA base.
    /// `write_kind` handles APB SET/CLR/XOR aliases.
    pub fn write_reg(&mut self, offset: u32, value: u32, write_kind: WriteKind) {
        // Channel registers
        if offset < (N as u32) * CH_STRIDE {
            let ch_idx = (offset / CH_STRIDE) as usize;
            let ch_offset = offset % CH_STRIDE;
            self.write_ch_reg(ch_idx, ch_offset, value, write_kind);
            return;
        }

        let map = reg_map::<N>();
        match offset {
            INTR => {
                // W1C: writing 1 bits clears corresponding INTR bits.
                // For W1C registers, alias semantics are not meaningful —
                // the written value is always used directly as the clear mask.
                self.intr &= !(value & 0xFFFF);
            }
            INTE0 => {
                self.inte0 = apply_write(self.inte0, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTF0 => {
                self.intf0 = apply_write(self.intf0, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTS0 => {
                // W1C: writing clears corresponding bits in INTR.
                self.intr &= !(value & 0xFFFF);
            }
            INTE1 => {
                self.inte1 = apply_write(self.inte1, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTF1 => {
                self.intf1 = apply_write(self.intf1, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTS1 => {
                // W1C: writing clears corresponding bits in INTR.
                self.intr &= !(value & 0xFFFF);
            }
            // IRQ2/3 only exist on RP2350. On RP2040 these offsets are
            // TIMER/SNIFF (unimplemented) and writes are ignored.
            INTE2 if map.has_irq23 => {
                self.inte2 = apply_write(self.inte2, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTF2 if map.has_irq23 => {
                self.intf2 = apply_write(self.intf2, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTS2 if map.has_irq23 => {
                // W1C: writing clears corresponding bits in INTR.
                self.intr &= !(value & 0xFFFF);
            }
            INTE3 if map.has_irq23 => {
                self.inte3 = apply_write(self.inte3, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTF3 if map.has_irq23 => {
                self.intf3 = apply_write(self.intf3, value, write_kind) & 0xFFFF;
                self.refresh_irq_cache();
            }
            INTS3 if map.has_irq23 => {
                // W1C: writing clears corresponding bits in INTR.
                self.intr &= !(value & 0xFFFF);
            }
            _ => {} // ignore writes to unimplemented registers
        }
    }

    // -----------------------------------------------------------------------
    // Per-channel register read/write
    // -----------------------------------------------------------------------

    fn read_ch_reg(&self, ch_idx: usize, offset: u32) -> u32 {
        let ch = &self.channels[ch_idx];
        let map = reg_map::<N>();
        match offset {
            // READ_ADDR is always a live pointer
            CH_READ_ADDR | CH_AL1_READ_ADDR | CH_AL2_READ_ADDR | CH_AL3_READ_ADDR_TRIG => {
                ch.read_addr
            }
            // WRITE_ADDR is always a live pointer
            CH_WRITE_ADDR | CH_AL1_WRITE_ADDR | CH_AL3_WRITE_ADDR | CH_AL2_WRITE_ADDR_TRIG => {
                ch.write_addr
            }
            CH_TRANS_COUNT | CH_AL1_TRANS_COUNT_TRIG | CH_AL2_TRANS_COUNT | CH_AL3_TRANS_COUNT => {
                ch.read_trans_count(map.count_mask)
            }
            CH_CTRL_TRIG | CH_AL1_CTRL | CH_AL2_CTRL | CH_AL3_CTRL => ch.read_ctrl(map),
            _ => 0,
        }
    }

    fn write_ch_reg(&mut self, ch_idx: usize, offset: u32, value: u32, write_kind: WriteKind) {
        let map = reg_map::<N>();
        match offset {
            // --- READ_ADDR (no trigger) ---
            CH_READ_ADDR | CH_AL1_READ_ADDR | CH_AL2_READ_ADDR => {
                let ch = &mut self.channels[ch_idx];
                ch.read_addr = apply_write(ch.read_addr, value, write_kind);
            }
            // --- WRITE_ADDR (no trigger) ---
            CH_WRITE_ADDR | CH_AL1_WRITE_ADDR | CH_AL3_WRITE_ADDR => {
                let ch = &mut self.channels[ch_idx];
                ch.write_addr = apply_write(ch.write_addr, value, write_kind);
            }
            // --- TRANS_COUNT (no trigger) ---
            CH_TRANS_COUNT | CH_AL2_TRANS_COUNT | CH_AL3_TRANS_COUNT => {
                let ch = &mut self.channels[ch_idx];
                ch.trans_count_reload = apply_write(ch.trans_count_reload, value, write_kind);
            }
            // --- CTRL (no trigger) ---
            CH_AL1_CTRL | CH_AL2_CTRL | CH_AL3_CTRL => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.read_ctrl(map), value, write_kind);
                ch.write_ctrl(effective, map);
            }
            // --- CTRL + TRIGGER ---
            CH_CTRL_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.read_ctrl(map), value, write_kind);
                ch.write_ctrl(effective, map);
                if ch.enabled() && !ch.busy {
                    let null_trigger = ch.trigger(map.count_mask);
                    if null_trigger {
                        // Null trigger always raises IRQ (even with IRQ_QUIET).
                        self.intr |= 1 << ch_idx;
                    } else {
                        self.busy_mask |= 1 << ch_idx;
                    }
                }
            }
            // --- TRANS_COUNT + TRIGGER ---
            CH_AL1_TRANS_COUNT_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.trans_count_reload, value, write_kind);
                ch.trans_count_reload = effective;
                // "Writing a nonzero value will reload the channel counter and start the channel."
                if effective & map.count_mask != 0 && ch.enabled() {
                    let null_trigger = ch.trigger(map.count_mask);
                    if !null_trigger {
                        self.busy_mask |= 1 << ch_idx;
                    }
                }
            }
            // --- WRITE_ADDR + TRIGGER ---
            CH_AL2_WRITE_ADDR_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.write_addr, value, write_kind);
                ch.write_addr = effective;
                // SVD: "Writing a nonzero value will reload the channel counter
                // and start the channel."
                if effective != 0 && ch.enabled() && !ch.busy {
                    let null_trigger = ch.trigger(map.count_mask);
                    if null_trigger {
                        self.intr |= 1 << ch_idx;
                    } else {
                        self.busy_mask |= 1 << ch_idx;
                    }
                }
            }
            // --- READ_ADDR + TRIGGER ---
            CH_AL3_READ_ADDR_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.read_addr, value, write_kind);
                ch.read_addr = effective;
                // SVD: "Writing a nonzero value will reload the channel counter
                // and start the channel."
                if effective != 0 && ch.enabled() && !ch.busy {
                    let null_trigger = ch.trigger(map.count_mask);
                    if null_trigger {
                        self.intr |= 1 << ch_idx;
                    } else {
                        self.busy_mask |= 1 << ch_idx;
                    }
                }
            }
            _ => {} // ignore writes to undefined offsets
        }
    }
}

/// Apply WriteKind to produce the effective value (free function to avoid borrow issues).
fn apply_write(current: u32, value: u32, write_kind: WriteKind) -> u32 {
    match write_kind {
        WriteKind::Normal => value,
        _ => write_kind.apply(current, value),
    }
}

// ---------------------------------------------------------------------------
// Transfer descriptor
// ---------------------------------------------------------------------------

/// Describes a single DMA transfer operation.
/// The caller (system) is responsible for performing the actual bus access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaTransfer {
    pub read_addr: u32,
    pub write_addr: u32,
    /// Transfer size in bytes: 1, 2, or 4.
    pub data_size: u32,
    pub incr_read: bool,
    pub incr_write: bool,
}

/// Compact, read-only snapshot of one DMA channel.
///
/// Returned by [`DmaControllerN::channel_snapshot`]. Designed for the
/// system-level `SnapshotRecorder` (debug / replay) so the recorder does
/// not need access to the private [`DmaChannel`] fields. Mirrors what a
/// developer would see in a single peripheral inspector row.
///
/// Compact-by-design: only fields that change during normal DMA operation
/// are included. Chain target, ring, sniff and other Phase-C-out-of-scope
/// fields stay encoded in `ctrl` rather than exploded into structs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DmaChannelSnapshot {
    /// Live `READ_ADDR` pointer (advances during transfer if `INCR_READ`).
    pub read_addr: u32,
    /// Live `WRITE_ADDR` pointer (advances during transfer if `INCR_WRITE`).
    pub write_addr: u32,
    /// `TRANS_COUNT` value as the firmware would read it: while `busy`
    /// this is the remaining count, otherwise the last reload value.
    pub trans_count: u32,
    /// `CTRL_TRIG` value (with BUSY bit reflected; W1C/RO bits visible).
    pub ctrl: u32,
    /// True while a transfer is in progress (also paused with `EN=0`).
    pub busy: bool,
    /// Convenience cache of `CTRL.EN`.
    pub en: bool,
    /// Remaining transfer count (independent of busy — 0 when idle).
    pub remaining: u32,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soc_ctrl_layouts_roundtrip_and_busy() {
        for (channels, writable, busy_bit) in
            [(12, 0x00ff_ffff, 1 << 24), (16, 0x03ff_ffff, 1 << 26)]
        {
            if channels == 12 {
                let mut dma = DmaControllerN::<12>::new();
                dma.write_reg(CH_AL1_CTRL, writable, WriteKind::Normal);
                assert_eq!(dma.read_reg(CH_AL1_CTRL), writable & !(1 << 24));
                assert_eq!(dma.channels[0].decoded.chain_to, 15);
                dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
                dma.write_reg(CH_CTRL_TRIG, writable, WriteKind::Normal);
                assert_ne!(dma.read_reg(CH_CTRL_TRIG) & busy_bit, 0);
            } else {
                let mut dma = DmaControllerN::<16>::new();
                dma.write_reg(CH_AL1_CTRL, writable, WriteKind::Normal);
                assert_eq!(dma.read_reg(CH_AL1_CTRL), writable);
                assert_eq!(dma.channels[0].decoded.chain_to, 15);
                dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
                dma.write_reg(CH_CTRL_TRIG, writable, WriteKind::Normal);
                assert_ne!(dma.read_reg(CH_CTRL_TRIG) & busy_bit, 0);
                assert_eq!(dma.read_reg(CH_CTRL_TRIG) & (1 << 27), 0);
            }
        }
    }

    #[test]
    fn rp2350_increment_reverse_and_treq_positions() {
        let mut dma = DmaControllerN::<16>::new();
        dma.write_reg(CH_READ_ADDR, 0x2000_0000, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x2000_1000, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        dma.write_reg(
            CH_CTRL_TRIG,
            1 | (2 << 2) | (1 << 5) | (1 << 6) | (36 << 17),
            WriteKind::Normal,
        );
        assert!(
            dma.peek_transfer_with(|treq| {
                assert_eq!(treq, 36);
                false
            })
            .is_none()
        );
        let (_, transfer) = dma.peek_transfer_with(|treq| treq == 36).unwrap();
        assert!(!transfer.incr_read);
        assert!(transfer.incr_write);
        dma.commit_transfer(0);
        assert_eq!(dma.read_reg(CH_READ_ADDR), 0x2000_0000);
        assert_eq!(dma.read_reg(CH_WRITE_ADDR), 0x2000_1004);
        assert_ne!(dma.read_reg(CH_CTRL_TRIG) & (1 << 5), 0);

        let mut reverse_only = DmaControllerN::<16>::new();
        reverse_only.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        reverse_only.write_reg(CH_CTRL_TRIG, 1 | (1 << 5) | (0x3f << 17), WriteKind::Normal);
        assert!(!reverse_only.peek_transfer(0).unwrap().1.incr_write);
        reverse_only.commit_transfer(0);
        assert_eq!(reverse_only.read_reg(CH_WRITE_ADDR), 0);
    }

    #[test]
    fn rp2350_transfer_count_mode_is_not_counted() {
        let mut dma = DmaControllerN::<16>::new();
        dma.write_reg(CH_TRANS_COUNT, 0x1000_0002, WriteKind::Normal);
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 0x1000_0002);
        dma.write_reg(CH_CTRL_TRIG, 1 | (0x3f << 17), WriteKind::Normal);
        assert_eq!(dma.channel_snapshot(0).remaining, 2);
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 0x1000_0002);
        dma.commit_transfer(0);
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 0x1000_0001);
        dma.commit_transfer(0);
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 0x1000_0002);

        let mut rp2040 = DmaControllerN::<12>::new();
        rp2040.write_reg(CH_TRANS_COUNT, 0x1000_0002, WriteKind::Normal);
        rp2040.write_reg(CH_CTRL_TRIG, 1 | (0x3f << 15), WriteKind::Normal);
        assert_eq!(rp2040.channel_snapshot(0).remaining, 0x1000_0002);
    }

    fn make_dma() -> DmaController {
        DmaController::new()
    }

    #[test]
    fn completion_irq_prediction_matches_commit() {
        for count in [1, 2] {
            for quiet in [false, true] {
                for line in 0..4u32 {
                    for forced in [false, true] {
                        let mut dma = DmaControllerN::<16>::new();
                        dma.write_reg(CH_TRANS_COUNT, count, WriteKind::Normal);
                        dma.write_reg(INTE0 + line * 0x10, 1, WriteKind::Normal);
                        if forced {
                            dma.write_reg(INTF0 + line * 0x10, 1, WriteKind::Normal);
                        }
                        dma.write_reg(
                            CH_CTRL_TRIG,
                            CTRL_EN
                                | ((TREQ_UNPACED as u32) << 17)
                                | if quiet { 1 << 23 } else { 0 },
                            WriteKind::Normal,
                        );
                        let predicted = dma.completion_would_raise_irq(0);
                        dma.commit_transfer(0);
                        let asserted = (dma.ints0() | dma.ints1() | dma.ints2() | dma.ints3()) != 0;
                        assert_eq!(
                            predicted,
                            count == 1 && !quiet && asserted,
                            "count={count} quiet={quiet} line={line} forced={forced}"
                        );
                    }
                }
            }
        }
    }

    // --- Register round-trip tests ---

    #[test]
    fn ctrl_fields_roundtrip() {
        let mut dma = make_dma();
        // Write CTRL via AL1_CTRL (no trigger): EN=1, DATA_SIZE=2 (word),
        // INCR_READ=1, INCR_WRITE=1, TREQ_SEL=0x3F, IRQ_QUIET=0
        let ctrl_val = CTRL_EN
            | (2 << CTRL_DATA_SIZE_SHIFT)
            | CTRL_INCR_READ
            | CTRL_INCR_WRITE
            | (0x3F << CTRL_TREQ_SEL_SHIFT);
        dma.write_reg(CH_AL1_CTRL, ctrl_val, WriteKind::Normal);

        let read_back = dma.read_reg(CH_CTRL_TRIG);
        assert_eq!(read_back & CTRL_EN, CTRL_EN, "EN");
        assert_eq!(
            (read_back & CTRL_DATA_SIZE_MASK) >> CTRL_DATA_SIZE_SHIFT,
            2,
            "DATA_SIZE"
        );
        assert_eq!(read_back & CTRL_INCR_READ, CTRL_INCR_READ, "INCR_READ");
        assert_eq!(read_back & CTRL_INCR_WRITE, CTRL_INCR_WRITE, "INCR_WRITE");
        assert_eq!(
            (read_back & CTRL_TREQ_SEL_MASK) >> CTRL_TREQ_SEL_SHIFT,
            0x3F,
            "TREQ_SEL"
        );
        assert_eq!(read_back & CTRL_IRQ_QUIET, 0, "IRQ_QUIET");
        assert_eq!(read_back & CTRL_BUSY, 0, "BUSY should be 0 when idle");
    }

    #[test]
    fn read_write_addr_roundtrip() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x2000_0100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x2000_0200, WriteKind::Normal);
        assert_eq!(dma.read_reg(CH_READ_ADDR), 0x2000_0100);
        assert_eq!(dma.read_reg(CH_WRITE_ADDR), 0x2000_0200);
        // Aliases should read the same
        assert_eq!(dma.read_reg(CH_AL1_READ_ADDR), 0x2000_0100);
        assert_eq!(dma.read_reg(CH_AL3_WRITE_ADDR), 0x2000_0200);
    }

    #[test]
    fn trans_count_reload_semantics() {
        let mut dma = make_dma();
        // Write reload value
        dma.write_reg(CH_TRANS_COUNT, 100, WriteKind::Normal);
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 100);

        // Start a transfer
        let ctrl = CTRL_EN
            | CTRL_INCR_READ
            | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // BUSY should be set
        assert_ne!(dma.read_reg(CH_CTRL_TRIG) & CTRL_BUSY, 0);
        // TRANS_COUNT should return remaining (100, no transfers yet)
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 100);

        // One transfer
        dma.step(0);
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 99);

        // Writing TRANS_COUNT during active transfer updates reload only
        dma.write_reg(CH_TRANS_COUNT, 50, WriteKind::Normal);
        assert_eq!(dma.channels[0].trans_count_reload, 50);
        // But remaining is still 99
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 99);
    }

    // --- Trigger tests ---

    #[test]
    fn ctrl_trig_starts_transfer() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 4, WriteKind::Normal);

        // Write CTRL_TRIG with EN=1
        let ctrl = CTRL_EN
            | CTRL_INCR_READ
            | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        assert!(dma.channels[0].busy);
        assert_eq!(dma.channels[0].remaining, 4);
    }

    #[test]
    fn al1_ctrl_does_not_trigger() {
        let mut dma = make_dma();
        dma.write_reg(CH_TRANS_COUNT, 4, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
        // Should NOT start
        assert!(!dma.channels[0].busy);
    }

    #[test]
    fn al1_trans_count_trig_starts() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        let ctrl = CTRL_EN | CTRL_INCR_READ | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
        assert!(!dma.channels[0].busy);

        // Writing nonzero to AL1_TRANS_COUNT_TRIG starts the channel
        dma.write_reg(CH_AL1_TRANS_COUNT_TRIG, 10, WriteKind::Normal);
        assert!(dma.channels[0].busy);
        assert_eq!(dma.channels[0].remaining, 10);
    }

    #[test]
    fn al2_write_addr_trig_starts() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 5, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);

        dma.write_reg(CH_AL2_WRITE_ADDR_TRIG, 0x200, WriteKind::Normal);
        assert!(dma.channels[0].busy);
        assert_eq!(dma.channels[0].write_addr, 0x200);
    }

    #[test]
    fn al3_read_addr_trig_starts() {
        let mut dma = make_dma();
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 5, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);

        dma.write_reg(CH_AL3_READ_ADDR_TRIG, 0x100, WriteKind::Normal);
        assert!(dma.channels[0].busy);
        assert_eq!(dma.channels[0].read_addr, 0x100);
    }

    // --- Transfer mechanics ---

    #[test]
    fn unpaced_word_transfer() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x2000_0000, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x2000_1000, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 3, WriteKind::Normal);
        let ctrl = CTRL_EN
            | (2 << CTRL_DATA_SIZE_SHIFT)
            | CTRL_INCR_READ
            | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // Transfer 1
        let t = dma.step(0).unwrap();
        assert_eq!(t.read_addr, 0x2000_0000);
        assert_eq!(t.write_addr, 0x2000_1000);
        assert_eq!(t.data_size, 4);
        assert!(t.incr_read);
        assert!(t.incr_write);
        assert_eq!(dma.channels[0].remaining, 2);

        // Transfer 2
        let t = dma.step(0).unwrap();
        assert_eq!(t.read_addr, 0x2000_0004);
        assert_eq!(t.write_addr, 0x2000_1004);

        // Transfer 3 (last)
        let t = dma.step(0).unwrap();
        assert_eq!(t.read_addr, 0x2000_0008);
        assert_eq!(t.write_addr, 0x2000_1008);
        assert!(!dma.channels[0].busy, "should complete after 3 transfers");

        // No more transfers
        assert!(dma.step(0).is_none());
    }

    #[test]
    fn byte_transfer_increments_by_one() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        let ctrl = CTRL_EN | (0 << CTRL_DATA_SIZE_SHIFT) // byte
            | CTRL_INCR_READ | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        let t1 = dma.step(0).unwrap();
        assert_eq!(t1.data_size, 1);
        let t2 = dma.step(0).unwrap();
        assert_eq!(t2.read_addr, 0x101);
        assert_eq!(t2.write_addr, 0x201);
    }

    #[test]
    fn halfword_transfer() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        let ctrl = CTRL_EN | (1 << CTRL_DATA_SIZE_SHIFT) // halfword
            | CTRL_INCR_READ | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        dma.step(0).unwrap();
        let t2 = dma.step(0).unwrap();
        assert_eq!(t2.read_addr, 0x102);
        assert_eq!(t2.write_addr, 0x202);
        assert_eq!(t2.data_size, 2);
    }

    #[test]
    fn no_increment_transfers() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 3, WriteKind::Normal);
        // No INCR_READ, no INCR_WRITE
        let ctrl =
            CTRL_EN | (2 << CTRL_DATA_SIZE_SHIFT) | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        let t1 = dma.step(0).unwrap();
        let t2 = dma.step(0).unwrap();
        let t3 = dma.step(0).unwrap();
        assert_eq!(t1.read_addr, 0x100);
        assert_eq!(t2.read_addr, 0x100);
        assert_eq!(t3.read_addr, 0x100);
        assert_eq!(t1.write_addr, 0x200);
        assert_eq!(t2.write_addr, 0x200);
        assert_eq!(t3.write_addr, 0x200);
    }

    // --- Completion + IRQ ---

    #[test]
    fn completion_sets_intr() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        assert_eq!(dma.intr, 0);
        dma.step(0);
        assert_eq!(dma.intr & 1, 1, "INTR bit 0 should be set");
    }

    #[test]
    fn irq_quiet_suppresses_intr() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl = CTRL_EN | CTRL_IRQ_QUIET | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        dma.step(0);
        assert_eq!(dma.intr, 0, "INTR should be 0 with IRQ_QUIET");
    }

    #[test]
    fn null_trigger_immediate_completion() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 0, WriteKind::Normal); // null trigger

        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // Channel should not be busy (null trigger completes immediately)
        assert!(!dma.channels[0].busy);
        // INTR should be set (not IRQ_QUIET)
        assert_eq!(dma.intr & 1, 1);
    }

    #[test]
    fn null_trigger_with_irq_quiet_still_raises_irq() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 0, WriteKind::Normal); // null trigger

        let ctrl = CTRL_EN | CTRL_IRQ_QUIET | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        assert!(!dma.channels[0].busy);
        // Null trigger raises IRQ even with IRQ_QUIET
        assert_eq!(
            dma.intr & 1,
            1,
            "null trigger should raise IRQ despite IRQ_QUIET"
        );
    }

    #[test]
    fn busy_bit_reflects_state() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);

        assert_eq!(dma.read_reg(CH_CTRL_TRIG) & CTRL_BUSY, 0, "idle");

        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        assert_ne!(
            dma.read_reg(CH_CTRL_TRIG) & CTRL_BUSY,
            0,
            "busy after trigger"
        );

        dma.step(0); // 1 remaining
        assert_ne!(dma.read_reg(CH_CTRL_TRIG) & CTRL_BUSY, 0, "still busy");

        dma.step(0); // 0 remaining, complete
        assert_eq!(
            dma.read_reg(CH_CTRL_TRIG) & CTRL_BUSY,
            0,
            "idle after complete"
        );
    }

    // --- EN/BUSY pause semantics ---

    #[test]
    fn en_clear_pauses_transfer() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 10, WriteKind::Normal);
        let ctrl = CTRL_EN | (2 << CTRL_DATA_SIZE_SHIFT) // word
            | CTRL_INCR_READ | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // Do 3 word transfers
        dma.step(0);
        dma.step(0);
        dma.step(0);
        assert_eq!(dma.channels[0].remaining, 7);

        // Clear EN (pause)
        dma.write_reg(CH_AL1_CTRL, ctrl & !CTRL_EN, WriteKind::Normal);
        assert!(dma.channels[0].busy, "BUSY should remain high");
        assert!(!dma.channels[0].enabled(), "EN should be clear");

        // step should not transfer
        assert!(dma.step(0).is_none(), "paused channel should not transfer");
        assert_eq!(dma.channels[0].remaining, 7, "remaining unchanged");

        // Re-enable
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
        let t = dma.step(0).unwrap();
        assert_eq!(
            t.read_addr,
            0x100 + 3 * 4,
            "should resume from where it paused"
        );
    }

    // --- Multi-channel priority ---

    #[test]
    fn lower_channel_number_wins() {
        let mut dma = make_dma();
        let ctrl = CTRL_EN
            | CTRL_INCR_READ
            | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;

        // Set up ch1 first, then ch0
        let ch1_base = CH_STRIDE;
        dma.write_reg(ch1_base + CH_READ_ADDR, 0x1000, WriteKind::Normal);
        dma.write_reg(ch1_base + CH_WRITE_ADDR, 0x2000, WriteKind::Normal);
        dma.write_reg(ch1_base + CH_TRANS_COUNT, 5, WriteKind::Normal);
        dma.write_reg(ch1_base + CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        let ch0_base = 0;
        dma.write_reg(ch0_base + CH_READ_ADDR, 0x3000, WriteKind::Normal);
        dma.write_reg(ch0_base + CH_WRITE_ADDR, 0x4000, WriteKind::Normal);
        dma.write_reg(ch0_base + CH_TRANS_COUNT, 5, WriteKind::Normal);
        dma.write_reg(ch0_base + CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // ch0 should win (lower number)
        let t = dma.step(0).unwrap();
        assert_eq!(t.read_addr, 0x3000, "ch0 should transfer first");
    }

    #[test]
    fn one_transfer_per_step() {
        let mut dma = make_dma();
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;

        // Set up ch0 and ch1, both with 2 transfers
        for ch in 0..2 {
            let base = ch as u32 * CH_STRIDE;
            dma.write_reg(
                base + CH_READ_ADDR,
                0x100 * (ch as u32 + 1),
                WriteKind::Normal,
            );
            dma.write_reg(
                base + CH_WRITE_ADDR,
                0x200 * (ch as u32 + 1),
                WriteKind::Normal,
            );
            dma.write_reg(base + CH_TRANS_COUNT, 2, WriteKind::Normal);
            dma.write_reg(base + CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        }

        // Each step should only do 1 transfer
        let t1 = dma.step(0).unwrap();
        assert_eq!(t1.read_addr, 0x100, "first step: ch0");
        assert_eq!(dma.channels[0].remaining, 1);
        assert_eq!(dma.channels[1].remaining, 2, "ch1 untouched");
    }

    // --- DREQ paced transfers ---

    #[test]
    fn paced_transfer_waits_for_dreq() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 3, WriteKind::Normal);
        // TREQ_SEL = 4 (PIO0 RX0)
        let ctrl = CTRL_EN | CTRL_INCR_READ | CTRL_INCR_WRITE | (4u32 << CTRL_TREQ_SEL_SHIFT);
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // No DREQ asserted
        assert!(dma.step(0).is_none(), "should not transfer without DREQ");
        assert_eq!(dma.channels[0].remaining, 3);

        // Assert DREQ bit 4
        let dreq: u64 = 1 << 4;
        let t = dma.step(dreq).unwrap();
        assert_eq!(t.read_addr, 0x100, "should transfer with DREQ");
        assert_eq!(dma.channels[0].remaining, 2);

        // DREQ deasserted again
        assert!(dma.step(0).is_none());
        assert_eq!(dma.channels[0].remaining, 2);
    }

    // --- Interrupt register tests ---

    #[test]
    fn intr_w1c() {
        let mut dma = make_dma();
        // Complete ch0 to set INTR bit 0
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        dma.step(0);
        assert_eq!(dma.read_reg(INTR) & 1, 1);

        // W1C: write 1 to bit 0 clears it
        dma.write_reg(INTR, 1, WriteKind::Normal);
        assert_eq!(dma.read_reg(INTR) & 1, 0);
    }

    #[test]
    fn ints0_calculation() {
        let mut dma = make_dma();
        dma.intr = 0x0005; // ch0, ch2 completed
        dma.inte0 = 0x0003; // only ch0, ch1 enabled
        dma.intf0 = 0x0002; // force ch1
        // INTS0 = (0x0005 | 0x0002) & 0x0003 = 0x0007 & 0x0003 = 0x0003
        assert_eq!(dma.ints0(), 0x0003);
    }

    #[test]
    fn ints0_w1c_clears_intr() {
        let mut dma = make_dma();
        dma.intr = 0x0005;
        // Write to INTS0 to clear bit 0 from INTR
        dma.write_reg(INTS0, 0x0001, WriteKind::Normal);
        assert_eq!(dma.intr, 0x0004, "bit 0 should be cleared in INTR");
    }

    #[test]
    fn ints1_w1c_clears_intr() {
        let mut dma = make_dma();
        dma.intr = 0x0005;
        dma.write_reg(INTS1, 0x0004, WriteKind::Normal);
        assert_eq!(dma.intr, 0x0001, "bit 2 should be cleared in INTR");
    }

    #[test]
    fn inte_intf_readback() {
        let mut dma = make_dma();
        dma.write_reg(INTE0, 0x00FF, WriteKind::Normal);
        assert_eq!(dma.read_reg(INTE0), 0x00FF);
        dma.write_reg(INTF0, 0x0003, WriteKind::Normal);
        assert_eq!(dma.read_reg(INTF0), 0x0003);
        dma.write_reg(INTE1, 0x0F0F, WriteKind::Normal);
        assert_eq!(dma.read_reg(INTE1), 0x0F0F);
        dma.write_reg(INTF1, 0x0001, WriteKind::Normal);
        assert_eq!(dma.read_reg(INTF1), 0x0001);
    }

    // --- WriteKind (APB alias) tests ---

    #[test]
    fn write_kind_set_on_inte() {
        let mut dma = make_dma();
        dma.write_reg(INTE0, 0x0003, WriteKind::Normal);
        // SET bits 2 and 3
        dma.write_reg(INTE0, 0x000C, WriteKind::Set);
        assert_eq!(dma.read_reg(INTE0), 0x000F);
    }

    #[test]
    fn write_kind_clr_on_inte() {
        let mut dma = make_dma();
        dma.write_reg(INTE0, 0x000F, WriteKind::Normal);
        // CLR bits 0 and 1
        dma.write_reg(INTE0, 0x0003, WriteKind::Clr);
        assert_eq!(dma.read_reg(INTE0), 0x000C);
    }

    #[test]
    fn write_kind_xor_on_ctrl() {
        let mut dma = make_dma();
        let ctrl = CTRL_EN | CTRL_INCR_READ;
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
        // XOR to toggle INCR_READ
        dma.write_reg(CH_AL1_CTRL, CTRL_INCR_READ, WriteKind::Xor);
        let read_back = dma.read_reg(CH_CTRL_TRIG);
        assert_eq!(
            read_back & CTRL_INCR_READ,
            0,
            "INCR_READ should be toggled off"
        );
        assert_ne!(read_back & CTRL_EN, 0, "EN should remain");
    }

    // --- N_CHANNELS register ---

    #[test]
    fn n_channels_reads_12() {
        let dma = make_dma();
        assert_eq!(dma.read_reg(0x448), 12);
    }

    // --- SoC-specific register map (#3) ---

    /// RP2040 (N=12): the bytes 0x424/0x428/0x42C/0x434/0x438 are
    /// TIMER/SNIFF (unimplemented), NOT DMA_IRQ_2/3. Writes must be
    /// no-ops and reads must return 0; the IRQ2/3 backing fields stay 0
    /// and never get into the irq-enabled cache.
    #[test]
    fn rp2040_irq23_offsets_not_absorbed() {
        let mut dma: DmaControllerN<12> = DmaControllerN::new();
        for off in [0x424u32, 0x428, 0x42C, 0x434, 0x438] {
            dma.write_reg(off, 0xFFFF, WriteKind::Normal);
            assert_eq!(dma.read_reg(off), 0, "RP2040 {off:#06X} must read 0");
        }
        assert_eq!(dma.inte2, 0, "INTE2 backing field untouched on RP2040");
        assert_eq!(dma.inte3, 0, "INTE3 backing field untouched on RP2040");
        assert!(
            !dma.has_irq_enabled(),
            "RP2040 IRQ2/3 writes must not arm the irq cache"
        );
        // N_CHANNELS stays at 0x448 on RP2040.
        assert_eq!(dma.read_reg(0x448), 12);
    }

    /// RP2350 (N=16): IRQ2/3 registers are live and round-trip, and
    /// N_CHANNELS moves to 0x468. 0x448 is TIMER2 (unimplemented) → 0.
    #[test]
    fn rp2350_irq23_active_and_n_channels_at_0x468() {
        let mut dma: DmaControllerN<16> = DmaControllerN::new();
        dma.write_reg(INTE2, 0x3000, WriteKind::Normal);
        dma.write_reg(INTE3, 0xC000, WriteKind::Normal);
        assert_eq!(dma.read_reg(INTE2), 0x3000);
        assert_eq!(dma.read_reg(INTE3), 0xC000);
        assert!(dma.has_irq_enabled(), "RP2350 IRQ2/3 arm the irq cache");

        assert_eq!(dma.read_reg(0x468), 16, "RP2350 N_CHANNELS at 0x468");
        assert_eq!(
            dma.read_reg(0x448),
            0,
            "0x448 is TIMER2 (unimplemented) on RP2350, not N_CHANNELS"
        );
    }

    /// W1C registers (INTR/INTS) must clear the written bits regardless of
    /// the atomic-alias write kind — an alias must not turn a W1C clear
    /// into a sloppy OR/XOR.
    #[test]
    fn w1c_ignores_atomic_alias() {
        let mut dma = make_dma();
        dma.intr = 0x000F;
        // Even via a SET alias, INTR is W1C: bit 0 is cleared, not OR'd.
        dma.write_reg(INTR, 0x0001, WriteKind::Set);
        assert_eq!(dma.intr, 0x000E, "INTR W1C must ignore SET alias");

        // INTS0 W1C via a CLR alias still clears the written INTR bit.
        dma.write_reg(INTS0, 0x0002, WriteKind::Clr);
        assert_eq!(dma.intr, 0x000C, "INTS0 W1C must ignore CLR alias");
    }

    #[test]
    fn al2_write_addr_trig_zero_does_not_trigger() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 5, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);

        // Writing 0 to AL2_WRITE_ADDR_TRIG should NOT trigger
        dma.write_reg(CH_AL2_WRITE_ADDR_TRIG, 0, WriteKind::Normal);
        assert!(
            !dma.channels[0].busy,
            "zero write to AL2_WRITE_ADDR_TRIG should not trigger"
        );
        assert_eq!(dma.channels[0].write_addr, 0);
    }

    #[test]
    fn al3_read_addr_trig_zero_does_not_trigger() {
        let mut dma = make_dma();
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 5, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);

        // Writing 0 to AL3_READ_ADDR_TRIG should NOT trigger
        dma.write_reg(CH_AL3_READ_ADDR_TRIG, 0, WriteKind::Normal);
        assert!(
            !dma.channels[0].busy,
            "zero write to AL3_READ_ADDR_TRIG should not trigger"
        );
        assert_eq!(dma.channels[0].read_addr, 0);
    }

    #[test]
    fn next_due_reports_active() {
        use essiun_core::time::Tick;
        let mut dma = make_dma();
        assert_eq!(dma.next_due(Tick(100)), None);

        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        assert_eq!(dma.next_due(Tick(100)), Some(Tick(100)));
        assert_eq!(dma.next_due(Tick(200)), Some(Tick(200)));

        dma.step(0);
        dma.step(0);
        assert_eq!(dma.next_due(Tick(300)), None);
    }

    // --- Multi-channel with different channels ---

    #[test]
    fn channel_2_operates_independently() {
        let mut dma = make_dma();
        let ch2_base = 2 * CH_STRIDE;
        dma.write_reg(ch2_base + CH_READ_ADDR, 0xA000, WriteKind::Normal);
        dma.write_reg(ch2_base + CH_WRITE_ADDR, 0xB000, WriteKind::Normal);
        dma.write_reg(ch2_base + CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(ch2_base + CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        let t = dma.step(0).unwrap();
        assert_eq!(t.read_addr, 0xA000);
        assert_eq!(t.write_addr, 0xB000);
        // INTR should have bit 2 set
        assert_eq!(dma.intr & (1 << 2), 1 << 2);
    }

    // --- Live address reads ---

    #[test]
    fn live_address_reads_during_transfer() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x1000, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x2000, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 5, WriteKind::Normal);
        let ctrl = CTRL_EN
            | (2 << CTRL_DATA_SIZE_SHIFT)
            | CTRL_INCR_READ
            | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // After 2 transfers, live addresses should be updated
        dma.step(0);
        dma.step(0);
        assert_eq!(
            dma.read_reg(CH_READ_ADDR),
            0x1008,
            "live read addr after 2 word transfers"
        );
        assert_eq!(
            dma.read_reg(CH_WRITE_ADDR),
            0x2008,
            "live write addr after 2 word transfers"
        );
    }

    // --- Retrigger after completion ---

    #[test]
    fn retrigger_after_completion() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl = CTRL_EN | CTRL_INCR_READ | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // Complete first transfer
        let t1 = dma.step(0).unwrap();
        assert_eq!(t1.read_addr, 0x100);
        assert!(!dma.channels[0].busy);
        // read_addr advanced to 0x101 (byte transfer, INCR_READ)
        assert_eq!(dma.channels[0].read_addr, 0x101);

        // Clear INTR
        dma.write_reg(INTR, 1, WriteKind::Normal);

        // To retrigger from the original address, software must re-write read_addr.
        // (READ_ADDR/WRITE_ADDR are live pointers, NOT reloaded on trigger.)
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        assert!(dma.channels[0].busy);
        assert_eq!(dma.channels[0].read_addr, 0x100);

        // Second transfer starts from re-programmed address
        let t2 = dma.step(0).unwrap();
        assert_eq!(t2.read_addr, 0x100);
    }

    // --- has_active_channels ---

    // CHAIN_TO and ring wrap are not modelled; these lifecycle tests cover
    // explicit triggers and linear address advancement only.

    #[test]
    fn has_active_channels_tracks_busy() {
        let mut dma = make_dma();
        assert!(!dma.has_active_channels());

        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        assert!(dma.has_active_channels());

        dma.step(0);
        assert!(!dma.has_active_channels());
    }

    #[test]
    fn retrigger_busy_channel_does_not_leave_phantom_active_channel() {
        let mut dma = make_dma();
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        assert!(dma.has_active_channels());
        // AL1 reloads the live count while BUSY. The active bit is already set.
        dma.write_reg(CH_AL1_TRANS_COUNT_TRIG, 2, WriteKind::Normal);
        assert!(dma.has_active_channels());
        dma.step(0);
        assert!(dma.has_active_channels());
        dma.step(0);
        assert!(!dma.has_active_channels());
    }

    #[test]
    fn has_irq_enabled_default_false() {
        let dma = make_dma();
        assert!(!dma.has_irq_enabled());
    }

    #[test]
    fn has_irq_enabled_with_inte0() {
        let mut dma = make_dma();
        dma.write_reg(INTE0, 0x0001, WriteKind::Normal);
        assert!(dma.has_irq_enabled());
    }

    #[test]
    fn has_irq_enabled_with_intf1() {
        let mut dma = make_dma();
        dma.write_reg(INTF1, 0x0001, WriteKind::Normal);
        assert!(dma.has_irq_enabled());
    }

    #[test]
    fn has_irq_enabled_cleared_after_disable() {
        let mut dma = make_dma();
        dma.write_reg(INTE0, 0x0001, WriteKind::Normal);
        assert!(dma.has_irq_enabled());
        dma.write_reg(INTE0, 0x0000, WriteKind::Normal);
        assert!(!dma.has_irq_enabled());
    }

    #[test]
    fn irq_cache_tracks_all_four_registers() {
        let mut dma = make_dma();
        assert!(!dma.has_irq_enabled());

        dma.write_reg(INTE1, 0x0001, WriteKind::Normal);
        assert!(dma.has_irq_enabled(), "INTE1 should enable");

        dma.write_reg(INTE1, 0x0000, WriteKind::Normal);
        dma.write_reg(INTF0, 0x0001, WriteKind::Normal);
        assert!(dma.has_irq_enabled(), "INTF0 should enable");

        dma.write_reg(INTF0, 0x0000, WriteKind::Normal);
        dma.write_reg(INTF1, 0x0001, WriteKind::Normal);
        assert!(dma.has_irq_enabled(), "INTF1 should enable");

        dma.write_reg(INTF1, 0x0000, WriteKind::Normal);
        assert!(!dma.has_irq_enabled(), "all cleared");
    }

    #[test]
    fn irq_cache_survives_set_clr_aliases() {
        let mut dma = make_dma();
        dma.write_reg(INTE0, 0x000F, WriteKind::Set);
        assert!(dma.has_irq_enabled());

        dma.write_reg(INTE0, 0x000F, WriteKind::Clr);
        assert!(!dma.has_irq_enabled(), "CLR should update cache");

        dma.write_reg(INTE0, 0x0001, WriteKind::Xor);
        assert!(dma.has_irq_enabled(), "XOR should update cache");
    }

    // -----------------------------------------------------------------------
    // Optimization invariant: busy_mask tracks multi-channel lifecycle
    // -----------------------------------------------------------------------

    #[test]
    fn busy_mask_multi_channel_lifecycle() {
        use essiun_core::time::Tick;
        let mut dma = make_dma();
        assert_eq!(dma.next_due(Tick(0)), None, "no channels active initially");

        // Start channel 0 with 2 transfers
        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        assert!(dma.has_active_channels(), "ch0 active");

        // Start channel 1 with 1 transfer
        let ch1 = CH_STRIDE;
        dma.write_reg(ch1 + CH_READ_ADDR, 0x300, WriteKind::Normal);
        dma.write_reg(ch1 + CH_WRITE_ADDR, 0x400, WriteKind::Normal);
        dma.write_reg(ch1 + CH_TRANS_COUNT, 1, WriteKind::Normal);
        dma.write_reg(ch1 + CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        assert!(dma.has_active_channels(), "ch0 + ch1 active");

        // Step: ch0 does one transfer (lower channel wins), ch1 still waiting
        dma.step(0);
        assert!(
            dma.has_active_channels(),
            "ch0 still has 1 transfer, ch1 has 1"
        );

        // Step: ch0 completes (2nd transfer done)
        dma.step(0);
        assert!(
            dma.has_active_channels(),
            "ch0 done but ch1 still has 1 transfer"
        );

        // Step: ch1 completes
        dma.step(0);
        assert!(
            !dma.has_active_channels(),
            "all channels done, busy_mask must be 0"
        );
        assert_eq!(
            dma.next_due(Tick(0)),
            None,
            "next_due must return None when all channels complete"
        );
    }

    // -----------------------------------------------------------------------
    // peek_transfer / commit_transfer tests
    // -----------------------------------------------------------------------

    #[test]
    fn peek_does_not_modify_state() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x2000_0000, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x2000_1000, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 3, WriteKind::Normal);
        let ctrl = CTRL_EN
            | (2 << CTRL_DATA_SIZE_SHIFT)
            | CTRL_INCR_READ
            | CTRL_INCR_WRITE
            | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        // Peek should return the transfer
        let (ch_idx, transfer) = dma.peek_transfer(0).unwrap();
        assert_eq!(ch_idx, 0);
        assert_eq!(transfer.read_addr, 0x2000_0000);
        assert_eq!(transfer.write_addr, 0x2000_1000);
        assert_eq!(transfer.data_size, 4);

        // State should be unchanged after peek
        assert_eq!(dma.channels[0].read_addr, 0x2000_0000);
        assert_eq!(dma.channels[0].write_addr, 0x2000_1000);
        assert_eq!(dma.channels[0].remaining, 3);
        assert!(dma.channels[0].busy);
    }

    #[test]
    fn peek_then_commit_matches_step() {
        // Setup two identical DMA controllers
        let mut dma1 = make_dma();
        let mut dma2 = make_dma();

        for dma in [&mut dma1, &mut dma2] {
            dma.write_reg(CH_READ_ADDR, 0x2000_0000, WriteKind::Normal);
            dma.write_reg(CH_WRITE_ADDR, 0x2000_1000, WriteKind::Normal);
            dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
            let ctrl = CTRL_EN
                | (2 << CTRL_DATA_SIZE_SHIFT)
                | CTRL_INCR_READ
                | CTRL_INCR_WRITE
                | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
            dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        }

        // dma1: peek + commit
        let (ch_idx, transfer1) = dma1.peek_transfer(0).unwrap();
        dma1.commit_transfer(ch_idx);

        // dma2: step
        let transfer2 = dma2.step(0).unwrap();

        // Results should match
        assert_eq!(transfer1.read_addr, transfer2.read_addr);
        assert_eq!(transfer1.write_addr, transfer2.write_addr);
        assert_eq!(transfer1.data_size, transfer2.data_size);
        assert_eq!(dma1.channels[0].read_addr, dma2.channels[0].read_addr);
        assert_eq!(dma1.channels[0].write_addr, dma2.channels[0].write_addr);
        assert_eq!(dma1.channels[0].remaining, dma2.channels[0].remaining);
    }

    #[test]
    fn peek_returns_lowest_ready_channel() {
        let mut dma = make_dma();

        // Setup channel 0 with DREQ gating (not unpaced) - won't be ready without DREQ
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl0 = CTRL_EN | (0u32 << CTRL_TREQ_SEL_SHIFT); // DREQ 0
        dma.write_reg(CH_CTRL_TRIG, ctrl0, WriteKind::Normal);

        // Setup channel 1 as unpaced - always ready
        let ch1_base = 0x40; // channel 1 offset
        dma.write_reg(ch1_base + CH_READ_ADDR, 0x300, WriteKind::Normal);
        dma.write_reg(ch1_base + CH_WRITE_ADDR, 0x400, WriteKind::Normal);
        dma.write_reg(ch1_base + CH_TRANS_COUNT, 1, WriteKind::Normal);
        let ctrl1 = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(ch1_base + CH_CTRL_TRIG, ctrl1, WriteKind::Normal);

        // Without DREQ 0, only channel 1 is ready
        let (ch_idx, _) = dma.peek_transfer(0).unwrap();
        assert_eq!(ch_idx, 1);

        // With DREQ 0 asserted, channel 0 wins (lower index)
        let (ch_idx, _) = dma.peek_transfer(1).unwrap();
        assert_eq!(ch_idx, 0);
    }

    #[test]
    fn predicate_peek_matches_word_peek() {
        for seed in 0u64..256 {
            let mut dma = make_dma();
            for ch in 0..NUM_CHANNELS {
                let treq = ((seed.wrapping_mul(17) + ch as u64 * 11) & 63) as u32;
                let ctrl = (treq << CTRL_TREQ_SEL_SHIFT)
                    | if (seed + ch as u64).is_multiple_of(5) {
                        0
                    } else {
                        CTRL_EN
                    };
                let base = ch as u32 * CH_STRIDE;
                dma.write_reg(
                    base + CH_READ_ADDR,
                    seed as u32 + ch as u32,
                    WriteKind::Normal,
                );
                dma.write_reg(base + CH_TRANS_COUNT, 1, WriteKind::Normal);
                dma.write_reg(base + CH_CTRL_TRIG, ctrl, WriteKind::Normal);
            }
            for word in [0, u64::MAX, seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)] {
                assert_eq!(
                    dma.peek_transfer(word),
                    dma.peek_transfer_with(|treq| word & (1u64 << treq) != 0),
                    "seed={seed}, word={word:#x}"
                );
            }
        }
    }
}
