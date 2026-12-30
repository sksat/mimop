//! RP2040 §2.5 and RP2350 §12.6 DMA register bank and functional transfer engine.
mod effects;
mod security;
pub mod trace;
use crate::write_kind::WriteKind;
use mimop::board_io::InputError;
use mimop::fault::DmaBusErrorKind;
use mimop::time::Tick;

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
// RP2350 §12.6.10. RP2040 uses these offsets for timers and the sniffer.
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
///   RP2040 reuses those byte offsets for TIMER/SNIFF.
/// - `n_channels_offset`: RP2040 reports N_CHANNELS at 0x448, RP2350 at 0x468.
/// - `abort_offset`: CHAN_ABORT is at 0x444 / 0x464 respectively.
///
/// In this codebase the const-generic channel count `N` uniquely identifies
/// the SoC (12 = RP2040, 16 = RP2350), so [`reg_map`] keys the full offset map
/// on `N`. If a future SoC ever reuses `N == 16` with a
/// different layout, promote `reg_map` to take an explicit map argument.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct DmaRegMap {
    /// True when DMA_IRQ_2/3 (INTE2..INTS3) exist as IRQ registers.
    has_irq23: bool,
    reverse_bits: u32,
    /// Byte offset of the read-only N_CHANNELS register.
    n_channels_offset: u32,
    abort_offset: u32,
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
    reverse_bits: 0,
    n_channels_offset: 0x448,
    abort_offset: 0x444,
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
    reverse_bits: 0xa0,
    n_channels_offset: 0x468,
    abort_offset: 0x464,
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
const CTRL_WRITE_ERROR: u32 = 1 << 29;
const CTRL_READ_ERROR: u32 = 1 << 30;
const CTRL_AHB_ERROR: u32 = 1 << 31;

impl<const N: usize> mimop::state::RestoreState for DmaControllerN<N> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "DmaControllerN<const N: usize> state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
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

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct DecodedCtrl {
    en: bool,
    data_size: u32,
    incr_read: bool,
    incr_write: bool,
    treq_sel: u8,
    irq_quiet: bool,
    chain_to: u8,
    read_step: AddressStep,
    write_step: AddressStep,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct AddressStep {
    delta: u32,
    mask: u32,
}

impl AddressStep {
    fn advance(self, addr: u32) -> u32 {
        (addr & !self.mask) | (addr.wrapping_add(self.delta) & self.mask)
    }
}

// ---------------------------------------------------------------------------
// DMA Channel
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DmaChannel {
    /// Read address register (live pointer, advances during transfer).
    read_addr: u32,
    /// Write address register (live pointer, advances during transfer).
    write_addr: u32,
    /// Reload value for transfer count.
    trans_count_reload: u32,
    mode: u8,
    credit: u8,
    /// Control register bits.
    ctrl: u32,
    /// Sticky bus error flags, cleared by writing one to their CTRL bits.
    error_bits: u32,
    // Cache: write_ctrl decodes the saved CTRL register.
    #[serde(skip)]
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
            mode: 0,
            credit: 0,
            ctrl: 0,
            error_bits: 0,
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

    fn transfer(&self) -> DmaTransfer {
        DmaTransfer {
            read_addr: self.read_addr,
            write_addr: self.write_addr,
            data_size: self.data_size(),
            incr_read: self.incr_read(),
            incr_write: self.incr_write(),
        }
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
        self.mode = ((self.trans_count_reload & !count_mask) >> 28) as u8;
        self.credit = 0;
        self.remaining = count;
        self.busy = true;
        count == 0
    }

    /// Read the CTRL register value (with BUSY reflected).
    fn read_ctrl(&self, map: DmaRegMap) -> u32 {
        let mut val = self.ctrl | self.error_bits;
        if self.error_bits != 0 {
            val |= CTRL_AHB_ERROR;
        }
        if self.busy {
            val |= map.busy_bit;
        }
        val
    }

    /// Write CTRL register bits (without trigger).
    fn write_ctrl(&mut self, value: u32, map: DmaRegMap) {
        self.error_bits &= !(value & (CTRL_READ_ERROR | CTRL_WRITE_ERROR));
        self.ctrl = value & map.ctrl_writable;
        let size = match (self.ctrl & CTRL_DATA_SIZE_MASK) >> CTRL_DATA_SIZE_SHIFT {
            0 => 1,
            1 => 2,
            _ => 4,
        };
        // RP2040 §2.5.2, RP2350 §12.6.2.1. RING_SEL wraps one pointer.
        // RP2350 also permits reverse and double stride.
        let ring = self.ctrl >> (map.chain_shift - 5);
        let step = |inc, rev, write| {
            let delta = match (
                self.ctrl & inc != 0,
                self.ctrl & map.reverse_bits & rev != 0,
            ) {
                (true, false) => size,
                (true, true) => u32::wrapping_neg(size),
                (false, true) => 2 * size,
                _ => 0,
            };
            let mask = if ring & 15 != 0 && (ring & 16 != 0) == write {
                (1 << (ring & 15)) - 1
            } else {
                u32::MAX
            };
            AddressStep { delta, mask }
        };
        self.decoded = DecodedCtrl {
            en: self.ctrl & CTRL_EN != 0,
            data_size: size,
            read_step: step(CTRL_INCR_READ, 32, false),
            write_step: step(map.incr_write_bit, 128, true),
            incr_read: self.ctrl & CTRL_INCR_READ != 0,
            incr_write: self.ctrl & map.incr_write_bit != 0,
            treq_sel: ((self.ctrl >> map.treq_shift) & 0x3f) as u8,
            irq_quiet: self.ctrl & map.irq_quiet_bit != 0,
            chain_to: ((self.ctrl >> map.chain_shift) & 0xf) as u8,
        };
    }

    /// Keep RP2350 MODE readable and preserve the live COUNT after a bus-error halt.
    fn read_trans_count(&self, count_mask: u32) -> u32 {
        (if self.busy {
            u32::from(self.mode) << 28
        } else {
            self.trans_count_reload & !count_mask
        }) | self.remaining
    }
}

// ---------------------------------------------------------------------------
// DMA Controller
// ---------------------------------------------------------------------------

/// Pending DMA settle phases that can change future channel behaviour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DmaSettleState {
    pub busy_mask: u32,
    pub zero_new: u32,
    pub zero_ready: u32,
    pub abort_new: u32,
    pub abort_ready: u32,
    pub abort_retiring: u32,
    pub abort_retrigger: u32,
    pub retrigger_completion: u32,
    pub settle_pending: u32,
}

/// DMA controller with `N` channels.
///
/// Parameterised over the channel count so the same
/// implementation backs both RP2040 (12 channels, public alias
/// [`DmaController`]) and RP2350 (16 channels — wired separately). All
/// per-channel state is held inline in `[DmaChannel; N]`; the global
/// interrupt registers remain u32 since both 12-bit and 16-bit
/// channel-bitmaps fit there.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DmaControllerN<const N: usize> {
    #[serde(with = "mimop::state::array")]
    channels: [DmaChannel; N],
    /// Busy channels; channel number is the bit index.
    busy_mask: u32,
    /// Zero-count sequences wait through the trigger tick before completion.
    zero_new: u32,
    zero_ready: u32,
    /// Abort remains visible until the following DMA settle point.
    abort_new: u32,
    abort_ready: u32,
    /// Union of the four settle masks, maintained at each mutation point.
    // Cache: union of the four settle masks.
    #[serde(skip)]
    settle_pending: u32,
    last_writer: Option<u8>,
    e5: bool,
    e8: bool,
    abort_retrigger: u32,
    abort_retiring: u32,
    retrigger_completion: u32,
    /// Raw interrupt status (W1C). Bit n = channel n completion or bus error.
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
    // Cache: derived from interrupt enable and force registers.
    #[serde(skip)]
    irq_any_enabled: bool,
    effects: effects::Effects,
    #[serde(skip)]
    irq_visible: [u32; 4],
    #[serde(skip)]
    irq_enabled: [u32; 4],
    protection: security::Protection<N>,
}

