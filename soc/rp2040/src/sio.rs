pub use mimop_rp_common::gpio::GpioState;
use mimop_rp_common::interp::{Interp, Shift};

/// Per-core hardware divider state.
///
/// On real RP2040, each core has its own independent HW divider in SIO.
/// This allows both cores to perform division without saving/restoring state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct HwDivider {
    udividend: u32,
    udivisor: u32,
    sdividend: u32,
    sdivisor: u32,
    quotient: u32,
    remainder: u32,
    dirty: bool,
}

impl HwDivider {
    fn compute_unsigned(&mut self) {
        let (n, d) = (self.udividend, self.udivisor);
        self.quotient = n.checked_div(d).unwrap_or(u32::MAX);
        self.remainder = n.checked_rem(d).unwrap_or(n);
        self.dirty = false;
    }

    fn compute_signed(&mut self) {
        let dividend = self.sdividend as i32;
        let divisor = self.sdivisor as i32;
        if divisor == 0 {
            self.quotient = 0xFFFFFFFF;
            self.remainder = self.sdividend;
        } else {
            self.quotient = (dividend.wrapping_div(divisor)) as u32;
            self.remainder = (dividend.wrapping_rem(divisor)) as u32;
        }
        self.dirty = false;
    }
}

/// Inter-core FIFO for SIO.
///
/// Two independent 8-entry FIFOs: core0→core1 and core1→core0.
/// FIFO_WR pushes to the OTHER core's RX FIFO.
/// FIFO_RD pops from OWN RX FIFO.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct InterCoreFifo {
    /// core0→core1 direction (core 0 writes, core 1 reads)
    fifo_0to1: std::collections::VecDeque<u32>,
    /// core1→core0 direction (core 1 writes, core 0 reads)
    fifo_1to0: std::collections::VecDeque<u32>,
    /// Write overflow flag per core (set when push to full FIFO)
    wof: [bool; 2],
    /// Read overflow (underflow) error flag per core (set when pop from empty FIFO)
    roe: [bool; 2],
    /// IRQ 15/16 line levels, derived from each core's VLD | WOF | ROE.
    // Cache: FIFO contents and sticky flags determine the IRQ line levels.
    #[serde(skip)]
    irq_lines: u8,
    /// A FIFO mutation or system-routed state change requires an IRQ pass.
    settle_needed: bool,
}

/// RP2040 datasheet §2.3.1.4: each inter-processor FIFO is 32 bits wide and
/// eight entries deep (RP2350 halves this to four).
const FIFO_CAPACITY: usize = 8;

impl InterCoreFifo {
    /// A saved FIFO cannot exceed its hardware depth.
    pub fn valid_saved_state(&self) -> bool {
        self.fifo_0to1.len() <= FIFO_CAPACITY && self.fifo_1to0.len() <= FIFO_CAPACITY
    }

    /// Rebuild the line cache while preserving the pending settle latch.
    pub fn restore_caches(&mut self) {
        self.irq_lines = self.recompute_irq_lines();
    }

    /// Cached VLD | WOF | ROE levels: bit 0 is IRQ 15, bit 1 is IRQ 16.
    /// Every FIFO mutation recomputes these levels.
    pub fn irq_lines(&self) -> u8 {
        self.irq_lines
    }

    /// Whether IRQ 15/16 must be resettled against both NVICs.
    /// FIFO mutations and system-routed state changes set this. NVIC latch
    /// drops are tracked by the NVIC itself.
    pub fn settle_needed(&self) -> bool {
        self.settle_needed
    }

    /// Request a settle after system-routed PPB writes, exception transitions,
    /// core 1 launch, or PSM/core resets change IRQ routing state.
    pub fn mark_settle_needed(&mut self) {
        self.settle_needed = true;
    }

    /// A settle clears this only after both NVICs have seen the cached levels.
    pub fn clear_settle_needed(&mut self) {
        self.settle_needed = false;
    }

    fn recompute_irq_lines(&self) -> u8 {
        u8::from(!self.fifo_1to0.is_empty() || self.wof[0] || self.roe[0])
            | (u8::from(!self.fifo_0to1.is_empty() || self.wof[1] || self.roe[1]) << 1)
    }

    fn refresh_irq_lines(&mut self) {
        self.irq_lines = self.recompute_irq_lines();
        self.settle_needed = true;
    }

    /// Check the cached levels against VLD | WOF | ROE after a FIFO mutation.
    /// Debug ticks without a settle request also check that settling is inert.
    pub fn assert_irq_lines_consistent(&self) {
        debug_assert_eq!(self.irq_lines, self.recompute_irq_lines());
    }

