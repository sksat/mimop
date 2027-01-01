/// Nested Vectored Interrupt Controller for Cortex-M0+.
///
/// Supports an implementation-defined number of external IRQs (1-32) with 2-bit priority (upper 2 bits of byte).
/// PRIMASK is stored in CpuState, not here.
///
/// MMIO registers (PPB region, 0xE000E100-0xE000EF00):
/// - ISER (0xE000E100): Interrupt Set-Enable
/// - ICER (0xE000E180): Interrupt Clear-Enable
/// - ISPR (0xE000E200): Interrupt Set-Pending
/// - ICPR (0xE000E280): Interrupt Clear-Pending
/// - IPR0-7 (0xE000E400-0xE000E41C): Interrupt Priority (4 IRQs per register, byte-packed)
/// - VTOR (0xE000ED08): Vector Table Offset Register
/// - AIRCR (0xE000ED0C): Application Interrupt and Reset Control (stub)
/// - SCR (0xE000ED10): System Control Register (stub)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Nvic<const N: usize> {
    enabled: u32,
    pending: u32,
    pub(super) sevonpend: bool,
    pub(super) event: bool,
    active: u32,
    // A whole-NVIC restore can drop latches without a clear call, so any
    // future restore path must set this conservatively.
    latch_dropped: bool,
    #[serde(with = "mimop::state::array")]
    priority: [u8; N], // 2-bit priority per IRQ (stored in upper 2 bits of byte)
    vtor: u32,
}

impl<const N: usize> Default for Nvic<N> {
    fn default() -> Self {
        Self {
            enabled: 0,
            pending: 0,
            sevonpend: false,
            event: false,
            active: 0,
            latch_dropped: false,
            priority: [0; N],
            vtor: 0,
        }
    }
}

impl<const N: usize> Nvic<N> {
    const IRQ_MASK: u32 = {
        assert!(N >= 1 && N <= 32);
        u32::MAX >> (32 - N)
    };
    pub fn new() -> Self {
        Self::default()
    }

    // --- State accessors (used by snapshot) ---

    /// Returns the enabled IRQ bitmask.
    pub fn enabled(&self) -> u32 {
        self.enabled
    }

    /// Returns the pending IRQ bitmask.
    pub fn pending(&self) -> u32 {
        self.pending
    }

    /// Returns the active IRQ bitmask.
    pub fn active(&self) -> u32 {
        self.active
    }

    /// Whether a pending or active latch was dropped since the last clear.
    /// Owners of level-sensitive IRQ lines must resettle while this is true,
    /// even when the NVIC was changed directly through its public API.
    pub fn latch_dropped(&self) -> bool {
        self.latch_dropped
    }

    /// Acknowledge that level-sensitive IRQ owners have resettled their lines.
    pub fn clear_latch_dropped(&mut self) {
        self.latch_dropped = false;
    }

    // --- Programmatic API (used by peripherals) ---

    /// Set an IRQ pending (called by peripherals when they want to interrupt).
    pub fn set_pending(&mut self, irq: u8) {
        if (irq as usize) < N {
            self.pend(1 << irq);
        }
    }

    fn pend(&mut self, mask: u32) {
        if self.sevonpend && mask & !self.pending != 0 {
            self.event = true;
        }
        self.pending |= mask;
    }

    /// Clear an IRQ pending bit.
    pub fn clear_pending(&mut self, irq: u8) {
        if (irq as usize) < N {
            let bit = 1 << irq;
            self.latch_dropped |= self.pending & bit != 0;
            self.pending &= !bit;
        }
    }

    /// Set an IRQ active (called during exception entry).
    pub fn set_active(&mut self, irq: u8) {
        if (irq as usize) < N {
            self.active |= 1 << irq;
        }
    }

    /// Clear an IRQ active bit (called during exception return).
    pub fn clear_active(&mut self, irq: u8) {
        if (irq as usize) < N {
            let bit = 1 << irq;
            self.latch_dropped |= self.active & bit != 0;
            self.active &= !bit;
        }
    }

    /// Check if an IRQ is currently active (handler is executing).
    pub fn is_active(&self, irq: u8) -> bool {
        if (irq as usize) < N {
            self.active & (1 << irq) != 0
        } else {
            false
        }
    }

    /// Get the priority of an IRQ (0-3, lower = higher priority).
    pub fn irq_priority(&self, irq: u8) -> u8 {
        if (irq as usize) < N {
            self.priority[irq as usize] >> 6
        } else {
            0xFF
        }
    }