/// Public type alias for the RP2040 DMA controller (12 channels). All
/// existing call sites continue to compile unchanged; the underlying
/// generic [`DmaControllerN`] is `pub` so a future RP2350 wiring can
/// instantiate `DmaControllerN<16>` from the same module.
pub type DmaController = DmaControllerN<NUM_CHANNELS>;

impl DmaController {
    /// §2.5.3. An enabled, unpaced word channel can continue alone.
    #[inline]
    pub fn uncontested_word(&self, waiting: u32) -> Option<(usize, u32, u32)> {
        let mask = self.busy_mask & !waiting;
        if !mask.is_power_of_two() {
            return None;
        }
        let i = mask.trailing_zeros() as usize;
        let ch = &self.channels[i];
        let ready = CTRL_EN | (u32::from(TREQ_UNPACED) << reg_map::<NUM_CHANNELS>().treq_shift);
        (ch.ctrl & ready == ready && ch.data_size() == 4).then_some((
            i,
            ch.read_addr,
            ch.write_addr,
        ))
    }

    /// §2.5.2–3. In a sleeping window the only new work is a trigger
    /// or chain. Retire the old transfer before applying a register write.
    #[inline]
    pub fn retire_sleeping(&mut self, i: usize, mut value: u32) -> u32 {
        let complete = if self.can_inline() {
            let ch = &mut self.channels[i];
            ch.read_addr = ch.read_addr.wrapping_add(ch.decoded.read_step.delta);
            ch.write_addr = ch.write_addr.wrapping_add(ch.decoded.write_step.delta);
            ch.remaining -= 1;
            self.last_writer = Some(i as u8);
            ch.remaining == 0
        } else {
            value = self.process_data(i, value);
            self.advance_extended(i)
        };
        if complete {
            let target = self.end_sequence(i);
            if target != i && target < NUM_CHANNELS {
                self.start_sleeping(target);
            }
        }
        value
    }

    // §2.5.2. No abort can enter a sleeping window. A chain may
    // already have started this channel in the same data phase.
    fn start_sleeping(&mut self, i: usize) {
        let ch = &mut self.channels[i];
        if !ch.enabled() || ch.busy {
            return;
        }
        if ch.trigger(u32::MAX) {
            self.zero_new |= 1 << i;
            self.settle_pending |= 1 << i;
        } else {
            self.busy_mask |= 1 << i;
        }
    }

    /// RP2040 §2.5.6.2. Only CTRL can change a waiting channel's DREQ.
    /// A trigger on a busy channel leaves it waiting. Preserve the normal
    /// bus path for CTRL changes, null triggers and atomic channel writes.
    #[inline]
    pub fn write_sleeping(&mut self, addr: u32, value: u32, waiting: &mut u32, tick: Tick) {
        debug_assert!((self.abort_new | self.abort_ready | self.abort_retiring) == 0);
        let offset = addr.wrapping_sub(0x5000_0000);
        if offset < NUM_CHANNELS as u32 * CH_STRIDE {
            let i = (offset / CH_STRIDE) as usize;
            let ch = &mut self.channels[i];
            match offset % CH_STRIDE {
                CH_READ_ADDR | CH_AL1_READ_ADDR | CH_AL2_READ_ADDR => ch.read_addr = value,
                CH_WRITE_ADDR | CH_AL1_WRITE_ADDR | CH_AL3_WRITE_ADDR => ch.write_addr = value,
                CH_TRANS_COUNT | CH_AL2_TRANS_COUNT | CH_AL3_TRANS_COUNT => {
                    ch.trans_count_reload = value
                }
                CH_AL1_CTRL | CH_AL2_CTRL | CH_AL3_CTRL
                    if value == ch.ctrl && ch.decoded.data_size != 0 => {}
                CH_AL1_TRANS_COUNT_TRIG if value != 0 => {
                    ch.trans_count_reload = value;
                    self.start_sleeping(i);
                }
                CH_AL2_WRITE_ADDR_TRIG if value != 0 => {
                    ch.write_addr = value;
                    self.start_sleeping(i);
                }
                CH_AL3_READ_ADDR_TRIG if value != 0 => {
                    ch.read_addr = value;
                    self.start_sleeping(i);
                }
                _ => {
                    *waiting &= !(1 << i);
                    self.write_reg_at(offset, value, WriteKind::Normal, tick);
                }
            }
        } else {
            let (kind, reg) = WriteKind::from_apb_address(addr);
            let offset = reg.wrapping_sub(0x5000_0000);
            if offset == 0x438 {
                self.effects.write(24, value, kind, tick);
            } else {
                *waiting &= !(1 << (offset / CH_STRIDE));
                self.write_reg_at(offset, value, kind, tick);
            }
        }
    }
}

impl<const N: usize> Default for DmaControllerN<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> DmaControllerN<N> {
    /// Apply a bus error at an input boundary, without entering completion or abort sequencing.
    /// RP2040 §2.5 / RP2350 §12.6: the channel IRQ flag rises even with IRQ_QUIET.
    /// Address registers retain their current live pointers; silicon may report a lagging address.
    pub fn inject_bus_error(
        &mut self,
        channel: u8,
        kind: DmaBusErrorKind,
    ) -> Result<(), InputError> {
        let index = usize::from(channel);
        if index >= N {
            return Err(InputError::InvalidArgument(format!(
                "channel {channel} is out of range"
            )));
        }
        if !self.channels[index].busy {
            return Err(InputError::InvalidArgument(format!(
                "channel {channel} is idle"
            )));
        }
        let bit = 1u32 << index;
        self.channels[index].error_bits |= match kind {
            DmaBusErrorKind::Read => CTRL_READ_ERROR,
            DmaBusErrorKind::Write => CTRL_WRITE_ERROR,
        };
        self.channels[index].busy = false;
        self.busy_mask &= !bit;
        self.zero_new &= !bit;
        self.zero_ready &= !bit;
        self.abort_new &= !bit;
        self.abort_ready &= !bit;
        self.abort_retrigger &= !bit;
        self.abort_retiring &= !bit;
        self.retrigger_completion &= !bit;
        self.settle_pending = self.zero_new | self.zero_ready | self.abort_new | self.abort_ready;
        self.intr |= bit;
        Ok(())
    }
    /// Validate channel bitmaps before the scheduler indexes the channel array.
    pub fn valid_saved_state(&self) -> bool {
        let mask = if N >= 32 {
            u32::MAX
        } else {
            u32::MAX >> (32 - N)
        };
        let bitmaps = [
            self.busy_mask,
            self.zero_new,
            self.zero_ready,
            self.abort_new,
            self.abort_ready,
            self.abort_retrigger,
            self.abort_retiring,
            self.retrigger_completion,
            self.intr,
            self.inte0,
            self.intf0,
            self.inte1,
            self.intf1,
            self.inte2,
            self.intf2,
            self.inte3,
            self.intf3,
        ];
        self.valid_effects()
            && bitmaps.iter().all(|bits| bits & !mask == 0)
            && self.last_writer.is_none_or(|index| usize::from(index) < N)
            && self.channels.iter().enumerate().all(|(index, channel)| {
                channel.error_bits & !(CTRL_READ_ERROR | CTRL_WRITE_ERROR) == 0
                    && (self.busy_mask & (1 << index) == 0
                        || (channel.busy && channel.remaining > 0))
            })
    }

    /// Rebuild interrupt and settle caches after restoring channel state.
    pub fn restore_caches(&mut self) {
        let map = reg_map::<N>();
        for channel in &mut self.channels {
            channel.write_ctrl(channel.ctrl, map);
        }
        for i in 0..N {
            self.classify(i);
        }
        self.settle_pending = self.zero_new | self.zero_ready | self.abort_new | self.abort_ready;
        self.refresh_security();
        self.refresh_irq_cache();
    }

