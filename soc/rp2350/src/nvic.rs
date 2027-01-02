//! Nested Vectored Interrupt Controller for the RP2350 Cortex-M33.
//!
//! ARMv8-M Mainline (no Security Extensions) NVIC MVP — see DESIGN.md §6.1
//! and §10.9. Compared to the RP2040 Cortex-M0+ NVIC this:
//!
//! - Tracks 52 external IRQs (RP2350 datasheet §3.2.2), split across the
//!   two `ISER0/ISER1` (and matching `ICER`/`ISPR`/`ICPR`/`IABR`) bitmasks
//!   plus `IPR0..IPR12` priority words (4 IRQs per word, byte-packed).
//! - Implements 4 priority bits per IRQ (16 levels); the lower 4 bits of
//!   each IPR byte are RES0 (write-ignored, read-zero) on RP2350.
//! - Mirrors the M0+ "lower number wins" tie-break and the
//!   PRIMASK/`execution_priority` semantics shared with ARMv6-M, and
//!   layers on the ARMv8-M-specific BASEPRI / FAULTMASK boost via
//!   [`IrqMask`] (see DESIGN.md §10.9).
//!
//! PRIMASK / BASEPRI / FAULTMASK live on `CpuState`; the dispatch path
//! folds them into a single effective execution priority via
//! [`IrqMask::effective_priority`] / [`IrqMask::boost`]. This module only
//! tracks the external IRQs; arbitration against the system exceptions
//! (HardFault / UsageFault / SVCall ... with their fixed or SHPR
//! priorities) lives in [`crate::sysexc`].

/// Number of external IRQs implemented on RP2350 (datasheet §3.2.2).
pub const NUM_IRQS: usize = 52;

/// Sentinel "no exception active" execution priority. Larger than any
/// programmable IRQ priority so any actionable IRQ can preempt Thread mode.
pub const THREAD_EXECUTION_PRIORITY: u16 = 256;

/// Snapshot of the CPU's exception-mask registers used by the NVIC
/// dispatch path. Lives outside [`crate::cpu::state::CpuState`] so this
/// crate's tests can build IRQ scenarios without needing a full CpuState.
///
/// ARMv8-M semantics (B5.2):
/// - **PRIMASK**: when set, the effective execution priority is boosted
///   to 0 (highest programmable priority). Equivalent to `BASEPRI = 1`
///   in numeric terms — any priority value >= 0 is blocked.
/// - **FAULTMASK**: when set, the effective execution priority is
///   boosted to -1 (the HardFault level): it blocks every external IRQ
///   and every configurable system exception, and turns a synchronous
///   fault into a lockup (see `crate::sysexc`). Only NMI (-2) could
///   still preempt.
/// - **BASEPRI**: when non-zero, the effective execution priority is
///   clamped to BASEPRI's level. Lower numeric values mean higher
///   priority, so BASEPRI=4 blocks IRQs at priority >= 4. The lower 4
///   bits are RES0 on RP2350 (same nibble layout as IPR), so we right-
///   shift by `PRIO_SHIFT` before comparing.
///
/// These masks gate exception entry, so a masked IRQ can wake WFE only
/// through an event such as SCR.SEVONPEND (ARMv8-M B2.1.1 RNNDK).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IrqMask {
    pub primask: bool,
    pub basepri: u8,
    pub faultmask: bool,
}

impl IrqMask {
    /// PRIMASK-only constructor for tests and pre-BASEPRI call sites.
    pub fn primask_only(primask: bool) -> Self {
        Self {
            primask,
            basepri: 0,
            faultmask: false,
        }
    }

    /// Compute the effective execution priority given a base priority
    /// (derived from currently active IRQs). Returns an `i16` so the
    /// FAULTMASK case can encode the architectural "-1" boost.
    ///
    /// An IRQ at priority `p` can dispatch iff `(p as i16) < returned`.
    pub fn effective_priority(self, base_priority: u16) -> i16 {
        self.boost(base_priority.min(THREAD_EXECUTION_PRIORITY) as i16)
    }