    /// Compute the current execution priority from active exception state.
    /// Returns the priority of the highest-priority (lowest numeric value) active
    /// exception, or 256 if no exception is active (Thread mode).
    pub fn execution_priority(&self) -> u16 {
        let mut active = self.active & Self::IRQ_MASK;
        if active == 0 {
            return 256;
        }
        let mut min_prio: u16 = 256;
        while active != 0 {
            let irq = active.trailing_zeros() as u8;
            let prio = self.irq_priority(irq) as u16;
            if prio < min_prio {
                min_prio = prio;
            }
            active &= !(1 << irq);
        }
        min_prio
    }

    /// Check if any enabled IRQ is pending and would preempt at the given priority,
    /// ignoring PRIMASK. Used for WFE wake-up (ARMv6-M B1.5.2: wake on pending IRQ
    /// regardless of PRIMASK).
    pub fn has_actionable_irq(&self, current_priority: u16) -> bool {
        self.highest_pending_irq(false, current_priority).is_some()
    }

    /// Find the highest-priority pending & enabled IRQ that can preempt.
    /// Returns `Some((irq_number, priority))` or `None`.
    /// `current_priority` is the priority of the currently-executing exception
    /// (use 256 for thread mode = lowest possible).
    pub fn highest_pending_irq(&self, primask: bool, current_priority: u16) -> Option<(u8, u8)> {
        if primask {
            return None;
        }

        let actionable = self.pending & self.enabled & !self.active & Self::IRQ_MASK;
        if actionable == 0 {
            return None;
        }

        let mut best_irq: Option<(u8, u8)> = None;
        for irq in 0..N as u8 {
            if actionable & (1 << irq) != 0 {
                let prio = self.irq_priority(irq);
                if (prio as u16) < current_priority {
                    match best_irq {
                        None => best_irq = Some((irq, prio)),
                        Some((_, best_prio)) => {
                            if prio < best_prio {
                                best_irq = Some((irq, prio));
                            }
                            // Same priority: lower IRQ number wins (already iterating in order)
                        }
                    }
                }
            }
        }
        best_irq
    }

    /// VTOR value.
    pub fn vtor(&self) -> u32 {
        self.vtor
    }

    // --- MMIO register access ---

    /// Read an NVIC/SCB register by PPB address.
    /// Returns `Some(value)` if the address is handled, `None` otherwise.
    pub fn read_reg(&self, address: u32) -> Option<u32> {
        match address {
            0xE000E100 => Some(self.enabled & Self::IRQ_MASK), // ISER
            0xE000E180 => Some(self.enabled & Self::IRQ_MASK), // ICER (reads as enabled)
            0xE000E200 => Some(self.pending & Self::IRQ_MASK), // ISPR
            0xE000E280 => Some(self.pending & Self::IRQ_MASK), // ICPR (reads as pending)
            // IPR0-7 (0xE000E400 - 0xE000E41C)
            addr @ 0xE000E400..=0xE000E41C if (addr & 3) == 0 => {
                let idx = ((addr - 0xE000E400) / 4) as usize;
                let base = idx * 4;
                let mut val = 0u32;
                for i in 0..4 {
                    if base + i < N {
                        val |= (self.priority[base + i] as u32) << (i * 8);
                    }
                }
                Some(val)
            }
            0xE000ED08 => Some(self.vtor), // VTOR
            0xE000ED0C => Some(0),         // AIRCR (stub)
            0xE000ED10 => Some(0),         // SCR (stub)
            _ => None,
        }
    }