    pub fn new() -> Self {
        Self {
            channels: std::array::from_fn(|_| DmaChannel::new()),
            busy_mask: 0,
            zero_new: 0,
            zero_ready: 0,
            abort_new: 0,
            abort_ready: 0,
            settle_pending: 0,
            last_writer: None,
            e5: false,
            e8: false,
            abort_retrigger: 0,
            abort_retiring: 0,
            retrigger_completion: 0,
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
            effects: Default::default(),
            irq_visible: [0xffff; 4],
            irq_enabled: [0; 4],
            protection: Default::default(),
        }
    }

    /// Resolve RP2350 DMA errata once when the SoC is constructed.
    pub fn with_errata(mut self, e5: bool, e8: bool) -> Self {
        self.e5 = e5;
        self.e8 = e8;
        self
    }

    /// Returns `Some(current_tick)` while transfers or settle work are pending.
    /// The caller provides `current_tick` because DMA doesn't track its own tick.
    pub fn next_due(&self, current_tick: Tick) -> Option<Tick> {
        if self.has_active_channels() {
            Some(current_tick)
        } else {
            None
        }
    }

    /// Check if DMA needs to be stepped at the given tick.
    /// Returns true while transfers or settle work are pending.
    #[inline]
    pub fn has_active_channels(&self) -> bool {
        self.busy_mask | self.settle_pending != 0
    }

    /// The most recent channel whose real bus write completed.
    pub fn last_writer(&self) -> Option<u8> {
        self.last_writer
    }

    /// Hidden state whose settle timing can affect later DMA transfers.
    pub fn settle_state(&self) -> DmaSettleState {
        DmaSettleState {
            busy_mask: self.busy_mask,
            zero_new: self.zero_new,
            zero_ready: self.zero_ready,
            abort_new: self.abort_new,
            abort_ready: self.abort_ready,
            abort_retiring: self.abort_retiring,
            abort_retrigger: self.abort_retrigger,
            retrigger_completion: self.retrigger_completion,
            settle_pending: self.settle_pending,
        }
    }

    /// A completion that can change scheduling or IRQ state leaves an inline window.
    pub fn completion_escapes_inline(&self, ch_idx: usize) -> bool {
        let ch = &self.channels[ch_idx];
        if ch.remaining != 1 {
            return false;
        }
        let target = usize::from(ch.decoded.chain_to);
        (target != ch_idx && target < N) || self.completion_would_raise_irq(ch_idx)
    }

    fn final_transfer_escapes(&self, ch_idx: usize) -> bool {
        let target = usize::from(self.channels[ch_idx].decoded.chain_to);
        if target != ch_idx && target < N {
            return true;
        }
        if self.channels[ch_idx].irq_quiet() {
            return false;
        }
        let enabled = self.inte0 | self.inte1 | self.inte2 | self.inte3;
        self.ints0() | self.ints1() | self.ints2() | self.ints3() | (enabled & (1 << ch_idx)) != 0
    }

    /// A fixed destination can rule out run-ahead even while the source advances.
    pub fn busy_writes_to_fixed_addr(&self, index: usize, addr: u32) -> bool {
        let ch = &self.channels[index];
        self.busy_mask & (1 << index) != 0 && !ch.incr_write() && ch.write_addr == addr
    }