    /// Apply the PRIMASK / BASEPRI / FAULTMASK boosts to a signed base
    /// priority (the active-exception priority, which may already be
    /// negative when HardFault (-1) or NMI (-2) is active). Used by the
    /// system-exception arbiter (`crate::sysexc`).
    pub fn boost(self, base_priority: i16) -> i16 {
        let mut eff = base_priority;
        if self.primask {
            // PRIMASK boosts to priority 0 → only sub-priority-0 (i.e.
            // negative, like FAULTMASK or NMI/HardFault) may preempt.
            eff = eff.min(0);
        }
        if self.basepri != 0 {
            // BASEPRI uses the same nibble layout as IPR: upper 4 bits
            // implemented, lower 4 RES0.
            let level = (self.basepri >> PRIO_SHIFT) as i16;
            if level != 0 {
                eff = eff.min(level);
            }
        }
        if self.faultmask {
            // FAULTMASK boosts above any programmable priority. The
            // architectural value is -1 (HardFault level).
            eff = eff.min(-1);
        }
        eff
    }
}

/// Number of priority bits implemented in the upper nibble of each IPR
/// byte. RP2350 implements 4 (16 priority levels).
const PRIO_BITS: u8 = 4;
const PRIO_BYTE_MASK: u8 = 0xF0; // upper 4 bits implemented, lower nibble RES0
const PRIO_SHIFT: u8 = 8 - PRIO_BITS; // shift to extract level from raw byte

const fn irq_word(irq: u8) -> usize {
    (irq as usize) / 32
}

const fn irq_bit(irq: u8) -> u32 {
    1u32 << ((irq as usize) % 32)
}

/// Mask off bits above the implemented IRQ count for a given 32-bit word.
const fn word_mask(word: usize) -> u32 {
    let low = word * 32;
    if low >= NUM_IRQS {
        0
    } else {
        let remaining = NUM_IRQS - low;
        if remaining >= 32 {
            u32::MAX
        } else {
            (1u32 << remaining) - 1
        }
    }
}

/// RP2350 NVIC state (MVP).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Nvic {
    enabled: [u32; 2],
    pending: [u32; 2],
    /// See [`Self::has_pend_edge`].
    pend_edge: bool,
    /// The same for the IRQs that target Non-secure state.
    ns_pend_edge: bool,
    /// NVIC_ITNS: the IRQs that target Non-secure state.
    itns: [u32; 2],
    active: [u32; 2],
    /// Per-IRQ raw byte (only the upper nibble is meaningful).
    #[serde(with = "mimop::state::array")]
    priority: [u8; NUM_IRQS],
}

impl Default for Nvic {
    fn default() -> Self {
        Self {
            enabled: [0; 2],
            pending: [0; 2],
            pend_edge: false,
            ns_pend_edge: false,
            itns: [0; 2],
            active: [0; 2],
            priority: [0; NUM_IRQS],
        }
    }
}

impl Nvic {
    pub fn new() -> Self {
        Self::default()
    }

    // --- State accessors (snapshot / debug) ---

    pub fn enabled_word(&self, idx: usize) -> u32 {
        self.enabled.get(idx).copied().unwrap_or(0) & word_mask(idx)
    }
    pub fn pending_word(&self, idx: usize) -> u32 {
        self.pending.get(idx).copied().unwrap_or(0) & word_mask(idx)
    }
    pub fn active_word(&self, idx: usize) -> u32 {
        self.active.get(idx).copied().unwrap_or(0) & word_mask(idx)
    }

    // --- Programmatic API (used by peripherals + system) ---

    /// Mark an IRQ pending. Out-of-range IRQs are silently ignored.
    pub fn set_pending(&mut self, irq: u8) {
        if (irq as usize) < NUM_IRQS {
            self.pend_bits(irq_word(irq), irq_bit(irq));
        }
    }

    /// Active IRQs are left out of the edge: SCR.SEVONPEND watches the
    /// change from inactive to pending.
    fn pend_bits(&mut self, word: usize, bits: u32) {
        let edges = bits & !(self.pending[word] | self.active[word]);
        self.pend_edge |= edges & !self.itns[word] != 0;
        self.ns_pend_edge |= edges & self.itns[word] != 0;
        self.pending[word] |= bits;
    }