    /// Write an NVIC/SCB register by PPB address.
    /// Returns `true` if the address was handled.
    pub fn write_reg(&mut self, address: u32, value: u32) -> bool {
        match address {
            0xE000E100 => {
                // ISER: bits written as 1 enable the corresponding IRQ
                self.enabled |= value & Self::IRQ_MASK;
                true
            }
            0xE000E180 => {
                // ICER: bits written as 1 disable the corresponding IRQ
                self.enabled &= !(value & Self::IRQ_MASK);
                true
            }
            0xE000E200 => {
                // ISPR: bits written as 1 set pending
                self.pend(value & Self::IRQ_MASK);
                true
            }
            0xE000E280 => {
                // ICPR: bits written as 1 clear pending
                let bits = value & Self::IRQ_MASK;
                self.latch_dropped |= self.pending & bits != 0;
                self.pending &= !bits;
                true
            }
            addr @ 0xE000E400..=0xE000E41C if (addr & 3) == 0 => {
                let idx = ((addr - 0xE000E400) / 4) as usize;
                let base = idx * 4;
                for i in 0..4 {
                    if base + i < N {
                        // Only upper 2 bits are implemented on M0+
                        self.priority[base + i] = ((value >> (i * 8)) & 0xC0) as u8;
                    }
                }
                true
            }
            0xE000ED08 => {
                // VTOR: must be 256-byte aligned
                self.vtor = value & !0xFF;
                true
            }
            0xE000ED0C => true, // AIRCR (stub, accept writes)
            0xE000ED10 => true, // SCR (stub, accept writes)
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Nvic as GenericNvic;

    type Nvic = GenericNvic<26>;

    #[test]
    fn default_state() {
        let nvic = Nvic::new();
        assert_eq!(nvic.enabled, 0);
        assert_eq!(nvic.pending, 0);
        assert_eq!(nvic.vtor(), 0);
    }

    #[test]
    fn latch_drop_tracks_pending_and_active_clears() {
        let mut nvic = Nvic::new();
        nvic.set_pending(15);
        nvic.set_active(15);
        nvic.write_reg(0xE000E100, 1 << 15); // ISER
        nvic.write_reg(0xE000E180, 1 << 15); // ICER
        assert!(!nvic.latch_dropped());

        nvic.clear_pending(15);
        assert!(nvic.latch_dropped());
        nvic.clear_latch_dropped();
        assert!(!nvic.latch_dropped());

        nvic.clear_active(15);
        assert!(nvic.latch_dropped());
        nvic.clear_latch_dropped();
        nvic.set_pending(15);
        assert!(!nvic.latch_dropped());
        nvic.write_reg(0xE000E280, 1 << 15); // ICPR
        assert!(nvic.latch_dropped());
        nvic.clear_latch_dropped();
        assert!(!nvic.latch_dropped());
    }

    #[test]
    fn enable_and_pending() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 1 << 5); // enable IRQ5
        assert_eq!(nvic.read_reg(0xE000E100), Some(1 << 5));

        nvic.set_pending(5);
        assert_eq!(nvic.read_reg(0xE000E200), Some(1 << 5));

        // Should be highest pending
        let result = nvic.highest_pending_irq(false, 256);
        assert_eq!(result, Some((5, 0)));
    }

    #[test]
    fn disable_prevents_firing() {
        let mut nvic = Nvic::new();
        nvic.set_pending(5);
        // Not enabled — should not fire
        assert_eq!(nvic.highest_pending_irq(false, 256), None);
    }