    /// Channel index, current transfer, remaining count and eventual completion escape for
    /// each busy channel, including those whose DREQ may rise during a window.
    /// Pending settle work must be excluded separately.
    pub fn busy_transfers(&self) -> impl Iterator<Item = (usize, DmaTransfer, u32, bool)> + '_ {
        let mut mask = self.busy_mask;
        std::iter::from_fn(move || {
            if mask == 0 {
                return None;
            }
            let index = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let ch = &self.channels[index];
            Some((
                index,
                ch.transfer(),
                ch.remaining,
                self.final_transfer_escapes(index),
            ))
        })
    }

    fn start_channel(&mut self, ch_idx: usize) {
        let bit = 1u32 << ch_idx;
        let ch = &mut self.channels[ch_idx];
        if !ch.enabled() {
            return;
        }
        // RP2040 §2.5.2. Outside an abort, the live count is the
        // entire reload word. Zero-length starts still need settle.
        if N == NUM_CHANNELS
            && (self.abort_new | self.abort_ready | self.abort_retiring) == 0
            && ch.trans_count_reload != 0
        {
            if !ch.busy {
                ch.trigger(u32::MAX);
                if self.effects.pwm & (1 << ch_idx) != 0 {
                    self.classify(ch_idx);
                }
                self.busy_mask |= bit;
            }
            return;
        }
        // Only the final abort cycle accepts a trigger; the count stays zero.
        if self.e5 && (self.abort_ready | self.abort_retiring) & bit != 0 {
            self.abort_retrigger |= bit;
            return;
        }
        if ch.busy || self.abort_new & bit != 0 || self.abort_ready & bit != 0 {
            return;
        }
        // RP2350 §12.6.2.2. MODE takes effect on trigger. On RP2040
        // the whole reload is a count and never changes arbitration.
        let mode = ch.mode;
        let zero = ch.trigger(reg_map::<N>().count_mask);
        if ch.mode != mode || self.effects.pwm & (1 << ch_idx) != 0 {
            self.classify(ch_idx);
        }
        if zero {
            self.zero_new |= bit;
            self.settle_pending |= bit;
        } else {
            self.busy_mask |= bit;
        }
    }

    // Sequence completion (IRQ, CHAIN_TO) happens once per sequence; keeping it
    // out of line lets the per-transfer `commit_transfer` inline into the SoC
    // DMA fast paths. Measured with the icount gate: without the split,
    // rp2350/dma_memcpy_loop costs ~14 more host Ir per tick because LLVM
    // stops inlining `commit_transfer`. This is a codegen-sensitive hint.
    #[cold]
    #[inline(never)]
    fn finish_channel(&mut self, ch_idx: usize, chain_allowed: bool) {
        let ch = &self.channels[ch_idx];
        let repeat = ch.mode == 1 && ch.trans_count_reload & 0xfff_ffff != 0;
        let target = self.end_sequence(ch_idx);
        if chain_allowed
            && target != ch_idx
            && target < N
            && (N != 16 || self.level(ch_idx) >= self.level(target))
        {
            self.start_channel(target);
        }
        if repeat {
            self.start_channel(ch_idx);
        }
    }

    fn end_sequence(&mut self, ch_idx: usize) -> usize {
        let bit = 1u32 << ch_idx;
        let ch = &mut self.channels[ch_idx];
        ch.busy = false;
        self.busy_mask &= !bit;
        if !ch.irq_quiet() {
            self.intr |= bit;
        }
        usize::from(ch.decoded.chain_to)
    }

    /// Called after the DMA bus slot on every active tick. Channel order is
    /// fixed from low to high, including simultaneous zero-length completions.
    pub fn settle(&mut self) {
        if self.settle_pending == 0 {
            return;
        }
        self.settle_pending_work();
    }

    fn settle_pending_work(&mut self) {
        // An idle channel has no in-flight work to drain.
        let mut idle_aborts = 0;
        let mut pending = self.abort_new;
        while pending != 0 {
            let ch_idx = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if !self.channels[ch_idx].busy {
                self.channels[ch_idx].credit = 0;
                self.classify(ch_idx);
                idle_aborts |= 1 << ch_idx;
            }
        }
        self.abort_new &= !idle_aborts;
        let mut aborts = self.abort_ready;
        self.abort_ready = 0;
        self.abort_retiring = aborts;
        let mut chains = 0u32;
        while aborts != 0 {
            let ch_idx = aborts.trailing_zeros() as usize;
            let bit = 1u32 << ch_idx;
            aborts &= !bit;
            self.channels[ch_idx].busy = false;
            self.channels[ch_idx].remaining = 0;
            self.channels[ch_idx].credit = 0;
            self.classify(ch_idx);
            self.busy_mask &= !bit;
            self.zero_new &= !bit;
            self.zero_ready &= !bit;
            self.retrigger_completion &= !bit;
            if self.e5 && self.last_writer == Some(ch_idx as u8) {
                let target = usize::from(self.channels[ch_idx].decoded.chain_to);
                if target != ch_idx
                    && target < N
                    && (N != 16 || self.level(ch_idx) >= self.level(target))
                {
                    chains |= 1 << target;
                }
            }
        }
        // Retirement is ordered by channel index. Collected chains arrive in
        // the same final abort cycle, even when their target just retired.
        while chains != 0 {
            let target = chains.trailing_zeros() as usize;
            chains &= chains - 1;
            self.start_channel(target);
        }
        let mut zeros = self.zero_ready;
        self.zero_ready = 0;
        while zeros != 0 {
            let ch_idx = zeros.trailing_zeros() as usize;
            let bit = 1u32 << ch_idx;
            zeros &= !bit;
            if self.channels[ch_idx].busy {
                let retrigger = self.retrigger_completion & bit != 0;
                self.retrigger_completion &= !bit;
                // E5's abort re-trigger completion chains independently of E8.
                self.finish_channel(
                    ch_idx,
                    retrigger || !self.e8 || self.last_writer == Some(ch_idx as u8),
                );
            }
        }
        let mut retriggers = self.abort_retrigger & self.abort_retiring;
        self.abort_retrigger &= !self.abort_retiring;
        while retriggers != 0 {
            let ch_idx = retriggers.trailing_zeros() as usize;
            let bit = 1 << ch_idx;
            retriggers &= !bit;
            self.channels[ch_idx].busy = true;
            self.channels[ch_idx].remaining = 0;
            self.zero_new |= bit;
            self.retrigger_completion |= bit;
        }
        self.abort_retiring = 0;
        self.abort_ready |= self.abort_new;
        self.abort_new = 0;
        self.zero_ready |= self.zero_new;
        self.zero_new = 0;
        self.settle_pending = self.zero_new | self.zero_ready | self.abort_new | self.abort_ready;
    }

    /// Pending settle work may assert IRQ or start another channel.
    pub fn has_pending_settle(&self) -> bool {
        self.settle_pending != 0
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
        dreq_asserted: impl FnMut(u8) -> bool,
    ) -> Option<(usize, DmaTransfer)> {
        if !self.can_inline() {
            let mut asserted = dreq_asserted;
            return self.select_with_level(|n, _| asserted(n));
        }
        self.peek_inline(dreq_asserted)
    }
    /// Caller has admitted a simple DMA window.
    #[inline]
    pub fn peek_inline(
        &self,
        mut dreq_asserted: impl FnMut(u8) -> bool,
    ) -> Option<(usize, DmaTransfer)> {
        let mask = self.busy_mask;
        if mask == 0 {
            return None;
        }
        let i = mask.trailing_zeros() as usize;
        if mask & (mask - 1) == 0 {
            let ch = &self.channels[i];
            return (ch.enabled()
                && (ch.treq_sel() == TREQ_UNPACED || dreq_asserted(ch.treq_sel())))
            .then(|| (i, ch.transfer()));
        }
        // All contenders admitted here have ordinary priority.
        let start = self.last_writer.map_or(0, |i| u32::from(i) + 1);
        let mut rotated = mask.rotate_right(start);
        while rotated != 0 {
            let i = ((rotated.trailing_zeros() + start) & 31) as usize;
            let ch = &self.channels[i];
            if ch.enabled() && (ch.treq_sel() == TREQ_UNPACED || dreq_asserted(ch.treq_sel())) {
                return Some((i, ch.transfer()));
            }
            rotated &= rotated - 1;
        }
        None
    }

    /// Apply state changes for a previously peeked transfer.
    /// Increments addresses, decrements remaining, handles completion/IRQ.
    #[inline]
    pub fn commit_transfer(&mut self, ch_idx: usize) {
        if self.can_inline() {
            self.commit_inline(ch_idx)
        } else {
            self.extended_commit(ch_idx)
        }
    }
    /// Commit one slot in an admitted simple DMA window.
    #[inline]
    pub fn commit_inline(&mut self, ch_idx: usize) {
        let ch = &mut self.channels[ch_idx];
        ch.read_addr = ch.read_addr.wrapping_add(ch.decoded.read_step.delta);
        ch.write_addr = ch.write_addr.wrapping_add(ch.decoded.write_step.delta);
        ch.remaining -= 1;
        self.last_writer = Some(ch_idx as u8);

        if ch.remaining == 0 {
            self.finish_channel(ch_idx, true);
        }
    }

    #[inline]
    pub fn remaining(&self, ch: usize) -> u32 {
        self.channels[ch].remaining
    }

    /// A contiguous SRAM copy can retire its final write before re-arbitration.
    #[inline]
    pub fn commit_copy(&mut self, i: usize, n: u32) {
        let ch = &mut self.channels[i];
        debug_assert!(ch.incr_read() && ch.incr_write() && n <= ch.remaining);
        let bytes = n * ch.data_size();
        ch.read_addr = ch.read_addr.wrapping_add(bytes);
        ch.write_addr = ch.write_addr.wrapping_add(bytes);
        ch.remaining -= n;
        self.last_writer = Some(i as u8);
        if ch.remaining == 0 {
            self.finish_channel(i, true);
        }
    }

    /// Commit consecutive slots with stable arbitration, excluding completion.
    #[inline]
    pub fn commit_transfers(&mut self, ch_idx: usize, k: u32) {
        let ch = &mut self.channels[ch_idx];
        debug_assert!(ch.busy && ch.enabled());
        debug_assert!(k > 0 && k < ch.remaining);
        ch.read_addr = ch
            .read_addr
            .wrapping_add(k.wrapping_mul(ch.decoded.read_step.delta));
        ch.write_addr = ch
            .write_addr
            .wrapping_add(k.wrapping_mul(ch.decoded.write_step.delta));
        ch.remaining -= k;
        self.last_writer = Some(ch_idx as u8);
    }

    /// Execute one DMA step: transfer at most one unit from the highest-priority
    /// ready channel.
    ///
    /// `dreq_state`: bitmask where bit N indicates DREQ N is asserted.
    ///
    /// Returns `Some(DmaTransfer)` describing the transfer that should be
    /// performed by the caller. Returns None if no channel is ready.
    pub fn step(&mut self, dreq_state: u64) -> Option<DmaTransfer> {
        let transfer = self.peek_transfer(dreq_state).map(|(ch_idx, transfer)| {
            self.commit_transfer(ch_idx);
            transfer
        });
        self.settle();
        transfer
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
        ((pending | self.intf0) & self.enabled_irq(0, self.inte0))
            | ((pending | self.intf1) & self.enabled_irq(1, self.inte1))
            | ((pending | self.intf2) & self.enabled_irq(2, self.inte2))
            | ((pending | self.intf3) & self.enabled_irq(3, self.inte3))
            != 0
    }

    /// Recompute the irq_any_enabled cache. Call after inte/intf writes.
    #[inline]
    fn refresh_irq_cache(&mut self) {
        if N == 16 {
            let enabled = [self.inte0, self.inte1, self.inte2, self.inte3];
            self.irq_enabled = std::array::from_fn(|i| enabled[i] & self.irq_visible[i]);
        }
        self.irq_any_enabled = self.inte0 != 0
            || self.intf0 != 0
            || self.inte1 != 0
            || self.intf1 != 0
            || self.inte2 != 0
            || self.intf2 != 0
            || self.inte3 != 0
            || self.intf3 != 0;
    }

    fn irq_mask(&self, i: usize) -> u32 {
        if N == 16 { self.irq_visible[i] } else { 0xffff }
    }
    #[inline]
    fn enabled_irq(&self, i: usize, mask: u32) -> u32 {
        if N == 16 { self.irq_enabled[i] } else { mask }
    }
    /// Compute INTS0 = (INTR | INTF0) & INTE0.
    pub fn ints0(&self) -> u32 {
        (self.intr | self.intf0) & self.enabled_irq(0, self.inte0)
    }

    /// Compute INTS1 = (INTR | INTF1) & INTE1.
    pub fn ints1(&self) -> u32 {
        (self.intr | self.intf1) & self.enabled_irq(1, self.inte1)
    }

    /// Compute INTS2 = (INTR | INTF2) & INTE2 (RP2350 IRQ 2).
    pub fn ints2(&self) -> u32 {
        (self.intr | self.intf2) & self.enabled_irq(2, self.inte2)
    }

    /// Compute INTS3 = (INTR | INTF3) & INTE3 (RP2350 IRQ 3).
    pub fn ints3(&self) -> u32 {
        (self.intr | self.intf3) & self.enabled_irq(3, self.inte3)
    }

    /// Raw INTR (W1C, per-channel completion or bus-error flags). Useful for snapshot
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
    /// Built for debug / test code (e.g. RP2350 `SnapshotRecorder`)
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
        if N == 16 && (0x480..=0x540).contains(&offset) {
            return self.read_security(offset);
        }
        // Per-channel registers: `N` channels of `CH_STRIDE` each
        // (RP2040: 12 ch → 0x000..0x300; RP2350: 16 ch → 0x000..0x400).
        if offset < (N as u32) * CH_STRIDE {
            let ch_idx = (offset / CH_STRIDE) as usize;
            let ch_offset = offset % CH_STRIDE;
            return self.read_ch_reg(ch_idx, ch_offset);
        }

        let map = reg_map::<N>();
        // RP2040 §2.5.1.2 and RP2350 §12.6.2.2 expose the reload separately.
        if offset >= 0x800 && offset < 0x800 + N as u32 * CH_STRIDE && offset % CH_STRIDE == 4 {
            return self.channels[((offset - 0x800) / CH_STRIDE) as usize].trans_count_reload;
        }
        if let Some(v) = self
            .effects
            .read(offset.wrapping_sub(map.abort_offset - 0x24))
        {
            return v;
        }
        if (0x800..0x800 + N as u32 * CH_STRIDE).contains(&offset)
            && offset.is_multiple_of(CH_STRIDE)
        {
            return self.channels[((offset - 0x800) / CH_STRIDE) as usize]
                .credit
                .into();
        }
        match offset {
            INTR => self.intr & 0xFFFF,
            INTE0 => self.inte0 & 0xFFFF,
            INTF0 => self.intf0 & self.irq_mask(0),
            INTS0 => self.ints0() & 0xFFFF,
            INTE1 => self.inte1 & 0xFFFF,
            INTF1 => self.intf1 & self.irq_mask(1),
            INTS1 => self.ints1() & 0xFFFF,
            INTE2 if map.has_irq23 => self.inte2 & 0xFFFF,
            INTF2 if map.has_irq23 => self.intf2 & self.irq_mask(2),
            INTS2 if map.has_irq23 => self.ints2() & 0xFFFF,
            INTE3 if map.has_irq23 => self.inte3 & 0xFFFF,
            INTF3 if map.has_irq23 => self.intf3 & self.irq_mask(3),
            INTS3 if map.has_irq23 => self.ints3() & 0xFFFF,
            // N_CHANNELS lives at a SoC-specific offset (RP2040 0x448,
            // RP2350 0x468); match it by value rather than a const arm.
            _ if offset == map.n_channels_offset => N as u32,
            _ if offset == map.abort_offset => self.abort_new | self.abort_ready,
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
        self.write_reg_at(offset, value, write_kind, Tick(0))
    }
    /// Timestamp timer programming so inactive periods retain divider phase.
    pub fn write_reg_at(&mut self, offset: u32, value: u32, write_kind: WriteKind, tick: Tick) {
        if offset < (N as u32) * CH_STRIDE {
            let ch_idx = (offset / CH_STRIDE) as usize;
            let ch_offset = offset % CH_STRIDE;
            if N == 16 {
                self.protection.0.channels[ch_idx] |= 4;
            }
            // §2.5.6.2. Repeated configuration words need no decode.
            // CTRL_TRIG and error acknowledgements still have side effects.
            if matches!(ch_offset, CH_AL1_CTRL | CH_AL2_CTRL | CH_AL3_CTRL)
                && write_kind == WriteKind::Normal
                && value == self.channels[ch_idx].ctrl
                && self.channels[ch_idx].decoded.data_size != 0
            {
                return;
            }
            self.write_ch_reg(ch_idx, ch_offset, value, write_kind);
            // RP2040 §2.5.2. Address writes in a control block leave CTRL intact.
            if matches!(
                ch_offset,
                CH_CTRL_TRIG | CH_AL1_CTRL | CH_AL2_CTRL | CH_AL3_CTRL
            ) {
                self.classify(ch_idx);
            }
            return;
        }

        let map = reg_map::<N>();
        if N == 16 && (0x480..=0x540).contains(&offset) {
            self.write_security(offset, value, write_kind);
            return;
        }
        let value = if N == 16 && (0x404..=0x43c).contains(&offset) && offset & 15 >= 8 {
            value & self.irq_visible[((offset - 0x400) / 16) as usize]
        } else {
            value
        };
        if self.effects.write(
            offset.wrapping_sub(map.abort_offset - 0x24),
            value,
            write_kind,
            tick,
        ) {
            return;
        }
        if (0x800..0x800 + N as u32 * CH_STRIDE).contains(&offset)
            && offset.is_multiple_of(CH_STRIDE)
        {
            let i = ((offset - 0x800) / CH_STRIDE) as usize;
            self.channels[i].credit = 0;
            self.classify(i);
            return;
        }
        if offset == map.abort_offset - 0x14 {
            for i in 0..N {
                if value & (1 << i) != 0 {
                    self.start_channel(i);
                }
            }
            return;
        }
        if offset == map.abort_offset {
            let bits = value & ((1u32 << N) - 1);
            self.abort_new |= bits;
            self.settle_pending |= bits;
            // busy_mask is the set of channels still issuing transfers; an
            // aborting channel stays BUSY (ch.busy) until it retires but must
            // not be offered to the transfer scan, which stays a single load.
            self.busy_mask &= !bits;
            return;
        }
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
                if (effective ^ ch.ctrl) & (63 << map.treq_shift) != 0 {
                    ch.credit = 0;
                }
                ch.write_ctrl(
                    (effective & !(CTRL_READ_ERROR | CTRL_WRITE_ERROR))
                        | (value & (CTRL_READ_ERROR | CTRL_WRITE_ERROR)),
                    map,
                );
            }
            // --- CTRL + TRIGGER ---
            CH_CTRL_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let quiet = ch.irq_quiet();
                let effective = apply_write(ch.read_ctrl(map), value, write_kind);
                if (effective ^ ch.ctrl) & (63 << map.treq_shift) != 0 {
                    ch.credit = 0;
                }
                ch.write_ctrl(
                    (effective & !(CTRL_READ_ERROR | CTRL_WRITE_ERROR))
                        | (value & (CTRL_READ_ERROR | CTRL_WRITE_ERROR)),
                    map,
                );
                if value == 0 {
                    if quiet {
                        self.intr |= 1 << ch_idx;
                    }
                } else {
                    self.start_channel(ch_idx);
                }
            }
            // --- TRANS_COUNT + TRIGGER ---
            CH_AL1_TRANS_COUNT_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.trans_count_reload, value, write_kind);
                ch.trans_count_reload = effective;
                if value == 0 {
                    if ch.irq_quiet() {
                        self.intr |= 1 << ch_idx;
                    }
                } else {
                    self.start_channel(ch_idx);
                }
            }
            // --- WRITE_ADDR + TRIGGER ---
            CH_AL2_WRITE_ADDR_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.write_addr, value, write_kind);
                ch.write_addr = effective;
                if value == 0 {
                    if ch.irq_quiet() {
                        self.intr |= 1 << ch_idx;
                    }
                } else {
                    self.start_channel(ch_idx);
                }
            }
            // --- READ_ADDR + TRIGGER ---
            CH_AL3_READ_ADDR_TRIG => {
                let ch = &mut self.channels[ch_idx];
                let effective = apply_write(ch.read_addr, value, write_kind);
                ch.read_addr = effective;
                if value == 0 {
                    if ch.irq_quiet() {
                        self.intr |= 1 << ch_idx;
                    }
                } else {
                    self.start_channel(ch_idx);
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
/// are included. Chain target, ring, sniff and other configuration
/// fields stay encoded in `ctrl` rather than exploded into structs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct DmaChannelSnapshot {
    /// Live `READ_ADDR` pointer (advances during transfer if `INCR_READ`).
    pub read_addr: u32,
    /// Live `WRITE_ADDR` pointer (advances during transfer if `INCR_WRITE`).
    pub write_addr: u32,
    /// `TRANS_COUNT` value as the firmware would read it: while `busy`
    /// this is the remaining count; an error halt retains it until retrigger.
    /// The next reload is visible through DBG_TCR.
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
    fn noncompleting_commits_match_single_slots() {
        for size in 0..=2 {
            for read in [0, CTRL_INCR_READ] {
                for write in [0, reg_map::<16>().incr_write_bit] {
                    let mut dma = DmaControllerN::<16>::new();
                    let ctrl = CTRL_EN | (size << CTRL_DATA_SIZE_SHIFT) | read | write;
                    for (reg, value) in [
                        (CH_READ_ADDR, 0xffff_fffc),
                        (CH_WRITE_ADDR, 0x2000_0100),
                        (CH_TRANS_COUNT, 17),
                        (CH_CTRL_TRIG, ctrl),
                    ] {
                        dma.write_reg(CH_STRIDE + reg, value, WriteKind::Normal);
                    }
                    let mut single = dma.clone();
                    for k in [1, 15] {
                        dma.commit_transfers(1, k);
                        for _ in 0..k {
                            single.commit_transfer(1);
                        }
                        assert_eq!(dma.last_writer(), Some(1));
                        assert_eq!(format!("{dma:?}"), format!("{single:?}"));
                    }
                }
            }
        }
    }

    #[test]
    fn injected_bus_error_halts_without_chain_and_is_w1c() {
        for n in [12, 16] {
            if n == 12 {
                bus_error_contract::<12>();
            } else {
                bus_error_contract::<16>();
            }
        }
    }

    fn bus_error_contract<const N: usize>() {
        use mimop::fault::DmaBusErrorKind;
        let map = reg_map::<N>();
        for kind in [DmaBusErrorKind::Read, DmaBusErrorKind::Write] {
            let mut dma = DmaControllerN::<N>::new().with_errata(true, true);
            let ctrl = CTRL_EN
                | map.irq_quiet_bit
                | (1 << map.chain_shift)
                | (u32::from(TREQ_UNPACED) << map.treq_shift);
            dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
            dma.write_reg(CH_TRANS_COUNT, 4, WriteKind::Normal);
            dma.write_reg(CH_READ_ADDR, 0x2000_0100, WriteKind::Normal);
            dma.write_reg(CH_WRITE_ADDR, 0x2000_0200, WriteKind::Normal);
            dma.write_reg(CH_STRIDE + CH_AL1_CTRL, CTRL_EN, WriteKind::Normal);
            dma.write_reg(CH_STRIDE + CH_TRANS_COUNT, 2, WriteKind::Normal);
            dma.write_reg(CH_AL3_READ_ADDR_TRIG, 0x2000_0100, WriteKind::Normal);
            dma.commit_transfer(0);
            dma.write_reg(map.abort_offset, 1, WriteKind::Normal);
            assert!(dma.inject_bus_error(N as u8, kind).is_err());
            assert!(dma.channel_snapshot(0).busy);
            assert!(dma.inject_bus_error(0, kind).is_ok());
            let error = if kind == DmaBusErrorKind::Read {
                1 << 30
            } else {
                1 << 29
            };
            assert_eq!(dma.read_reg(CH_CTRL_TRIG) & (error | map.busy_bit), error);
            assert_eq!(dma.read_reg(CH_TRANS_COUNT), 3);
            assert_eq!(dma.read_reg(CH_READ_ADDR), 0x2000_0100);
            assert_eq!(dma.read_reg(CH_WRITE_ADDR), 0x2000_0200);
            assert_eq!(dma.read_reg(INTR) & 1, 1);
            assert!(dma.peek_transfer(u64::MAX).is_none());
            dma.settle();
            assert!(!dma.channel_snapshot(1).busy);
            assert!(dma.valid_saved_state());
            assert!(dma.inject_bus_error(0, kind).is_err());
            dma.write_reg(CH_AL1_CTRL, CTRL_EN, WriteKind::Set);
            assert_ne!(dma.read_reg(CH_CTRL_TRIG) & error, 0);
            dma.write_reg(CH_AL1_CTRL, ctrl | error, WriteKind::Normal);
            assert_eq!(dma.read_reg(CH_CTRL_TRIG) & error, 0);
            assert_eq!(dma.read_reg(CH_TRANS_COUNT), 3);
            dma.write_reg(CH_AL3_READ_ADDR_TRIG, 0x2000_0100, WriteKind::Normal);
            assert!(dma.channel_snapshot(0).busy);
        }
    }

    #[test]
    fn injected_error_preserves_settle_invariants_at_busy_boundaries() {
        use mimop::fault::DmaBusErrorKind;
        for count in 1..=8 {
            for steps in 0..count {
                for abort in [false, true] {
                    let mut dma = DmaControllerN::<16>::new().with_errata(true, true);
                    let ctrl = CTRL_EN | (u32::from(TREQ_UNPACED) << RP2350_DMA_MAP.treq_shift);
                    dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
                    dma.write_reg(CH_TRANS_COUNT, count, WriteKind::Normal);
                    dma.write_reg(CH_AL3_READ_ADDR_TRIG, 0x2000_0100, WriteKind::Normal);
                    for _ in 0..steps {
                        dma.commit_transfer(0);
                    }
                    if abort {
                        dma.write_reg(RP2350_DMA_MAP.abort_offset, 1, WriteKind::Normal);
                    }
                    assert!(dma.inject_bus_error(0, DmaBusErrorKind::Write).is_ok());
                    assert!(dma.valid_saved_state());
                    let mut restored = dma.clone();
                    restored.restore_caches();
                    assert!(restored.valid_saved_state());
                    assert_eq!(dma.read_reg(CH_CTRL_TRIG), restored.read_reg(CH_CTRL_TRIG));
                    assert_eq!(dma.read_reg(CH_TRANS_COUNT), count - steps);
                    for _ in 0..3 {
                        dma.settle();
                        restored.settle();
                    }
                    assert_eq!(dma.settle_state(), restored.settle_state());
                    assert!(dma.valid_saved_state());
                }
            }
        }
    }

    fn trigger_contract<const N: usize>() {
        let map = reg_map::<N>();
        for alias in [
            CH_CTRL_TRIG,
            CH_AL1_TRANS_COUNT_TRIG,
            CH_AL2_WRITE_ADDR_TRIG,
            CH_AL3_READ_ADDR_TRIG,
        ] {
            for quiet in [false, true] {
                let ctrl = CTRL_EN
                    | (TREQ_UNPACED as u32) << map.treq_shift
                    | if quiet { map.irq_quiet_bit } else { 0 };
                let mut dma = DmaControllerN::<N>::new();
                dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
                dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
                dma.write_reg(alias, 0, WriteKind::Normal);
                assert!(!dma.channel_snapshot(0).busy, "N={N} alias={alias:#x}");
                assert_eq!(dma.intr_raw() & 1 != 0, quiet, "N={N} alias={alias:#x}");

                let mut dma = DmaControllerN::<N>::new();
                dma.write_reg(CH_AL1_CTRL, ctrl, WriteKind::Normal);
                dma.write_reg(
                    CH_TRANS_COUNT,
                    u32::from(alias == CH_AL1_TRANS_COUNT_TRIG && N == 12),
                    WriteKind::Normal,
                );
                dma.write_reg(CH_STRIDE + CH_AL1_CTRL, ctrl, WriteKind::Normal);
                dma.write_reg(CH_STRIDE + CH_TRANS_COUNT, 1, WriteKind::Normal);
                dma.write_reg(
                    alias,
                    if alias == CH_CTRL_TRIG {
                        ctrl | (1 << map.chain_shift)
                    } else if alias == CH_AL1_TRANS_COUNT_TRIG {
                        if N == 12 { 1 } else { 0x1000_0000 }
                    } else {
                        0x2000_0100
                    },
                    if alias == CH_AL1_TRANS_COUNT_TRIG && N == 12 {
                        WriteKind::Xor
                    } else {
                        WriteKind::Normal
                    },
                );
                assert!(dma.channel_snapshot(0).busy, "N={N} alias={alias:#x}");
                assert!(dma.peek_transfer(0).is_none());
                dma.settle();
                assert!(dma.channel_snapshot(0).busy);
                dma.settle();
                assert!(!dma.channel_snapshot(0).busy);
                assert_eq!(dma.intr_raw() & 1 != 0, !quiet);
            }
        }
    }

    #[test]
    fn trigger_alias_contract_both_socs() {
        trigger_contract::<12>();
        trigger_contract::<16>();
    }

    fn abort_contract<const N: usize>() {
        let mut dma = DmaControllerN::<N>::new();
        let map = reg_map::<N>();
        let abort = map.abort_offset;
        dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
        dma.write_reg(
            CH_CTRL_TRIG,
            CTRL_EN | (TREQ_UNPACED as u32) << map.treq_shift,
            WriteKind::Normal,
        );
        dma.commit_transfer(0);
        assert_eq!(dma.last_writer(), Some(0));
        dma.write_reg(abort, 1, WriteKind::Normal);
        assert_eq!(dma.read_reg(abort), 1);
        assert!(dma.peek_transfer(0).is_none());
        dma.settle();
        assert!(dma.channel_snapshot(0).busy);
        dma.settle();
        assert!(!dma.channel_snapshot(0).busy);
        assert_eq!(dma.read_reg(abort), 0);
        assert_eq!(dma.intr_raw(), 0);
        assert_eq!(dma.last_writer(), Some(0));
    }

    #[test]
    fn abort_and_last_writer_contract() {
        abort_contract::<12>();
        abort_contract::<16>();
    }

    fn chain_contract<const N: usize>() {
        let map = reg_map::<N>();
        let ctrl = |target: u32| {
            CTRL_EN | (TREQ_UNPACED as u32) << map.treq_shift | target << map.chain_shift
        };
        let mut dma = DmaControllerN::<N>::new();
        dma.write_reg(CH_STRIDE + CH_AL1_CTRL, ctrl(1), WriteKind::Normal);
        dma.write_reg(CH_STRIDE + CH_TRANS_COUNT, 3, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        dma.write_reg(CH_CTRL_TRIG, ctrl(1), WriteKind::Normal);
        dma.commit_transfer(0);
        assert!(dma.channel_snapshot(1).busy);
        assert_eq!(dma.channel_snapshot(1).remaining, 3);
        assert_eq!(dma.last_writer(), Some(0));
        dma.commit_transfer(1);
        assert_eq!(dma.channel_snapshot(1).remaining, 2);
        dma.write_reg(CH_STRIDE + CH_AL1_TRANS_COUNT_TRIG, 7, WriteKind::Normal);
        assert_eq!(
            dma.channel_snapshot(1).remaining,
            2,
            "busy target ignores trigger"
        );
        dma.commit_transfer(1);
        dma.commit_transfer(1);
        assert!(!dma.channel_snapshot(1).busy, "self chain is disabled");

        let mut disabled = DmaControllerN::<N>::new();
        disabled.write_reg(CH_STRIDE + CH_TRANS_COUNT, 2, WriteKind::Normal);
        disabled.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        disabled.write_reg(CH_CTRL_TRIG, ctrl(1), WriteKind::Normal);
        disabled.commit_transfer(0);
        assert!(!disabled.channel_snapshot(1).busy);

        let mut ping_pong = DmaControllerN::<N>::new();
        ping_pong.write_reg(CH_STRIDE + CH_AL1_CTRL, ctrl(0), WriteKind::Normal);
        ping_pong.write_reg(CH_STRIDE + CH_TRANS_COUNT, 1, WriteKind::Normal);
        ping_pong.write_reg(CH_TRANS_COUNT, 1, WriteKind::Normal);
        ping_pong.write_reg(CH_CTRL_TRIG, ctrl(1), WriteKind::Normal);
        for ch in [0, 1, 0, 1] {
            assert_eq!(ping_pong.peek_transfer(0).unwrap().0, ch);
            ping_pong.commit_transfer(ch);
            assert!(ping_pong.channel_snapshot(1 - ch).busy);
        }
        assert_eq!(ping_pong.last_writer(), Some(1));

        let mut zero = DmaControllerN::<N>::new();
        zero.write_reg(CH_STRIDE + CH_AL1_CTRL, ctrl(1), WriteKind::Normal);
        zero.write_reg(CH_STRIDE + CH_TRANS_COUNT, 2, WriteKind::Normal);
        zero.write_reg(CH_TRANS_COUNT, 0, WriteKind::Normal);
        zero.write_reg(CH_CTRL_TRIG, ctrl(1), WriteKind::Normal);
        zero.settle();
        zero.settle();
        assert!(zero.channel_snapshot(1).busy);
        assert_eq!(zero.last_writer(), None);
    }

    #[test]
    fn chain_contract_both_socs() {
        chain_contract::<12>();
        chain_contract::<16>();
    }

    fn idle_abort<const N: usize>() {
        let mut dma = DmaControllerN::<N>::new();
        let abort = reg_map::<N>().abort_offset;
        dma.write_reg(abort, 1, WriteKind::Normal);
        assert_eq!(dma.read_reg(abort), 1);
        dma.settle();
        assert_eq!(dma.read_reg(abort), 0);
    }

    #[test]
    fn idle_abort_retires_at_first_settle() {
        idle_abort::<12>();
        idle_abort::<16>();
    }

    #[test]
    fn rp2350_e8_zero_chain_depends_on_last_writer() {
        for (e8, prior_writer, expected) in [
            (true, None, false),
            (true, Some(0), true),
            (false, None, true),
        ] {
            let mut dma = DmaControllerN::<16>::new().with_errata(false, e8);
            dma.last_writer = prior_writer;
            dma.write_reg(CH_STRIDE + CH_AL1_CTRL, CTRL_EN, WriteKind::Normal);
            dma.write_reg(CH_CTRL_TRIG, CTRL_EN | (1 << 13), WriteKind::Normal);
            dma.settle();
            dma.settle();
            assert_eq!(dma.channel_snapshot(1).busy, expected);
            assert_eq!(dma.intr_raw() & 1, 1);
        }
    }

    #[test]
    fn rp2350_e5_abort_retrigger_precedes_e8_gate() {
        for (e5, e8, expected) in [
            (true, true, true),
            (true, false, true),
            (false, true, false),
        ] {
            let mut dma = DmaControllerN::<16>::new().with_errata(e5, e8);
            dma.write_reg(CH_STRIDE + CH_AL1_CTRL, CTRL_EN, WriteKind::Normal);
            dma.write_reg(CH_TRANS_COUNT, 2, WriteKind::Normal);
            dma.write_reg(CH_CTRL_TRIG, CTRL_EN | (1 << 13), WriteKind::Normal);
            dma.write_reg(0x464, 1, WriteKind::Normal);
            dma.settle();
            dma.write_reg(CH_AL1_TRANS_COUNT_TRIG, 1, WriteKind::Normal);
            dma.settle();
            assert_eq!(dma.intr_raw() & 1, 0);
            dma.settle();
            assert_eq!(dma.intr_raw() & 1 != 0, expected);
            assert_eq!(dma.channel_snapshot(1).busy, expected);
        }
    }

    #[test]
    fn rp2350_e5_two_channel_abort_and_en_workaround() {
        for (e5, disable, restarts) in [
            (true, false, true),
            (true, true, false),
            (false, false, false),
        ] {
            let mut dma = DmaControllerN::<16>::new().with_errata(e5, true);
            let ctrl = |target: u32| CTRL_EN | (TREQ_UNPACED as u32) << 17 | target << 13;
            for (ch, target) in [(0, 1), (1, 0)] {
                dma.write_reg(ch * CH_STRIDE + CH_TRANS_COUNT, 3, WriteKind::Normal);
                dma.write_reg(
                    ch * CH_STRIDE + CH_CTRL_TRIG,
                    ctrl(target),
                    WriteKind::Normal,
                );
            }
            dma.commit_transfer(1);
            dma.commit_transfer(0);
            assert_eq!(dma.last_writer(), Some(0));
            if disable {
                for (ch, target) in [(0, 1), (1, 0)] {
                    dma.write_reg(
                        ch * CH_STRIDE + CH_AL1_CTRL,
                        ctrl(target) & !CTRL_EN,
                        WriteKind::Normal,
                    );
                }
            }
            dma.write_reg(0x464, 0b11, WriteKind::Normal);
            dma.settle();
            assert_eq!(dma.read_reg(0x464), 0b11);
            dma.settle();
            assert_eq!(dma.read_reg(0x464), 0);
            assert_eq!(dma.intr_raw() & 0b11, 0);
            dma.settle();
            assert_eq!(dma.intr_raw() & 0b10 != 0, restarts);
            assert_eq!(dma.channel_snapshot(0).busy, restarts);
        }
    }

    fn control_block_chain<const N: usize>() {
        let map = reg_map::<N>();
        let ctrl_a = CTRL_EN
            | (2 << 2)
            | CTRL_INCR_READ
            | map.incr_write_bit
            | (TREQ_UNPACED as u32) << map.treq_shift;
        let ctrl_b =
            CTRL_EN | (2 << 2) | map.irq_quiet_bit | (TREQ_UNPACED as u32) << map.treq_shift;
        let blocks = [ctrl_b, 0x5000_0004, 1, 0x2000_0300, ctrl_b, 0, 0, 0];
        let mut dma = DmaControllerN::<N>::new();
        dma.write_reg(CH_READ_ADDR, 0x2000_0100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x5000_0070, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 4, WriteKind::Normal);
        dma.write_reg(CH_CTRL_TRIG, ctrl_a, WriteKind::Normal);
        for _ in 0..9 {
            let (ch, transfer) = dma.peek_transfer(0).expect("control block sequence");
            let data = if transfer.read_addr == 0x2000_0300 {
                0x5000_0070
            } else {
                blocks[((transfer.read_addr - 0x2000_0100) / 4) as usize]
            };
            assert!(transfer.write_addr >= 0x5000_0000);
            dma.write_reg(transfer.write_addr - 0x5000_0000, data, WriteKind::Normal);
            dma.commit_transfer(ch);
            dma.settle();
        }
        assert!(!dma.has_active_channels());
        assert_eq!(dma.intr_raw() & 0b10, 0b10);
        assert_eq!(dma.last_writer(), Some(0));
        assert_eq!(dma.read_reg(CH_READ_ADDR), 0x2000_0120);
    }

    #[test]
    fn control_block_chain_ends_with_quiet_null_trigger() {
        control_block_chain::<12>();
        control_block_chain::<16>();
    }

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
            1 | (2 << 2) | (1 << 5) | (1 << 6) | (48 << 17),
            WriteKind::Normal,
        );
        assert!(
            dma.peek_transfer_with(|treq| {
                assert_eq!(treq, 48);
                false
            })
            .is_none()
        );
        let (_, transfer) = dma.peek_transfer_with(|treq| treq == 48).unwrap();
        assert!(!transfer.incr_read);
        assert!(transfer.incr_write);
        dma.commit_transfer(0);
        assert_eq!(dma.read_reg(CH_READ_ADDR), 0x2000_0008);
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
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 0x1000_0000);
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
                        let eventual = dma.final_transfer_escapes(0);
                        let mut last = dma.clone();
                        if count == 2 {
                            last.commit_transfer(0);
                        }
                        assert_eq!(eventual, last.completion_escapes_inline(0));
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
        assert_eq!(dma.read_reg(CH_TRANS_COUNT), 0);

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
    fn zero_length_trigger_completes_on_next_settle() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 0, WriteKind::Normal);

        let ctrl = CTRL_EN | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        assert!(dma.channels[0].busy);
        dma.settle();
        assert!(dma.channels[0].busy);
        dma.settle();
        assert!(!dma.channels[0].busy);
        assert_eq!(dma.intr & 1, 1);
    }

    #[test]
    fn zero_length_with_irq_quiet_suppresses_irq() {
        let mut dma = make_dma();
        dma.write_reg(CH_READ_ADDR, 0x100, WriteKind::Normal);
        dma.write_reg(CH_WRITE_ADDR, 0x200, WriteKind::Normal);
        dma.write_reg(CH_TRANS_COUNT, 0, WriteKind::Normal);

        let ctrl = CTRL_EN | CTRL_IRQ_QUIET | (TREQ_UNPACED as u32) << CTRL_TREQ_SEL_SHIFT;
        dma.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);

        dma.settle();
        dma.settle();
        assert!(!dma.channels[0].busy);
        assert_eq!(dma.intr & 1, 0);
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

    /// RP2040 §2.5.7. Shared offsets must leave the IRQ cache alone.
    #[test]
    fn rp2040_irq23_offsets_not_absorbed() {
        let mut dma: DmaControllerN<12> = DmaControllerN::new();
        for off in [0x424u32, 0x428, 0x42C, 0x434, 0x438] {
            dma.write_reg(off, 0xFFFF, WriteKind::Normal);
            assert_eq!(dma.read_reg(off), if off == 0x434 { 0xfff } else { 0xffff });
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
    /// N_CHANNELS moves to 0x468. 0x448 is TIMER2 → 0.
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
            "0x448 is TIMER2 on RP2350, not N_CHANNELS"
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
        use mimop::time::Tick;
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

    // These lifecycle tests keep the transfer-candidate bitmap consistent.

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
        use mimop::time::Tick;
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
        dma.write_reg(ch1 + CH_CTRL_TRIG, ctrl | (1 << 11), WriteKind::Normal);
        assert!(dma.has_active_channels(), "ch0 + ch1 active");

        // Step: ch0 does one transfer (lower channel wins), ch1 still waiting
        dma.step(0);
        assert!(
            dma.has_active_channels(),
            "ch0 still has 1 transfer, ch1 has 1"
        );

        // Round robin serves ch1 before revisiting ch0.
        dma.step(0);
        assert!(
            dma.has_active_channels(),
            "ch1 done but ch0 still has 1 transfer"
        );

        // Step: ch0 completes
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

#[cfg(test)]
mod effects_tests;
#[cfg(test)]
mod sequence_tests;