    /// Whether an IRQ became pending, enabled or not, since the last
    /// [`Self::take_pend_edge`]. A latch rather than a comparison of pending
    /// words, because ICPR and the re-pend of a still asserted level fall in
    /// one tick and form a new edge.
    pub fn has_pend_edge(&self) -> bool {
        self.pend_edge | self.ns_pend_edge
    }

    pub fn take_pend_edge(&mut self) -> bool {
        self.take_pend_edges() != [false; 2]
    }

    /// The edges of the IRQs that target Secure and Non-secure state.
    pub(crate) fn take_pend_edges(&mut self) -> [bool; 2] {
        [
            std::mem::take(&mut self.pend_edge),
            std::mem::take(&mut self.ns_pend_edge),
        ]
    }

    /// Whether NVIC_ITNS routes the IRQ to Non-secure state.
    pub(crate) fn targets_non_secure(&self, irq: u8) -> bool {
        (irq as usize) < NUM_IRQS && self.itns[irq_word(irq)] & irq_bit(irq) != 0
    }

    pub(crate) fn itns(&self, word: usize) -> u32 {
        self.itns[word]
    }

    pub(crate) fn set_itns(&mut self, word: usize, value: u32) {
        self.itns[word] = value & word_mask(word);
    }

    /// Call `visit` with every IRQ that is pending and enabled.
    pub(crate) fn for_each_pending_enabled(&self, mut visit: impl FnMut(u8)) {
        for word in 0..2 {
            let mut bits = self.pending[word] & self.enabled[word] & word_mask(word);
            while bits != 0 {
                visit((word * 32) as u8 + bits.trailing_zeros() as u8);
                bits &= bits - 1;
            }
        }
    }

    pub fn clear_pending(&mut self, irq: u8) {
        if (irq as usize) < NUM_IRQS {
            self.pending[irq_word(irq)] &= !irq_bit(irq);
        }
    }

    /// True when any IRQ is pending (enabled or not), including ICSR.ISRPENDING.
    #[inline]
    pub fn any_pending(&self) -> bool {
        (self.pending[0] | self.pending[1]) != 0
    }

    /// A disabled IRQ can signal SEVONPEND but cannot dispatch.
    #[inline]
    pub fn any_pending_enabled(&self) -> bool {
        (self.pending[0] & self.enabled[0] | self.pending[1] & self.enabled[1]) != 0
    }

    pub fn is_pending(&self, irq: u8) -> bool {
        (irq as usize) < NUM_IRQS && self.pending[irq_word(irq)] & irq_bit(irq) != 0
    }

    pub fn set_active(&mut self, irq: u8) {
        if (irq as usize) < NUM_IRQS {
            self.active[irq_word(irq)] |= irq_bit(irq);
        }
    }

    pub fn clear_active(&mut self, irq: u8) {
        if (irq as usize) < NUM_IRQS {
            self.active[irq_word(irq)] &= !irq_bit(irq);
        }
    }

    pub fn is_active(&self, irq: u8) -> bool {
        (irq as usize) < NUM_IRQS && self.active[irq_word(irq)] & irq_bit(irq) != 0
    }

    pub fn is_enabled(&self, irq: u8) -> bool {
        (irq as usize) < NUM_IRQS && self.enabled[irq_word(irq)] & irq_bit(irq) != 0
    }

    /// Priority level (0..15, lower = higher priority).
    pub fn irq_priority(&self, irq: u8) -> u8 {
        if (irq as usize) < NUM_IRQS {
            self.priority[irq as usize] >> PRIO_SHIFT
        } else {
            0xFF
        }
    }

    /// Lowest numeric priority among active IRQs (= highest priority).
    /// Returns [`THREAD_EXECUTION_PRIORITY`] when no IRQ is active.
    ///
    /// Only covers external IRQs and ignores AIRCR.PRIGROUP; the arbiter in
    /// `crate::sysexc` works with the whole active stack.
    pub fn execution_priority(&self) -> u16 {
        let mut min_prio: u16 = THREAD_EXECUTION_PRIORITY;
        let mut any = false;
        for word_idx in 0..2 {
            let mut active = self.active[word_idx] & word_mask(word_idx);
            while active != 0 {
                let lane = active.trailing_zeros() as u8;
                let irq = (word_idx as u8) * 32 + lane;
                let prio = self.irq_priority(irq) as u16;
                if prio < min_prio {
                    min_prio = prio;
                }
                any = true;
                active &= !(1u32 << lane);
            }
        }
        if any {
            min_prio
        } else {
            THREAD_EXECUTION_PRIORITY
        }
    }