    #[test]
    fn primask_blocks() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 1 << 5);
        nvic.set_pending(5);
        assert_eq!(nvic.highest_pending_irq(true, 256), None);
    }

    #[test]
    fn priority_ordering() {
        let mut nvic = Nvic::new();
        // Enable IRQ0 and IRQ1
        nvic.write_reg(0xE000E100, 0x03);
        // IRQ0 priority = 3 (0xC0), IRQ1 priority = 1 (0x40)
        nvic.write_reg(0xE000E400, 0x40C0); // byte0=0xC0(IRQ0), byte1=0x40(IRQ1)

        nvic.set_pending(0);
        nvic.set_pending(1);

        // IRQ1 should win (lower priority value = higher priority)
        let result = nvic.highest_pending_irq(false, 256);
        assert_eq!(result, Some((1, 1)));
    }

    #[test]
    fn same_priority_lower_irq_wins() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 0x06); // enable IRQ1 and IRQ2
        nvic.set_pending(1);
        nvic.set_pending(2);
        // Both have default priority 0
        let result = nvic.highest_pending_irq(false, 256);
        assert_eq!(result, Some((1, 0))); // IRQ1 wins (lower number)
    }

    #[test]
    fn current_priority_blocks() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 1);
        nvic.set_pending(0);
        // Current priority is 0 (same as IRQ0's priority) — should not preempt
        assert_eq!(nvic.highest_pending_irq(false, 0), None);
    }

    #[test]
    fn icer_disables() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 0xFF); // enable IRQ0-7
        nvic.write_reg(0xE000E180, 0x0F); // disable IRQ0-3
        assert_eq!(nvic.read_reg(0xE000E100), Some(0xF0));
    }

    #[test]
    fn vtor_alignment() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000ED08, 0x20000100);
        assert_eq!(nvic.vtor(), 0x20000100);

        // Unaligned value gets masked
        nvic.write_reg(0xE000ED08, 0x20000142);
        assert_eq!(nvic.vtor(), 0x20000100);
    }

    #[test]
    fn priority_read_write() {
        let mut nvic = Nvic::new();
        // Write priority for IRQ0-3
        nvic.write_reg(0xE000E400, 0xC0804000);
        assert_eq!(nvic.irq_priority(0), 0); // 0x00 >> 6 = 0
        assert_eq!(nvic.irq_priority(1), 1); // 0x40 >> 6 = 1
        assert_eq!(nvic.irq_priority(2), 2); // 0x80 >> 6 = 2
        assert_eq!(nvic.irq_priority(3), 3); // 0xC0 >> 6 = 3

        // Read back
        assert_eq!(nvic.read_reg(0xE000E400), Some(0xC0804000));
    }

    #[test]
    fn execution_priority_no_active() {
        let nvic = Nvic::new();
        assert_eq!(nvic.execution_priority(), 256);
    }

    #[test]
    fn execution_priority_single_active() {
        let mut nvic = Nvic::new();
        // IRQ0 with priority 2 (0x80)
        nvic.write_reg(0xE000E400, 0x80);
        nvic.set_active(0);
        assert_eq!(nvic.execution_priority(), 2);
    }

    #[test]
    fn execution_priority_multiple_active() {
        let mut nvic = Nvic::new();
        // IRQ0 priority 3 (0xC0), IRQ1 priority 1 (0x40)
        nvic.write_reg(0xE000E400, 0x40C0);
        nvic.set_active(0);
        nvic.set_active(1);
        // Should return minimum priority (1)
        assert_eq!(nvic.execution_priority(), 1);
    }

    #[test]
    fn active_blocks_re_entry() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 1); // enable IRQ0
        nvic.set_pending(0);
        nvic.set_active(0);
        // Active IRQ should not fire again
        assert_eq!(nvic.highest_pending_irq(false, 256), None);
    }

    /// Inside a Handler running an IRQ of priority P, a new pending IRQ of
    /// *strictly higher* priority (numerically lower) must preempt; same or
    /// lower priority must not. Mirrors ARMv6-M B1.5.5 prioritization.
    #[test]
    fn nested_preempt_only_when_strictly_higher_priority() {
        let mut nvic = Nvic::new();
        // Enable IRQ0, IRQ1, IRQ2
        nvic.write_reg(0xE000E100, 0x07);
        // IRQ0=prio2 (0x80), IRQ1=prio2 (0x80), IRQ2=prio0 (0x00)
        nvic.write_reg(0xE000E400, 0x008080);
        // IRQ0 currently active (handler running, priority 2)
        nvic.set_active(0);
        let cur = nvic.execution_priority();
        assert_eq!(cur, 2);

        // Same-priority IRQ1 pending: must NOT preempt.
        nvic.set_pending(1);
        assert_eq!(
            nvic.highest_pending_irq(false, cur),
            None,
            "same-priority IRQ must not preempt"
        );

        // Higher-priority IRQ2 pending: must preempt.
        nvic.set_pending(2);
        assert_eq!(
            nvic.highest_pending_irq(false, cur),
            Some((2, 0)),
            "strictly-higher-priority IRQ must preempt"
        );
    }

    /// PRIMASK blocks all IRQ dispatch even while a Handler is running.
    /// `has_actionable_irq` (used for WFE wake) must still report the pending
    /// IRQ — ARMv6-M B1.5.2: WFE wake ignores PRIMASK.
    #[test]
    fn primask_blocks_in_handler_but_wfe_wake_still_sees_pending() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 0x03); // enable IRQ0, IRQ1
        // IRQ0=prio2 (0x80), IRQ1=prio0 (0x00)
        nvic.write_reg(0xE000E400, 0x0080);
        nvic.set_active(0); // in IRQ0 handler
        nvic.set_pending(1); // higher-priority IRQ1 pending

        let cur = nvic.execution_priority();
        // PRIMASK set: dispatch blocked
        assert_eq!(nvic.highest_pending_irq(true, cur), None);
        // WFE wake (ignores PRIMASK): still actionable
        assert!(nvic.has_actionable_irq(cur));
    }

    /// Thread-mode execution priority must be 256 (lowest), so ANY enabled+pending
    /// IRQ of any priority can fire. Verifies the documented sentinel value.
    #[test]
    fn thread_mode_execution_priority_is_lowest() {
        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000E100, 1);
        // Priority 3 (lowest user priority)
        nvic.write_reg(0xE000E400, 0xC0);
        nvic.set_pending(0);
        // Thread mode (no active) → execution_priority returns 256
        assert_eq!(nvic.execution_priority(), 256);
        // Any priority < 256 means dispatch is allowed
        assert_eq!(nvic.highest_pending_irq(false, 256), Some((0, 3)));
    }

    /// Two nested handlers: execution_priority must reflect the *minimum* (highest)
    /// of all active exception priorities, so the outer handler's priority does
    /// not re-permit preemption after the inner higher-priority one returns.
    /// Once the inner clears its active bit, the outer priority takes over again.
    #[test]
    fn execution_priority_falls_back_to_outer_after_inner_clears() {
        let mut nvic = Nvic::new();
        // IRQ0 prio 2, IRQ1 prio 0
        nvic.write_reg(0xE000E400, 0x0080);
        nvic.set_active(0); // outer
        nvic.set_active(1); // inner (preempted)
        assert_eq!(nvic.execution_priority(), 0); // inner dominates

        // Inner returns → its active bit cleared
        nvic.clear_active(1);
        assert_eq!(nvic.execution_priority(), 2); // outer takes over

        // Outer returns → back to Thread sentinel
        nvic.clear_active(0);
        assert_eq!(nvic.execution_priority(), 256);
    }
}