    /// Read FIFO_ST register for the given core.
    /// bit 0 (VLD): own RX FIFO is non-empty
    /// bit 1 (RDY): other core's RX FIFO is not full (can push)
    /// bit 2 (WOF): write overflow flag (sticky, cleared by any FIFO_ST write)
    /// bit 3 (ROE): read underflow error flag (sticky, cleared by any FIFO_ST write)
    fn read_st(&self, core_id: u32) -> u32 {
        let (rx_fifo, tx_fifo) = match core_id {
            0 => (&self.fifo_1to0, &self.fifo_0to1),
            _ => (&self.fifo_0to1, &self.fifo_1to0),
        };
        let vld = if !rx_fifo.is_empty() { 1 } else { 0 };
        let rdy = if tx_fifo.len() < FIFO_CAPACITY { 2 } else { 0 };
        let wof = if self.wof[core_id as usize] { 4 } else { 0 };
        let roe = if self.roe[core_id as usize] { 8 } else { 0 };
        vld | rdy | wof | roe
    }

    /// Peek at front of own RX FIFO without popping.
    pub fn peek_rd(&self, core_id: u32) -> Option<u32> {
        let rx_fifo = match core_id {
            0 => &self.fifo_1to0,
            _ => &self.fifo_0to1,
        };
        rx_fifo.front().copied()
    }

    /// Pop from own RX FIFO. Returns 0 and sets ROE if empty.
    fn read_rd(&mut self, core_id: u32) -> u32 {
        let rx_fifo = match core_id {
            0 => &mut self.fifo_1to0,
            _ => &mut self.fifo_0to1,
        };
        let value = match rx_fifo.pop_front() {
            Some(val) => val,
            None => {
                self.roe[core_id as usize] = true;
                0
            }
        };
        self.refresh_irq_lines();
        value
    }

    /// Push to OTHER core's RX FIFO. Sets WOF if full.
    /// Returns true if the push succeeded (FIFO was not full).
    fn write_wr(&mut self, core_id: u32, value: u32) -> bool {
        let tx_fifo = match core_id {
            0 => &mut self.fifo_0to1,
            _ => &mut self.fifo_1to0,
        };
        let pushed = if tx_fifo.len() >= FIFO_CAPACITY {
            self.wof[core_id as usize] = true;
            false
        } else {
            tx_fifo.push_back(value);
            true
        };
        self.refresh_irq_lines();
        pushed
    }

    /// RP2040 §2.3.1.4: any FIFO_ST write clears both sticky error flags.
    fn write_st(&mut self, core_id: u32) {
        self.wof[core_id as usize] = false;
        self.roe[core_id as usize] = false;
        self.refresh_irq_lines();
    }

    /// Pop the oldest RX value without setting ROE on empty; refresh the
    /// cached IRQ levels and request a settle for either affected line.
    pub fn pop_front_rx(&mut self, core_id: u32) -> Option<u32> {
        let value = match core_id {
            0 => self.fifo_1to0.pop_front(),
            _ => self.fifo_0to1.pop_front(),
        };
        self.refresh_irq_lines();
        value
    }

    /// Pop the last-pushed value from the given core's RX FIFO (reverse of push).
    /// Used by boot protocol to intercept values before Core 1 is running.
    pub fn pop_back_rx(&mut self, core_id: u32) -> Option<u32> {
        let value = match core_id {
            0 => self.fifo_1to0.pop_back(),
            _ => self.fifo_0to1.pop_back(),
        };
        self.refresh_irq_lines();
        value
    }

    /// Push a value directly into the given core's RX FIFO.
    /// Used by boot protocol to inject echo responses.
    ///
    /// Never grows the FIFO past `FIFO_CAPACITY`: a push into a full FIFO
    /// is dropped. The real core1 ROM would block on its FIFO write until
    /// core 0 pops; firmware that floods FIFO_WR while core 1 is dormant can
    /// reach this state, so it must not overflow the modelled FIFO.
    pub fn push_rx(&mut self, core_id: u32, value: u32) {
        let rx = match core_id {
            0 => &mut self.fifo_1to0,
            _ => &mut self.fifo_0to1,
        };
        if rx.len() < FIFO_CAPACITY {
            rx.push_back(value);
        }
        self.refresh_irq_lines();
    }