    /// Any pending+enabled IRQ of higher priority than `current_priority`,
    /// even when PRIMASK/BASEPRI/FAULTMASK would block dispatch.
    pub fn has_actionable_irq(&self, current_priority: u16) -> bool {
        // Mask-independent: use a clear mask so only the active-IRQ
        // base priority bounds dispatch.
        self.highest_pending_irq(IrqMask::default(), current_priority)
            .is_some()
    }

    /// Find the highest-priority pending & enabled IRQ that can preempt
    /// at the given execution priority *after* applying PRIMASK / BASEPRI
    /// / FAULTMASK. Returns `Some((irq, prio_level))`.
    pub fn highest_pending_irq(&self, mask: IrqMask, current_priority: u16) -> Option<(u8, u8)> {
        self.highest_pending_irq_below(mask.effective_priority(current_priority))
    }

    /// Highest-priority pending & enabled, non-active IRQ whose priority
    /// level is strictly below `threshold` (an already-boosted execution
    /// priority). Ties go to the lower IRQ number.
    pub fn highest_pending_irq_below(&self, threshold: i16) -> Option<(u8, u8)> {
        let mut best: Option<(u8, u8)> = None;
        for word_idx in 0..2 {
            let actionable =
                (self.pending[word_idx] & self.enabled[word_idx] & !self.active[word_idx])
                    & word_mask(word_idx);
            if actionable == 0 {
                continue;
            }
            let mut bits = actionable;
            while bits != 0 {
                let lane = bits.trailing_zeros() as u8;
                let irq = (word_idx as u8) * 32 + lane;
                let prio = self.irq_priority(irq);
                if (prio as i16) < threshold {
                    match best {
                        None => best = Some((irq, prio)),
                        Some((best_irq, best_prio)) => {
                            // Strictly lower priority value wins; on tie,
                            // lower IRQ number wins (we iterate ascending,
                            // so only update when strictly better).
                            if prio < best_prio || (prio == best_prio && irq < best_irq) {
                                best = Some((irq, prio));
                            }
                        }
                    }
                }
                bits &= !(1u32 << lane);
            }
        }
        best
    }

    // --- Address-decoded register access (PPB) ---

    /// Read an NVIC register at offset within the SCS window
    /// (`address - 0xE000E000`). Returns `Some(value)` if recognised.
    pub fn read_reg(&self, offset: u32) -> Option<u32> {
        match offset {
            // ISER0/ISER1  @ 0x100/0x104, ICER reads as enabled
            0x100 => Some(self.enabled_word(0)),
            0x104 => Some(self.enabled_word(1)),
            0x180 => Some(self.enabled_word(0)),
            0x184 => Some(self.enabled_word(1)),
            // ISPR/ICPR: both read as pending
            0x200 => Some(self.pending_word(0)),
            0x204 => Some(self.pending_word(1)),
            0x280 => Some(self.pending_word(0)),
            0x284 => Some(self.pending_word(1)),
            // IABR (read-only): currently active IRQs
            0x300 => Some(self.active_word(0)),
            0x304 => Some(self.active_word(1)),
            // IPR0..IPR12 — 4 IRQs per word, byte 0 = lowest IRQ in word
            off @ 0x400..=0x430 if (off & 3) == 0 => Some(self.read_ipr_word(off)),
            _ => None,
        }
    }

    /// Write an NVIC register. Returns `true` if the address was handled.
    pub fn write_reg(&mut self, offset: u32, value: u32) -> bool {
        match offset {
            0x100 => {
                self.enabled[0] |= value & word_mask(0);
                true
            }
            0x104 => {
                self.enabled[1] |= value & word_mask(1);
                true
            }
            0x180 => {
                self.enabled[0] &= !(value & word_mask(0));
                true
            }
            0x184 => {
                self.enabled[1] &= !(value & word_mask(1));
                true
            }
            0x200 => {
                self.pend_bits(0, value & word_mask(0));
                true
            }
            0x204 => {
                self.pend_bits(1, value & word_mask(1));
                true
            }
            0x280 => {
                self.pending[0] &= !(value & word_mask(0));
                true
            }
            0x284 => {
                self.pending[1] &= !(value & word_mask(1));
                true
            }
            // IABR is read-only; silently accept writes (matches Cortex-M behavior).
            0x300 | 0x304 => true,
            off @ 0x400..=0x430 if (off & 3) == 0 => {
                self.write_ipr_word(off, value);
                true
            }
            _ => false,
        }
    }

    /// The bits of a register at `offset` that belong to IRQs of Non-secure
    /// state.
    fn ns_lanes(&self, offset: u32) -> u32 {
        if offset < 0x400 {
            return self.itns[(offset >> 2 & 1) as usize];
        }
        let base = (offset - 0x400) as u8;
        (0..4)
            .filter(|lane| self.targets_non_secure(base + lane))
            .fold(0, |mask, lane| mask | 0xFF << (lane * 8))
    }

    /// The Non-secure view of a register: the IRQs of Secure state are
    /// RAZ/WI.
    pub(crate) fn ns_read_reg(&self, offset: u32) -> Option<u32> {
        self.read_reg(offset)
            .map(|value| value & self.ns_lanes(offset))
    }

    pub(crate) fn ns_write_reg(&mut self, offset: u32, value: u32) -> bool {
        if self.read_reg(offset).is_none() {
            return false;
        }
        let lanes = self.ns_lanes(offset);
        let keep = if offset < 0x400 {
            0
        } else {
            self.read_reg(offset).unwrap_or(0) & !lanes
        };
        self.write_reg(offset, value & lanes | keep)
    }

    fn read_ipr_word(&self, offset: u32) -> u32 {
        let idx = ((offset - 0x400) / 4) as usize;
        let base = idx * 4;
        let mut val = 0u32;
        for i in 0..4 {
            let irq = base + i;
            if irq < NUM_IRQS {
                // Implemented bits live in the upper nibble of the byte.
                val |= ((self.priority[irq] & PRIO_BYTE_MASK) as u32) << (i * 8);
            }
        }
        val
    }