    /// Drain all entries from the given core's RX FIFO.
    pub fn drain_rx(&mut self, core_id: u32) {
        match core_id {
            0 => self.fifo_1to0.clear(),
            _ => self.fifo_0to1.clear(),
        }
        self.refresh_irq_lines();
    }
}

/// Effect produced by a SIO register write.
///
/// SIO writes can have side effects beyond the register update itself.
/// This enum makes those effects explicit so the caller (SystemBus / system)
/// can handle them appropriately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SioWriteEffect {
    /// No external side effect.
    None,
    /// A GPIO output or output-enable register was modified.
    /// Caller should mark GPIO dirty so `resolve_gpio()` runs.
    GpioDirty,
    /// A FIFO push succeeded, triggering a SEV-like event on the target core.
    FifoEvent { target_core: u32 },
}

/// SIO (Single-cycle I/O) block for RP2040.
///
/// Decoded outside the bus fabric (per DESIGN.md §6.4), accessed at 0xD0000000.
/// Each core has its own view (CPUID differs, HW divider is per-core).
///
/// Implemented registers:
/// - CPUID (0x000): Core identification (0 or 1)
/// - GPIO_IN (0x004): Input values for GPIO pins
/// - GPIO_OUT/SET/CLR/XOR (0x010/0x014/0x018/0x01C)
/// - GPIO_OE/SET/CLR/XOR (0x020/0x024/0x028/0x02C)
/// - HW divider (per-core): DIV_UDIVIDEND (0x060), DIV_UDIVISOR (0x064),
///   DIV_SDIVIDEND (0x068), DIV_SDIVISOR (0x06C),
///   DIV_QUOTIENT (0x070), DIV_REMAINDER (0x074),
///   DIV_CSR (0x078)
/// - Interpolators INTERP0 and INTERP1 (per-core, 0x080-0x0FC)
/// - SPINLOCK_ST (0x05C): Bitmask of held spinlocks (read-only)
/// - Spinlocks: SPINLOCK0-31 (0x100-0x17C)
///   Read: acquire (returns non-zero if acquired, 0 if already locked)
///   Write: release (any write releases the lock)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Sio {
    pub gpio: GpioState,
    /// Latched QSPI input pins, refreshed when their observable sources change.
    pub(crate) gpio_hi_in: u32,
    pub(crate) gpio_hi: GpioState,
    /// Per-core HW divider state (core 0 and core 1 have independent dividers).
    divider: [HwDivider; 2],
    interp: [[Interp; 2]; 2],
    /// Inter-core FIFO for core-to-core communication.
    pub fifo: InterCoreFifo,
    // Spinlocks: bit N = 1 means lock N is held (shared between cores)
    spinlocks: u32,
}

impl Default for Sio {
    fn default() -> Self {
        Self {
            gpio: GpioState::new(),
            gpio_hi_in: 2,
            gpio_hi: GpioState::new(),
            divider: Default::default(),
            interp: Default::default(),
            fifo: InterCoreFifo::default(),
            spinlocks: 0,
        }
    }
}

impl Sio {
    // Out of line: the FIFO, GPIO and spinlock accesses share the callers and are hot.
    #[inline(never)]
    fn interp_read(&mut self, core_id: u32, offset: u32) -> u32 {
        self.interp[core_id as usize][((offset >> 6) & 1) as usize].read(offset, Shift::Logical)
    }

    #[inline(never)]
    fn interp_write(&mut self, core_id: u32, offset: u32, value: u32) {
        self.interp[core_id as usize][((offset >> 6) & 1) as usize].write(offset, value);
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Non-destructive debug read. Does not pop FIFO or acquire spinlocks.
    pub fn debug_read(&self, core_id: u32, offset: u32) -> u32 {
        debug_assert!(core_id <= 1, "core_id must be 0 or 1, got {}", core_id);
        let div = &self.divider[core_id as usize];
        match offset {
            0x000 => core_id,
            0x004 => self.gpio.input(),
            0x030 => self.gpio_hi.out(),
            0x040 => self.gpio_hi.oe(),
            0x008 => self.gpio_hi_in,
            0x010 => self.gpio.out(),
            0x020 => self.gpio.oe(),
            0x060 => div.udividend,
            0x064 => div.udivisor,
            0x068 => div.sdividend,
            0x06C => div.sdivisor,
            0x070 => div.quotient,
            0x074 => div.remainder,
            0x050 => self.fifo.read_st(core_id),
            0x058 => self.fifo.peek_rd(core_id).unwrap_or(0), // peek, no pop
            0x05C => self.spinlocks,
            0x078 => 1 | if div.dirty { 2 } else { 0 },
            0x080..=0x0ff => self.interp[core_id as usize][((offset >> 6) & 1) as usize]
                .peek(offset, Shift::Logical),
            // Spinlock debug reads: return held state without acquiring.
            // 0 = free, mask = held by someone. Note: normal read semantics
            // are different (read = acquire attempt, 0 = failed, mask = success).
            offset @ 0x100..=0x17C if (offset & 3) == 0 => {
                let lock_num = (offset - 0x100) / 4;
                self.spinlocks & (1u32 << lock_num)
            }
            _ => 0,
        }
    }

    /// Read a SIO register. `core_id` is 0 or 1.
    /// `offset` is relative to SIO base (0xD0000000).
    /// Takes `&mut self` because spinlock reads have side effects (acquire).
    pub fn read(&mut self, core_id: u32, offset: u32) -> u32 {
        debug_assert!(core_id <= 1, "core_id must be 0 or 1, got {}", core_id);
        let div = &self.divider[core_id as usize];
        match offset {
            0x000 => core_id,           // CPUID
            0x004 => self.gpio.input(), // GPIO_IN
            0x030 => self.gpio_hi.out(),
            0x040 => self.gpio_hi.oe(),
            0x008 => self.gpio_hi_in, // GPIO_HI_IN
            0x010 => self.gpio.out(), // GPIO_OUT
            0x020 => self.gpio.oe(),  // GPIO_OE
            // HW divider results (per-core)
            0x060 => div.udividend,
            0x064 => div.udivisor,
            0x068 => div.sdividend,
            0x06C => div.sdivisor,
            0x070 => div.quotient,
            0x074 => div.remainder,
            // Inter-core FIFO
            0x050 => self.fifo.read_st(core_id), // FIFO_ST
            0x058 => self.fifo.read_rd(core_id), // FIFO_RD (pops from own RX)
            0x05C => self.spinlocks,             // SPINLOCK_ST: bitmask of all held locks
            0x078 => {
                // DIV_CSR: bit 0 = READY (always 1, single-cycle),
                //          bit 1 = DIRTY
                1 | if div.dirty { 2 } else { 0 }
            }
            0x080..=0x0ff => self.interp_read(core_id, offset),
            // Spinlocks (0x100-0x17C): read = attempt acquire
            offset @ 0x100..=0x17C if (offset & 3) == 0 => {
                let lock_num = (offset - 0x100) / 4;
                let mask = 1u32 << lock_num;
                if self.spinlocks & mask == 0 {
                    // Lock was free — acquire it, return non-zero
                    self.spinlocks |= mask;
                    mask
                } else {
                    // Already locked — return 0 (failed to acquire)
                    0
                }
            }
            _ => 0,
        }
    }

    /// Write a SIO register. `core_id` selects the per-core HW divider.
    /// Returns the effect of the write so the caller can handle side effects.
    pub fn write(&mut self, core_id: u32, offset: u32, value: u32) -> SioWriteEffect {
        debug_assert!(core_id <= 1, "core_id must be 0 or 1, got {}", core_id);
        match offset {
            0x010 => {
                self.gpio.set_out(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OUT
            0x014 => {
                self.gpio.set_out_bits(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OUT_SET
            0x018 => {
                self.gpio.clr_out_bits(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OUT_CLR
            0x01C => {
                self.gpio.xor_out_bits(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OUT_XOR
            0x020 => {
                self.gpio.set_oe(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OE
            0x024 => {
                self.gpio.set_oe_bits(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OE_SET
            0x028 => {
                self.gpio.clr_oe_bits(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OE_CLR
            0x02C => {
                self.gpio.xor_oe_bits(value);
                return SioWriteEffect::GpioDirty;
            } // GPIO_OE_XOR
            0x030 => self.gpio_hi.set_out(value & 63),
            0x034 => self.gpio_hi.set_out_bits(value & 63),
            0x038 => self.gpio_hi.clr_out_bits(value & 63),
            0x03c => self.gpio_hi.xor_out_bits(value & 63),
            0x040 => self.gpio_hi.set_oe(value & 63),
            0x044 => self.gpio_hi.set_oe_bits(value & 63),
            0x048 => self.gpio_hi.clr_oe_bits(value & 63),
            0x04c => self.gpio_hi.xor_oe_bits(value & 63),
            // Inter-core FIFO
            0x050 => {
                self.fifo.write_st(core_id); // FIFO_ST
            }
            0x054 => {
                if self.fifo.write_wr(core_id, value) {
                    // Successful push triggers SEV-like event on receiving core
                    let target = if core_id == 0 { 1 } else { 0 };
                    return SioWriteEffect::FifoEvent {
                        target_core: target,
                    };
                }
            }
            0x060 => {
                let div = &mut self.divider[core_id as usize];
                div.udividend = value;
                div.dirty = true;
            }
            0x064 => {
                let div = &mut self.divider[core_id as usize];
                div.udivisor = value;
                div.dirty = true;
                div.compute_unsigned();
            }
            0x068 => {
                let div = &mut self.divider[core_id as usize];
                div.sdividend = value;
                div.dirty = true;
            }
            0x06C => {
                let div = &mut self.divider[core_id as usize];
                div.sdivisor = value;
                div.dirty = true;
                div.compute_signed();
            }
            0x070 => {
                let div = &mut self.divider[core_id as usize];
                div.quotient = value;
                div.dirty = false;
            }
            0x074 => {
                let div = &mut self.divider[core_id as usize];
                div.remainder = value;
                div.dirty = false;
            }
            0x080..=0x0ff => self.interp_write(core_id, offset, value),
            // Spinlocks (0x100-0x17C): any write releases the lock
            offset @ 0x100..=0x17C if (offset & 3) == 0 => {
                let lock_num = (offset - 0x100) / 4;
                self.spinlocks &= !(1u32 << lock_num);
            }
            _ => {}
        }
        SioWriteEffect::None
    }
}

impl mimop::state::RestoreState for InterCoreFifo {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "InterCoreFifo state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    // === GpioState tests ===

    #[test]
    fn gpio_state_new_is_all_zero() {
        let gpio = GpioState::new();
        assert_eq!(gpio.out(), 0);
        assert_eq!(gpio.oe(), 0);
        assert_eq!(gpio.input(), 0);
    }

    #[test]
    fn gpio_state_pin_accessors() {
        let mut gpio = GpioState::new();
        gpio.set_out(1 << 25);
        gpio.set_oe((1 << 25) | (1 << 16));
        gpio.set_input(1 << 2);

        assert!(gpio.pin_out(25));
        assert!(!gpio.pin_out(16));
        assert!(gpio.pin_oe(25));
        assert!(gpio.pin_oe(16));
        assert!(!gpio.pin_oe(0));
        assert!(gpio.pin_in(2));
        assert!(!gpio.pin_in(3));
    }

    #[test]
    fn gpio_state_pin_accessors_boundary() {
        let mut gpio = GpioState::new();
        gpio.set_out(1 << 0 | 1 << 29); // RP2040 has GPIO0-29
        assert!(gpio.pin_out(0));
        assert!(gpio.pin_out(29));
        assert!(!gpio.pin_out(30));
    }

    #[test]
    fn gpio_state_is_output_high() {
        let mut gpio = GpioState::new();
        // pin 25: output enabled + high
        gpio.set_oe(1 << 25);
        gpio.set_out(1 << 25);
        assert!(gpio.is_output_high(25));

        // pin 16: output enabled but low
        gpio.set_oe_bits(1 << 16);
        assert!(!gpio.is_output_high(16));

        // pin 0: not output enabled, even if out bit is set
        gpio.set_out_bits(1 << 0);
        assert!(!gpio.is_output_high(0));
    }

    // === Sio with GpioState tests ===

    #[test]
    fn sio_gpio_field_is_gpio_state() {
        let sio = Sio::new();
        assert_eq!(sio.gpio.out(), 0);
        assert_eq!(sio.gpio.oe(), 0);
        assert_eq!(sio.gpio.input(), 0);
    }

    #[test]
    fn sio_gpio_mmio_uses_gpio_state() {
        let mut sio = Sio::new();
        sio.write(0, 0x010, 1 << 25); // GPIO_OUT
        assert!(sio.gpio.pin_out(25));
        sio.write(0, 0x024, 1 << 16); // GPIO_OE_SET
        assert!(sio.gpio.pin_oe(16));
        sio.gpio.set_input(1 << 2);
        assert_eq!(sio.read(0, 0x004), 1 << 2); // GPIO_IN
    }

    #[test]
    fn cpuid() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x000), 0);
        assert_eq!(sio.read(1, 0x000), 1);
    }

    #[test]
    fn gpio_out_set_clr_xor() {
        let mut sio = Sio::new();
        sio.write(0, 0x010, 0xFF00);
        assert_eq!(sio.read(0, 0x010), 0xFF00);

        sio.write(0, 0x014, 0x00FF); // SET
        assert_eq!(sio.read(0, 0x010), 0xFFFF);

        sio.write(0, 0x018, 0x0F0F); // CLR
        assert_eq!(sio.read(0, 0x010), 0xF0F0);

        sio.write(0, 0x01C, 0xFFFF); // XOR
        assert_eq!(sio.read(0, 0x010), 0x0F0F);
    }

    #[test]
    fn gpio_oe_set_clr_xor() {
        let mut sio = Sio::new();
        sio.write(0, 0x020, 0xFFFF);
        assert_eq!(sio.read(0, 0x020), 0xFFFF);

        sio.write(0, 0x028, 0x00FF); // CLR
        assert_eq!(sio.read(0, 0x020), 0xFF00);
    }

    #[test]
    fn unsigned_division() {
        let mut sio = Sio::new();
        sio.write(0, 0x060, 100); // dividend
        sio.write(0, 0x064, 7); // divisor (triggers compute)
        assert_eq!(sio.read(0, 0x070), 14); // quotient
        assert_eq!(sio.read(0, 0x074), 2); // remainder
        // CSR: READY=1, DIRTY=0
        assert_eq!(sio.read(0, 0x078), 1);
    }

    #[test]
    fn signed_division() {
        let mut sio = Sio::new();
        sio.write(0, 0x068, (-100i32) as u32); // dividend
        sio.write(0, 0x06C, 7u32); // divisor
        assert_eq!(sio.read(0, 0x070) as i32, -14); // quotient
        assert_eq!(sio.read(0, 0x074) as i32, -2); // remainder
    }

    #[test]
    fn div_by_zero_unsigned() {
        let mut sio = Sio::new();
        sio.write(0, 0x060, 42);
        sio.write(0, 0x064, 0);
        assert_eq!(sio.read(0, 0x070), 0xFFFFFFFF);
        assert_eq!(sio.read(0, 0x074), 42);
    }

    #[test]
    fn div_by_zero_signed() {
        let mut sio = Sio::new();
        sio.write(0, 0x068, 42);
        sio.write(0, 0x06C, 0);
        assert_eq!(sio.read(0, 0x070), 0xFFFFFFFF);
        assert_eq!(sio.read(0, 0x074), 42);
    }

    #[test]
    fn div_dirty_flag() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x078) & 2, 0); // not dirty
        sio.write(0, 0x060, 10); // write dividend
        assert_eq!(sio.read(0, 0x078) & 2, 2); // dirty
        sio.write(0, 0x064, 3); // write divisor (triggers compute, clears dirty)
        assert_eq!(sio.read(0, 0x078) & 2, 0); // not dirty
    }

    #[test]
    fn spinlock_acquire_and_release() {
        let mut sio = Sio::new();
        // First read acquires the lock (returns non-zero)
        assert_ne!(sio.read(0, 0x100), 0, "first read should acquire lock 0");
        // Second read fails (returns 0, lock already held)
        assert_eq!(sio.read(0, 0x100), 0, "second read should fail (lock held)");
        // Write releases the lock
        sio.write(0, 0x100, 0);
        // Now read should succeed again
        assert_ne!(sio.read(0, 0x100), 0, "read after release should acquire");
    }

    #[test]
    fn spinlock_independent_locks() {
        let mut sio = Sio::new();
        // Acquire lock 0 and lock 31
        assert_ne!(sio.read(0, 0x100), 0); // lock 0
        assert_ne!(sio.read(0, 0x17C), 0); // lock 31
        // Lock 1 should still be free
        assert_ne!(sio.read(0, 0x104), 0); // lock 1
        // Lock 0 still held
        assert_eq!(sio.read(0, 0x100), 0);
        // Release lock 0
        sio.write(0, 0x100, 0);
        assert_ne!(sio.read(0, 0x100), 0); // re-acquire
    }

    #[test]
    fn spinlock_st_reflects_held_locks() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x05C), 0, "no locks held initially");
        sio.read(0, 0x100); // acquire lock 0
        assert_eq!(sio.read(0, 0x05C), 1, "lock 0 held");
        sio.read(0, 0x17C); // acquire lock 31
        assert_eq!(sio.read(0, 0x05C), 1 | (1 << 31), "locks 0 and 31 held");
        sio.write(0, 0x100, 0); // release lock 0
        assert_eq!(sio.read(0, 0x05C), 1 << 31, "only lock 31 held");
    }

    #[test]
    fn div_property_quotient_times_divisor_plus_remainder() {
        let mut sio = Sio::new();
        for dividend in [0u32, 1, 42, 100, 0xFFFFFFFF, 0x80000000] {
            for divisor in [1u32, 2, 3, 7, 100, 0xFFFFFFFF] {
                sio.write(0, 0x060, dividend);
                sio.write(0, 0x064, divisor);
                let q = sio.read(0, 0x070);
                let r = sio.read(0, 0x074);
                assert_eq!(
                    q.wrapping_mul(divisor).wrapping_add(r),
                    dividend,
                    "dividend={}, divisor={}, q={}, r={}",
                    dividend,
                    divisor,
                    q,
                    r
                );
            }
        }
    }

    // === Per-core HW divider tests ===

    #[test]
    fn per_core_divider_independent() {
        let mut sio = Sio::new();
        // Core 0: 100 / 7
        sio.write(0, 0x060, 100);
        sio.write(0, 0x064, 7);
        // Core 1: 200 / 3
        sio.write(1, 0x060, 200);
        sio.write(1, 0x064, 3);
        // Core 0 result unchanged
        assert_eq!(sio.read(0, 0x070), 14, "core 0 quotient");
        assert_eq!(sio.read(0, 0x074), 2, "core 0 remainder");
        // Core 1 result independent
        assert_eq!(sio.read(1, 0x070), 66, "core 1 quotient");
        assert_eq!(sio.read(1, 0x074), 2, "core 1 remainder");
    }

    #[test]
    fn per_core_divider_dirty_flag_independent() {
        let mut sio = Sio::new();
        // Core 0: write dividend (dirty)
        sio.write(0, 0x060, 42);
        assert_eq!(sio.read(0, 0x078) & 2, 2, "core 0 should be dirty");
        assert_eq!(sio.read(1, 0x078) & 2, 0, "core 1 should not be dirty");
    }

    #[test]
    fn spinlocks_shared_between_cores() {
        let mut sio = Sio::new();
        // Core 0 acquires lock 0
        assert_ne!(sio.read(0, 0x100), 0, "core 0 should acquire lock 0");
        // Core 1 fails to acquire same lock
        assert_eq!(
            sio.read(1, 0x100),
            0,
            "core 1 should fail (lock held by core 0)"
        );
        // Core 0 releases
        sio.write(0, 0x100, 0);
        // Core 1 can now acquire
        assert_ne!(sio.read(1, 0x100), 0, "core 1 should acquire after release");
    }

    // === Inter-core FIFO tests ===

    /// A boot-ROM reply into an already full core-0 RX FIFO is dropped
    /// (the real ROM would block), never grows the FIFO or panics: firmware
    /// can flood FIFO_WR while core 1 is dormant without popping.
    #[test]
    fn push_rx_into_full_fifo_is_dropped_not_panicking() {
        let mut sio = Sio::new();
        for v in 0..10u32 {
            sio.fifo.push_rx(0, 100 + v);
        }
        // Only the first FIFO_CAPACITY replies survive, in order.
        for v in 0..FIFO_CAPACITY as u32 {
            assert_eq!(sio.read(0, 0x058), 100 + v);
        }
        assert_eq!(
            sio.read(0, 0x050) & 1,
            0,
            "VLD clear: nothing beyond capacity"
        );
    }

    #[test]
    fn fifo_push_pop_core0_to_core1() {
        let mut sio = Sio::new();
        // Core 0 pushes to core 1
        sio.write(0, 0x054, 42);
        // Core 1 pops
        assert_eq!(sio.read(1, 0x058), 42);
    }

    #[test]
    fn fifo_push_pop_core1_to_core0() {
        let mut sio = Sio::new();
        // Core 1 pushes to core 0
        sio.write(1, 0x054, 99);
        // Core 0 pops
        assert_eq!(sio.read(0, 0x058), 99);
    }

    #[test]
    fn fifo_st_vld_reflects_nonempty() {
        let mut sio = Sio::new();
        // Core 1 RX is empty
        assert_eq!(sio.read(1, 0x050) & 1, 0, "VLD=0 when empty");
        // Core 0 pushes
        sio.write(0, 0x054, 1);
        // Core 1 RX is non-empty
        assert_eq!(sio.read(1, 0x050) & 1, 1, "VLD=1 when non-empty");
        // Pop it
        sio.read(1, 0x058);
        assert_eq!(sio.read(1, 0x050) & 1, 0, "VLD=0 after pop");
    }

    #[test]
    fn fifo_st_rdy_reflects_not_full() {
        assert_eq!(FIFO_CAPACITY, 8, "RP2040 FIFOs are eight entries deep");
        let mut sio = Sio::new();
        // Core 0 can push (core 1 RX not full)
        assert_eq!(sio.read(0, 0x050) & 2, 2, "RDY=1 when not full");
        // Fill core 1 RX FIFO (8 entries on RP2040)
        for i in 0..FIFO_CAPACITY as u32 {
            sio.write(0, 0x054, i);
        }
        // Now full
        assert_eq!(sio.read(0, 0x050) & 2, 0, "RDY=0 when full");
    }

    #[test]
    fn fifo_overflow_sets_wof() {
        let mut sio = Sio::new();
        // Fill FIFO (8 entries on RP2040)
        for i in 0..FIFO_CAPACITY as u32 {
            sio.write(0, 0x054, i);
        }
        assert_eq!(sio.read(0, 0x050) & 4, 0, "WOF=0 before overflow");
        // 9th push overflows
        sio.write(0, 0x054, 999);
        assert_eq!(sio.read(0, 0x050) & 4, 4, "WOF=1 after overflow");
        // Data in FIFO is still the first 8
        for i in 0..FIFO_CAPACITY as u32 {
            assert_eq!(sio.read(1, 0x058), i);
        }
    }

    #[test]
    fn fifo_underflow_sets_roe() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x050) & 8, 0, "ROE=0 before underflow");
        // Read from empty FIFO
        let val = sio.read(0, 0x058);
        assert_eq!(val, 0, "empty FIFO read returns 0");
        assert_eq!(sio.read(0, 0x050) & 8, 8, "ROE=1 after underflow");
    }

    #[test]
    fn fifo_st_write_clears_flags() {
        let mut sio = Sio::new();
        // Trigger ROE
        sio.read(0, 0x058);
        assert_eq!(sio.read(0, 0x050) & 8, 8);
        // Clear ROE by writing 1 to bit 3
        sio.write(0, 0x050, 8);
        assert_eq!(sio.read(0, 0x050) & 8, 0, "ROE cleared");
    }

    #[test]
    fn fifo_st_write_zero_clears_both_errors() {
        let mut sio = Sio::new();
        sio.read(0, 0x058);
        for i in 0..FIFO_CAPACITY as u32 {
            sio.write(0, 0x054, i);
        }
        sio.write(0, 0x054, 99);
        assert_eq!(sio.read(0, 0x050) & 0x0c, 0x0c);
        sio.write(0, 0x050, 0);
        assert_eq!(sio.read(0, 0x050) & 0x0c, 0);
    }

    #[test]
    fn fifo_irq_lines_follow_boot_and_drain_mutations() {
        let mut fifo = InterCoreFifo::default();
        assert_eq!(fifo.irq_lines(), 0);
        fifo.push_rx(1, 1);
        assert_eq!(fifo.irq_lines(), 2);
        assert_eq!(fifo.pop_back_rx(1), Some(1));
        assert_eq!(fifo.irq_lines(), 0);
        fifo.push_rx(0, 2);
        assert_eq!(fifo.irq_lines(), 1);
        fifo.drain_rx(0);
        assert_eq!(fifo.irq_lines(), 0);
        assert!(fifo.write_wr(0, 3));
        assert_eq!(fifo.irq_lines(), 2);
        assert_eq!(fifo.read_rd(1), 3);
        assert_eq!(fifo.irq_lines(), 0);
        fifo.assert_irq_lines_consistent();
    }

    #[test]
    fn fifo_preserves_order() {
        let mut sio = Sio::new();
        sio.write(0, 0x054, 10);
        sio.write(0, 0x054, 20);
        sio.write(0, 0x054, 30);
        assert_eq!(sio.read(1, 0x058), 10);
        assert_eq!(sio.read(1, 0x058), 20);
        assert_eq!(sio.read(1, 0x058), 30);
    }

    #[test]
    fn gpio_shared_between_cores() {
        let mut sio = Sio::new();
        // Core 0 writes GPIO_OUT
        sio.write(0, 0x010, 0xFF);
        // Core 1 reads same value
        assert_eq!(sio.read(1, 0x010), 0xFF, "GPIO_OUT should be shared");
        // Core 1 writes GPIO_OE
        sio.write(1, 0x020, 0x0F);
        // Core 0 reads same value
        assert_eq!(sio.read(0, 0x020), 0x0F, "GPIO_OE should be shared");
    }
}