    fn write_ipr_word(&mut self, offset: u32, value: u32) {
        let idx = ((offset - 0x400) / 4) as usize;
        let base = idx * 4;
        for i in 0..4 {
            let irq = base + i;
            if irq < NUM_IRQS {
                self.priority[irq] = ((value >> (i * 8)) & 0xFF) as u8 & PRIO_BYTE_MASK;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state_clean() {
        let n = Nvic::new();
        for i in 0..2 {
            assert_eq!(n.enabled_word(i), 0);
            assert_eq!(n.pending_word(i), 0);
            assert_eq!(n.active_word(i), 0);
        }
        assert_eq!(n.execution_priority(), THREAD_EXECUTION_PRIORITY);
    }

    #[test]
    fn iser_iser1_round_trip() {
        let mut n = Nvic::new();
        // Enable IRQ7 (word0), IRQ35 (word1).
        n.write_reg(0x100, 1 << 7);
        n.write_reg(0x104, 1 << (35 - 32));
        assert!(n.is_enabled(7));
        assert!(n.is_enabled(35));
        assert_eq!(n.read_reg(0x100), Some(1 << 7));
        assert_eq!(n.read_reg(0x104), Some(1 << 3));
        // ICER clears.
        n.write_reg(0x180, 1 << 7);
        assert!(!n.is_enabled(7));
        // Above-range bits are masked off on writes.
        n.write_reg(0x104, 0xFFFF_FFFF);
        // Only IRQ32..51 implemented in word1 → low 20 bits valid.
        assert_eq!(n.read_reg(0x104), Some(word_mask(1)));
    }

    #[test]
    fn pending_set_clear_round_trip() {
        let mut n = Nvic::new();
        n.set_pending(0);
        n.set_pending(31);
        n.set_pending(32);
        n.set_pending(51);
        assert_eq!(n.read_reg(0x200), Some((1 << 0) | (1 << 31)));
        assert_eq!(n.read_reg(0x204), Some((1 << 0) | (1 << 19)));
        // ICPR clears.
        n.write_reg(0x280, 1 << 0);
        assert!(!n.is_pending(0));
        // Out-of-range IRQ is ignored.
        n.set_pending(60);
        assert!(!n.is_pending(60));
    }

    #[test]
    fn pending_enabled_query_tracks_register_and_line_updates() {
        for irq in [0, 25, 31, 32, 51] {
            let word = irq_word(irq);
            let bit = irq_bit(irq);
            let enable = 0x100 + 4 * word as u32;
            let disable = 0x180 + 4 * word as u32;
            let pend = 0x200 + 4 * word as u32;
            let unpend = 0x280 + 4 * word as u32;
            let mut n = Nvic::new();
            n.set_pending(irq);
            assert!(n.any_pending());
            assert!(!n.any_pending_enabled());
            n.write_reg(enable, bit);
            assert!(n.any_pending_enabled());
            n.write_reg(disable, bit);
            assert!(!n.any_pending_enabled());
            n.write_reg(enable, bit);
            n.clear_pending(irq);
            assert!(!n.any_pending_enabled());
            n.write_reg(pend, bit);
            assert!(n.any_pending_enabled());
            n.write_reg(unpend, bit);
            assert!(!n.any_pending_enabled());

            let mut n = Nvic::new();
            n.write_reg(enable, bit);
            assert!(!n.any_pending_enabled());
            n.set_pending(irq);
            assert!(n.any_pending_enabled());
            n.clear_pending(irq);
            assert!(!n.any_pending_enabled());
        }
    }

    #[test]
    fn level_repend_restores_pending_enabled_query() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 1 << 25);
        n.set_pending(25);
        n.clear_pending(25);
        assert!(!n.any_pending_enabled());
        n.set_pending(25);
        assert!(n.any_pending_enabled());
    }

    #[test]
    fn disabled_irq_has_a_single_pending_edge_for_sevonpend() {
        let mut n = Nvic::new();
        n.set_pending(25);
        assert!(n.has_pend_edge());
        assert!(n.take_pend_edge());
        n.write_reg(0x200, 1 << 25);
        assert!(!n.take_pend_edge());
        assert!(!n.any_pending_enabled());
        n.clear_pending(25);
        n.write_reg(0x200, 1 << 25);
        n.clear_pending(25);
        assert!(n.take_pend_edge());
        n.set_active(25);
        n.set_pending(25);
        n.set_pending(60);
        assert!(!n.has_pend_edge());
    }

    #[test]
    fn priority_only_upper_4_bits_implemented() {
        let mut n = Nvic::new();
        // IPR0 covers IRQ0..3. Write priority byte 0x7F for IRQ0 — lower
        // nibble must be discarded, leaving 0x70 = level 7.
        n.write_reg(0x400, 0x0000_007F);
        assert_eq!(n.irq_priority(0), 7);
        assert_eq!(n.read_reg(0x400), Some(0x0000_0070));
        // Whole word write spanning all 4 IRQs.
        n.write_reg(0x400, 0xF0_80_40_00);
        assert_eq!(n.irq_priority(0), 0);
        assert_eq!(n.irq_priority(1), 4);
        assert_eq!(n.irq_priority(2), 8);
        assert_eq!(n.irq_priority(3), 15);
    }

    #[test]
    fn ipr_covers_all_implemented_irqs() {
        let mut n = Nvic::new();
        // IRQ51 lives in IPR12, byte index 3 (51 = 12*4 + 3).
        n.write_reg(0x430, 0xA0_00_00_00);
        assert_eq!(n.irq_priority(51), 10);
        // IRQ52 is out of range → write to byte 0 of IPR13 (offset 0x434)
        // is not decoded.
        assert!(!n.write_reg(0x434, 0));
    }

    #[test]
    fn primask_blocks_dispatch_without_changing_irq_eligibility() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 1 << 5);
        n.set_pending(5);
        let cur = n.execution_priority();
        assert_eq!(
            n.highest_pending_irq(IrqMask::primask_only(true), cur),
            None
        );
        assert!(n.has_actionable_irq(cur));
    }

    #[test]
    fn priority_ordering_lower_value_wins() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 0b11); // enable IRQ0, IRQ1
        // IPR0 byte0 = IRQ0 prio (0xF0 → 15), byte1 = IRQ1 prio (0x10 → 1).
        n.write_reg(0x400, 0x00_00_10_F0);
        n.set_pending(0);
        n.set_pending(1);
        assert_eq!(n.highest_pending_irq(IrqMask::default(), 256), Some((1, 1)));
    }

    #[test]
    fn same_priority_lower_irq_wins() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 0b1110); // enable IRQ1..3
        // Default priority 0 for all.
        n.set_pending(3);
        n.set_pending(1);
        n.set_pending(2);
        assert_eq!(n.highest_pending_irq(IrqMask::default(), 256), Some((1, 0)));
    }

    #[test]
    fn same_priority_tie_break_across_words() {
        let mut n = Nvic::new();
        n.write_reg(0x104, 1 << 0); // enable IRQ32
        n.write_reg(0x100, 1 << 31); // enable IRQ31
        // Both default priority 0.
        n.set_pending(31);
        n.set_pending(32);
        // IRQ31 (lower number) wins.
        assert_eq!(
            n.highest_pending_irq(IrqMask::default(), 256),
            Some((31, 0))
        );
    }

    #[test]
    fn active_blocks_re_entry() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 1);
        n.set_pending(0);
        n.set_active(0);
        assert_eq!(n.highest_pending_irq(IrqMask::default(), 256), None);
    }

    #[test]
    fn nested_preempt_only_when_strictly_higher_priority() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 0b111); // enable IRQ0..2
        // IPR0 byte layout: byte0=IRQ0, byte1=IRQ1, byte2=IRQ2.
        // IRQ0 prio 2 (0x20), IRQ1 prio 2 (0x20), IRQ2 prio 0 (0x00).
        n.write_reg(0x400, 0x20_u32 | (0x20_u32 << 8));
        n.set_active(0);
        let cur = n.execution_priority();
        assert_eq!(cur, 2);
        n.set_pending(1);
        assert_eq!(
            n.highest_pending_irq(IrqMask::default(), cur),
            None,
            "same-priority IRQ must not preempt"
        );
        n.set_pending(2);
        assert_eq!(
            n.highest_pending_irq(IrqMask::default(), cur),
            Some((2, 0)),
            "strictly higher-priority IRQ must preempt"
        );
    }

    #[test]
    fn execution_priority_falls_back_to_outer_after_inner_clears() {
        let mut n = Nvic::new();
        // IRQ0 prio 2, IRQ1 prio 0 (default-zero is fine, set IRQ0 only).
        n.write_reg(0x400, 0x20_u32);
        n.set_active(0); // outer
        n.set_active(1); // inner (preempted, higher prio)
        assert_eq!(n.execution_priority(), 0);
        n.clear_active(1);
        assert_eq!(n.execution_priority(), 2);
        n.clear_active(0);
        assert_eq!(n.execution_priority(), THREAD_EXECUTION_PRIORITY);
    }

    #[test]
    fn current_priority_blocks_same_or_lower() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 1);
        // Priority 0 for IRQ0; current priority 0 ⇒ cannot preempt.
        n.set_pending(0);
        assert_eq!(n.highest_pending_irq(IrqMask::default(), 0), None);
    }

    // --- BASEPRI / FAULTMASK (ARMv8-M B5.2) ---

    #[test]
    fn irq_mask_effective_priority_defaults() {
        // No mask bits set ⇒ effective priority == base.
        assert_eq!(IrqMask::default().effective_priority(256), 256);
        assert_eq!(IrqMask::default().effective_priority(4), 4);
    }

    #[test]
    fn irq_mask_primask_clamps_to_zero() {
        // PRIMASK blocks anything at priority >= 0.
        let m = IrqMask::primask_only(true);
        assert_eq!(m.effective_priority(256), 0);
        assert_eq!(m.effective_priority(0), 0);
    }

    #[test]
    fn irq_mask_basepri_clamps_to_level() {
        // BASEPRI uses upper-nibble layout; raw 0x40 == level 4.
        let m = IrqMask {
            basepri: 0x40,
            ..Default::default()
        };
        assert_eq!(m.effective_priority(256), 4);
        // BASEPRI raw lower nibble is RES0 — 0x4F also reads as level 4.
        let m = IrqMask {
            basepri: 0x4F,
            ..Default::default()
        };
        assert_eq!(m.effective_priority(256), 4);
        // BASEPRI=0 disables the boost.
        let m = IrqMask::default();
        assert_eq!(m.effective_priority(256), 256);
    }

    #[test]
    fn irq_mask_basepri_does_not_relax_lower_priority() {
        // Active IRQ priority 2; BASEPRI=0x80 (level 8) — effective stays 2.
        let m = IrqMask {
            basepri: 0x80,
            ..Default::default()
        };
        assert_eq!(m.effective_priority(2), 2);
    }

    #[test]
    fn irq_mask_faultmask_clamps_below_zero() {
        let m = IrqMask {
            faultmask: true,
            ..Default::default()
        };
        // -1 (HardFault level) blocks every programmable priority.
        assert_eq!(m.effective_priority(256), -1);
        // PRIMASK + FAULTMASK: FAULTMASK still wins (more restrictive).
        let m = IrqMask {
            primask: true,
            faultmask: true,
            ..Default::default()
        };
        assert_eq!(m.effective_priority(256), -1);
    }

    #[test]
    fn basepri_blocks_iso_or_lower_priority_irqs() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 0b11); // enable IRQ0, IRQ1
        // IRQ0 prio 3 (0x30), IRQ1 prio 5 (0x50).
        n.write_reg(0x400, 0x00_00_50_30);
        n.set_pending(0);
        n.set_pending(1);
        let cur = n.execution_priority();
        assert_eq!(cur, THREAD_EXECUTION_PRIORITY);

        // BASEPRI=0x40 (level 4) blocks priorities >= 4. IRQ0 (prio 3)
        // dispatches; IRQ1 (prio 5) does not.
        let mask_4 = IrqMask {
            basepri: 0x40,
            ..Default::default()
        };
        assert_eq!(n.highest_pending_irq(mask_4, cur), Some((0, 3)));

        // BASEPRI=0x30 (level 3) blocks priorities >= 3 — neither IRQ
        // can dispatch.
        let mask_3 = IrqMask {
            basepri: 0x30,
            ..Default::default()
        };
        assert_eq!(n.highest_pending_irq(mask_3, cur), None);

        // BASEPRI=0 ⇒ unmasked: highest-priority IRQ dispatches.
        assert_eq!(n.highest_pending_irq(IrqMask::default(), cur), Some((0, 3)));
    }

    #[test]
    fn faultmask_blocks_all_programmable_irqs() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 1);
        n.set_pending(0);
        let cur = n.execution_priority();
        let mask = IrqMask {
            faultmask: true,
            ..Default::default()
        };
        assert_eq!(n.highest_pending_irq(mask, cur), None);
        assert!(n.has_actionable_irq(cur));
    }

    #[test]
    fn enabled_pending_irq_is_actionable_at_thread_priority() {
        let mut n = Nvic::new();
        n.write_reg(0x100, 1);
        n.set_pending(0);
        let cur = n.execution_priority();
        assert!(n.has_actionable_irq(cur));
    }

    #[test]
    fn iabr_reflects_active_state_read_only() {
        let mut n = Nvic::new();
        n.set_active(7);
        n.set_active(40);
        assert_eq!(n.read_reg(0x300), Some(1 << 7));
        assert_eq!(n.read_reg(0x304), Some(1 << (40 - 32)));
        // Writes to IABR are accepted but have no effect.
        assert!(n.write_reg(0x300, 0xFFFF_FFFF));
        assert_eq!(n.read_reg(0x300), Some(1 << 7));
    }

    #[test]
    fn word_mask_truncates_to_implemented_irq_count() {
        assert_eq!(word_mask(0), u32::MAX);
        assert_eq!(word_mask(1), (1u32 << 20) - 1);
        assert_eq!(word_mask(2), 0);
    }
}
