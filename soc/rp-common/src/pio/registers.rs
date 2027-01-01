/// PIO register interface (MMIO).
///
/// Maps PIO register offsets to PioBlock operations.
///
/// PIO blocks handle their own +0x1000/+0x2000/+0x3000 SET/CLR/XOR aliases
/// (they are outside the normal APB alias range 0x40000000-0x50200000).
///
/// Reference: RP2040 Datasheet §3.7; RP2350 Datasheet §11.7.
use mimop::time::Tick;

use crate::write_kind::WriteKind;

#[cfg(test)]
use super::block::{PioBlock, PioBlockV1};
use super::block::{PioCore, PioVersion};
use super::execute::GpioPending;
use super::irq::IrqPort;

// ---------------------------------------------------------------------------
// Register offsets
// ---------------------------------------------------------------------------

pub(crate) const CTRL: u32 = 0x000;
const FSTAT: u32 = 0x004;
const FDEBUG: u32 = 0x008;
const FLEVEL: u32 = 0x00C;
const TXF0: u32 = 0x010;
const TXF3: u32 = 0x01C;
const RXF0: u32 = 0x020;
const RXF3: u32 = 0x02C;
const IRQ: u32 = 0x030;
const IRQ_FORCE: u32 = 0x034;
const INPUT_SYNC_BYPASS: u32 = 0x038;
const DBG_PADOUT: u32 = 0x03C;
const DBG_PADOE: u32 = 0x040;
const DBG_CFGINFO: u32 = 0x044;
const INSTR_MEM_BASE: u32 = 0x048;
const INSTR_MEM_END: u32 = 0x0C4; // 0x048 + 31*4 = 0x0C4 (inclusive)
// SM register offsets are `pub(crate)` so PioBlock::sm_snapshot in block.rs
// can use the single source of truth (avoids divergence-on-relocate bugs).
pub(crate) const SM0_BASE: u32 = 0x0C8;
pub(crate) const SM_STRIDE: u32 = 0x18; // 6 registers * 4 bytes
// Per-SM register offsets within the SM block
pub(crate) const SM_CLKDIV: u32 = 0x00;
pub(crate) const SM_EXECCTRL: u32 = 0x04;
pub(crate) const SM_SHIFTCTRL: u32 = 0x08;
const SM_ADDR: u32 = 0x0C;
pub(super) const SM_INSTR: u32 = 0x10;
pub(crate) const SM_PINCTRL: u32 = 0x14;
// The INTR family follows the V1 storage window and GPIOBASE.

impl<V: PioVersion> PioCore<V> {
    /// Common CPU polling registers, shared with the general read decoder.
    #[inline]
    fn read_poll_reg(&self, offset: u32) -> Option<u32> {
        match offset {
            CTRL => Some(self.ctrl()),
            FSTAT => Some(self.read_fstat()),
            FDEBUG => Some(self.fdebug),
            FLEVEL => Some(self.read_flevel()),
            _ => None,
        }
    }

    #[inline]
    pub fn cpu_read(&mut self, offset: u32) -> u32 {
        self.read_poll_reg(offset)
            .unwrap_or_else(|| self.read_reg_mut(offset))
    }

    /// Registers a polling loop may read and `run_until` may fast-forward over:
    /// side-effect free, and changed only by `step` or by bus accesses to this
    /// block (FIFO push/pop, writes).
    pub fn is_poll_register(offset: u32) -> bool {
        matches!(offset, FSTAT | FDEBUG | FLEVEL)
    }

    /// Value of a pollable register (see [`Self::is_poll_register`]), equal to
    /// what `cpu_read(offset)` returns, without side effects.
    #[inline]
    pub fn poll_peek(&self, offset: u32) -> Option<u32> {
        if Self::is_poll_register(offset) {
            self.read_poll_reg(offset)
        } else {
            None
        }
    }

    /// Whether a CPU MMIO access can remain inside a quiet batch window.
    /// FIFO pops/pushes stay local only without PIO IRQ routing; they do not
    /// reschedule SMs. All other reads use the immutable register path.
    pub fn cpu_access_stays_local(&self, offset: u32, is_write: bool) -> bool {
        if is_write {
            (TXF0..=TXF3).contains(&offset)
                && (offset - TXF0).is_multiple_of(4)
                && !self.has_irq_enabled()
        } else {
            !(RXF0..=RXF3).contains(&offset) || !self.has_irq_enabled()
        }
    }

    /// Register offsets are relative to the PIO base.
    pub fn read_reg(&self, offset: u32) -> u32 {
        if let Some(value) = self.read_poll_reg(offset) {
            return value;
        }
        match offset {
            o @ TXF0..=TXF3 => {
                // TXF reads return 0 (write-only on RP2040, reads don't pop).
                // Real hardware: reading TXF is undefined. We return 0.
                let _ = (o - TXF0) / 4;
                0
            }
            RXF0..=RXF3 => {
                // RXF read pops from RX FIFO — requires &mut self.
                // Immutable path returns 0. Use read_reg_mut() for actual pop.
                0
            }
            IRQ => self.irq_flags as u32,
            IRQ_FORCE => 0, // Write-only
            INPUT_SYNC_BYPASS => self.input_sync_bypass,
            DBG_PADOUT => self.gpio_out(),
            DBG_PADOE => self.gpio_oe(),
            DBG_CFGINFO => ((V::MAP.version as u32) << 28) | (32 << 16) | (4 << 8) | 4,
            o if (INSTR_MEM_BASE..=INSTR_MEM_END).contains(&o)
                && (o - INSTR_MEM_BASE).is_multiple_of(4) =>
            {
                let idx = ((o - INSTR_MEM_BASE) / 4) as usize;
                self.instr_mem[idx] as u32
            }
            o if (SM0_BASE..SM0_BASE + 4 * SM_STRIDE).contains(&o) => {
                let sm_offset = o - SM0_BASE;
                let sm_idx = (sm_offset / SM_STRIDE) as usize;
                let reg = sm_offset % SM_STRIDE;
                self.read_sm_reg(sm_idx, reg)
            }
            o => {
                let map = V::MAP;
                if let Some(e) = V::extension(&self.ext)
                    && let Some(value) = e.read_window(&self.fifo, o)
                {
                    return value;
                }
                if o == map.intr {
                    self.read_intr()
                } else if o == map.irq0_inte {
                    self.irq_inte[0]
                } else if o == map.irq0_intf {
                    self.irq_intf[0]
                } else if o == map.irq0_ints {
                    self.read_intr() & self.irq_inte[0] | self.irq_intf[0]
                } else if o == map.irq1_inte {
                    self.irq_inte[1]
                } else if o == map.irq1_intf {
                    self.irq_intf[1]
                } else if o == map.irq1_ints {
                    self.read_intr() & self.irq_inte[1] | self.irq_intf[1]
                } else {
                    0
                }
            }
        }
    }

    /// Read a PIO register with side effects (e.g., RXF pop).
    /// Call this instead of `read_reg` when the caller can provide `&mut self`.
    /// Non-destructive debug read. Peeks RX FIFO instead of popping.
    pub fn debug_read_reg(&self, offset: u32) -> u32 {
        match offset {
            o @ RXF0..=RXF3 if (o - RXF0).is_multiple_of(4) => {
                let sm_idx = ((o - RXF0) / 4) as usize;
                self.fifo[sm_idx].rx_peek().unwrap_or(0)
            }
            _ => self.read_reg(offset),
        }
    }

    pub fn read_reg_mut(&mut self, offset: u32) -> u32 {
        match offset {
            o @ RXF0..=RXF3 if (o - RXF0).is_multiple_of(4) => {
                let sm_idx = ((o - RXF0) / 4) as usize;

                self.fifo[sm_idx].rx_pop().unwrap_or_else(|| {
                    // RX underflow: set FDEBUG RXUNDER sticky bit
                    self.fdebug |= 1 << (8 + sm_idx);
                    0
                })
            }
            _ => self.read_reg(offset),
        }
    }

    /// Write a PIO register. `offset` is relative to PIO base.
    /// `current_tick` is needed for CTRL (SM enable scheduling).
    pub fn write_reg(
        &mut self,
        offset: u32,
        value: u32,
        write_kind: WriteKind,
        current_tick: Tick,
    ) {
        let effective = |current: u32| -> u32 {
            if write_kind == WriteKind::Normal {
                value
            } else {
                write_kind.apply(current, value)
            }
        };

        match offset {
            CTRL => {
                let v = effective(self.ctrl());
                self.set_ctrl(v, current_tick);
            }
            FSTAT => {} // Read-only
            FDEBUG => {
                // W1C: write-1-to-clear sticky bits
                // For SET alias: set bits. For CLR alias: clear bits.
                // For normal write: W1C semantics.
                match write_kind {
                    WriteKind::Normal => self.fdebug &= !value,
                    WriteKind::Set => self.fdebug |= value,
                    WriteKind::Clr => self.fdebug &= !value,
                    WriteKind::Xor => self.fdebug ^= value,
                }
            }
            FLEVEL => {} // Read-only
            o @ TXF0..=TXF3 if (o - TXF0).is_multiple_of(4) => {
                let sm_idx = ((o - TXF0) / 4) as usize;
                if !self.fifo[sm_idx].tx_push(value) {
                    // TX overflow: set FDEBUG TXOVER sticky bit
                    self.fdebug |= 1 << (16 + sm_idx);
                }
            }
            RXF0..=RXF3 => {} // RXF is read-only (from CPU perspective)
            IRQ => {
                // W1C for IRQ flags
                match write_kind {
                    WriteKind::Normal => self.irq_flags &= !(value as u8),
                    WriteKind::Set => self.irq_flags |= value as u8,
                    WriteKind::Clr => self.irq_flags &= !(value as u8),
                    WriteKind::Xor => self.irq_flags ^= value as u8,
                }
            }
            IRQ_FORCE => {
                // Force: set IRQ flags (OR into flags)
                self.irq_flags |= value as u8;
            }
            INPUT_SYNC_BYPASS => {
                self.input_sync_bypass = effective(self.input_sync_bypass);
            }
            DBG_PADOUT | DBG_PADOE | DBG_CFGINFO => {} // Read-only
            o if (INSTR_MEM_BASE..=INSTR_MEM_END).contains(&o)
                && (o - INSTR_MEM_BASE).is_multiple_of(4) =>
            {
                let idx = ((o - INSTR_MEM_BASE) / 4) as usize;
                let current = self.instr_mem[idx] as u32;
                self.instr_mem[idx] = effective(current) as u16;
            }
            o if (SM0_BASE..SM0_BASE + 4 * SM_STRIDE).contains(&o) => {
                let sm_offset = o - SM0_BASE;
                let sm_idx = (sm_offset / SM_STRIDE) as usize;
                let reg = sm_offset % SM_STRIDE;
                self.write_sm_reg(sm_idx, reg, value, write_kind, current_tick);
            }
            o => {
                let map = V::MAP;
                if let Some(e) = V::extension_mut(&mut self.ext) {
                    e.write_window(&mut self.fifo, o, value, write_kind);
                    if Some(o) == map.gpiobase {
                        self.last_gpio_in &= !(e.hidden >> e.gpiobase) as u32;
                    }
                }
                let mask = if V::Port::V1 { 0xffff } else { 0xfff };
                if o == map.intr || o == map.irq0_ints || o == map.irq1_ints {
                    // INTR / IRQ*_INTS are read-only — absorb writes.
                } else if o == map.irq0_inte {
                    self.irq_inte[0] = effective(self.irq_inte[0]) & mask;
                    self.refresh_irq_cache();
                } else if o == map.irq0_intf {
                    self.irq_intf[0] = effective(self.irq_intf[0]) & mask;
                    self.refresh_irq_cache();
                } else if o == map.irq1_inte {
                    self.irq_inte[1] = effective(self.irq_inte[1]) & mask;
                    self.refresh_irq_cache();
                } else if o == map.irq1_intf {
                    self.irq_intf[1] = effective(self.irq_intf[1]) & mask;
                    self.refresh_irq_cache();
                }
                // Unknown offsets — silently ignored (matches prior fallthrough).
            }
        }
    }

    // -----------------------------------------------------------------------
    // FSTAT — FIFO status (read-only)
    // -----------------------------------------------------------------------

    fn read_fstat(&self) -> u32 {
        // RP2040 FSTAT layout (from PAC / §3.7):
        // bits[3:0]   = RXFULL  (per-SM RX FIFO full)
        // bits[11:8]  = RXEMPTY (per-SM RX FIFO empty, reset = 0xF)
        // bits[19:16] = TXFULL  (per-SM TX FIFO full)
        // bits[27:24] = TXEMPTY (per-SM TX FIFO empty, reset = 0xF)
        self.fifo[0].status_bits()
            | (self.fifo[1].status_bits() << 1)
            | (self.fifo[2].status_bits() << 2)
            | (self.fifo[3].status_bits() << 3)
    }

    // -----------------------------------------------------------------------
    // FLEVEL — FIFO level (read-only)
    // -----------------------------------------------------------------------

    fn read_flevel(&self) -> u32 {
        self.fifo[0].level_bits()
            | (self.fifo[1].level_bits() << 8)
            | (self.fifo[2].level_bits() << 16)
            | (self.fifo[3].level_bits() << 24)
    }

    // -----------------------------------------------------------------------
    // INTR — raw interrupt status (read-only)
    // -----------------------------------------------------------------------

    fn read_intr(&self) -> u32 {
        let mut val = 0u32;
        for i in 0..if V::Port::V1 { 8 } else { 4 } {
            if self.irq_flags & (1 << i) != 0 {
                val |= 1 << (8 + i);
            }
        }
        // bits[7:4] = SM3..SM0 TXNFULL (TX FIFO not full)
        for (i, fifo) in self.fifo.iter().enumerate() {
            if !fifo.tx_full() {
                val |= 1 << (4 + i);
            }
        }
        // bits[3:0] = SM3..SM0 RXNEMPTY (RX FIFO not empty)
        for (i, fifo) in self.fifo.iter().enumerate() {
            if !fifo.rx_empty() {
                val |= 1 << i;
            }
        }
        val
    }

    // -----------------------------------------------------------------------
    // Per-SM register read
    // -----------------------------------------------------------------------

    fn read_sm_reg(&self, sm_idx: usize, reg: u32) -> u32 {
        match reg {
            SM_CLKDIV => {
                ((self.clkdiv[sm_idx].int as u32) << 16) | ((self.clkdiv[sm_idx].frac as u32) << 8)
            }
            SM_EXECCTRL => self.read_execctrl(sm_idx),
            SM_SHIFTCTRL => self.read_shiftctrl(sm_idx),
            SM_ADDR => self.sm[sm_idx].pc as u32,
            SM_INSTR => {
                // Returns the instruction currently being executed (at PC).
                self.instr_mem[self.sm[sm_idx].pc as usize & 0x1F] as u32
            }
            SM_PINCTRL => self.read_pinctrl(sm_idx),
            _ => 0,
        }
    }

    fn read_execctrl(&self, sm_idx: usize) -> u32 {
        let c = &self.sm_config[sm_idx];
        let mut val = 0u32;
        val |= u32::from(self.sm[sm_idx].output_control()) << 17;
        val |= (c.wrap_top as u32 & 0x1F) << 12;
        val |= (c.wrap_bottom as u32 & 0x1F) << 7;
        val |= (c.side_set_pindirs as u32) << 29;
        val |= (self.side_en_hw[sm_idx] as u32) << 30; // SIDE_EN
        // EXEC_STALLED distinguishes bus writes from MOV/OUT EXEC.
        if matches!(
            &self.sm[sm_idx].stall,
            Some(super::execute::StallReason::ExecStall(_))
                | Some(super::execute::StallReason::ExecIrqWait { .. })
        ) && V::extension(&self.ext).is_none_or(|e| e.forced[sm_idx])
        {
            val |= 1 << 31;
        }
        val |= (c.jmp_pin as u32 & 0x1F) << 24;
        if let Some(e) = V::extension(&self.ext) {
            return val
                | ((e.sm[sm_idx].status_irq as u32) << 6)
                | ((c.status_sel_rx as u32) << 5)
                | c.status_n as u32;
        }
        val |= (c.status_sel_rx as u32) << 4;
        val |= c.status_n as u32 & 0xF;

        val
    }

    fn read_shiftctrl(&self, sm_idx: usize) -> u32 {
        let c = &self.sm_config[sm_idx];
        let mut val = 0u32;
        // bits[31:25] = PULL_THRESH
        val |= (c.pull_threshold as u32 & 0x1F) << 25;
        // bits[24:20] = PUSH_THRESH
        val |= (c.push_threshold as u32 & 0x1F) << 20;
        // bit19 = OUT_SHIFTDIR (1=right)
        val |= (c.out_shift_right as u32) << 19;
        // bit18 = IN_SHIFTDIR (1=right)
        val |= (c.in_shift_right as u32) << 18;
        // bit17 = AUTOPULL
        val |= (c.autopull as u32) << 17;
        // bit16 = AUTOPUSH
        val |= (c.autopush as u32) << 16;
        if let Some(ext) = V::extension(&self.ext) {
            val |= ext.sm[sm_idx].storage_bits() | ext.sm[sm_idx].in_count as u32;
        }
        val |= self.read_fjoin(sm_idx);
        val
    }

    fn read_fjoin(&self, sm_idx: usize) -> u32 {
        let tx_d = self.fifo[sm_idx].tx_depth_config();
        let rx_d = self.fifo[sm_idx].rx_depth_config();
        match (tx_d, rx_d) {
            (0, 0) => 3 << 30,
            (8, _) => 1 << 30, // FJOIN_TX
            (_, 8) => 1 << 31, // FJOIN_RX
            _ => 0,
        }
    }

    fn read_pinctrl(&self, sm_idx: usize) -> u32 {
        let c = &self.sm_config[sm_idx];
        let mut val = 0u32;
        // bits[31:29] = SIDESET_COUNT (total bits including opt flag)
        val |= (self.sideset_count_hw[sm_idx] as u32) << 29;
        // bits[28:26] = SET_COUNT
        val |= (c.set_count as u32 & 0x7) << 26;
        // bits[25:20] = OUT_COUNT
        val |= (c.out_count as u32 & 0x3F) << 20;
        // bits[19:15] = IN_BASE
        val |= (c.in_base as u32 & 0x1F) << 15;
        // bits[14:10] = SIDESET_BASE
        val |= (c.sideset_base as u32 & 0x1F) << 10;
        // bits[9:5] = SET_BASE
        val |= (c.set_base as u32 & 0x1F) << 5;
        // bits[4:0] = OUT_BASE
        val |= c.out_base as u32 & 0x1F;
        val
    }

    // -----------------------------------------------------------------------
    // Per-SM register write
    // -----------------------------------------------------------------------

    fn write_sm_reg(
        &mut self,
        sm_idx: usize,
        reg: u32,
        value: u32,
        write_kind: WriteKind,
        _current_tick: Tick,
    ) {
        match reg {
            SM_CLKDIV => {
                let v = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(self.read_sm_reg(sm_idx, SM_CLKDIV), value)
                };
                if let Some(ext) = V::extension_mut(&mut self.ext) {
                    ext.parked_edge[sm_idx] = 0;
                }
                self.clkdiv[sm_idx].int = (v >> 16) as u16;
                self.clkdiv[sm_idx].frac = (v >> 8) as u8;
                // RP2040: divisor writes take effect immediately. Recompute next_due
                // for enabled SMs based on the new divider period.
                if self.sm_enabled(sm_idx) {
                    let period = self.clkdiv[sm_idx].period_ticks();
                    self.reschedule_sm(sm_idx, _current_tick, period);
                    self.schedule_forced(sm_idx, _current_tick);
                    self.refresh_next_due();
                }
            }
            SM_EXECCTRL => {
                let v = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(self.read_execctrl(sm_idx), value)
                };
                self.write_execctrl(sm_idx, v);
            }
            SM_SHIFTCTRL => {
                let v = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(self.read_shiftctrl(sm_idx), value)
                };
                self.write_shiftctrl(sm_idx, v);
            }
            SM_ADDR => {} // Read-only (PC)
            SM_INSTR => {
                debug_assert_eq!(self.cycle, V::Cycle::default());
                let effects = self.force(sm_idx, value, _current_tick);
                V::commit(&mut self.irq_flags, effects);
            }
            SM_PINCTRL => {
                let v = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(self.read_pinctrl(sm_idx), value)
                };
                self.write_pinctrl(sm_idx, v);
            }
            _ => {}
        }
    }

    pub(super) fn force(&mut self, sm_idx: usize, value: u32, now: Tick) -> V::IrqOut {
        self.resume_program(sm_idx, now);
        if let Some(ext) = V::extension(&self.ext) {
            V::port(&mut self.irq_flags, &mut self.cycle).configure(ext.sm[sm_idx]);
        }
        if let Some(ext) = V::extension_mut(&mut self.ext)
            && ext.forced[sm_idx]
        {
            self.sm[sm_idx].stall = None;
            ext.forced[sm_idx] = false;
        }
        // SM_INSTR takes effect even when the machine is disabled.
        let raw = value as u16;
        let mut pending = GpioPending::new();
        let gpio_in = self.last_gpio_in();
        let result = super::execute::exec_forced(
            &mut self.sm[sm_idx],
            &self.sm_config[sm_idx],
            raw,
            &mut self.fifo[sm_idx],
            V::port(&mut self.irq_flags, &mut self.cycle),
            &mut pending,
            gpio_in,
            sm_idx as u8,
        );
        self.commit_forced(sm_idx, &pending);
        if matches!(result, super::execute::ExecResult::OkRxDrop) {
            self.fdebug |= 1 << sm_idx; // RXSTALL
        }
        if let super::execute::ExecResult::Stall(ref reason) = result {
            if let Some(ext) = V::extension_mut(&mut self.ext) {
                ext.forced[sm_idx] = true;
            }
            match reason {
                super::execute::StallReason::PullEmpty => {
                    self.fdebug |= 1 << (24 + sm_idx); // TXSTALL
                }
                super::execute::StallReason::PushFull => {
                    self.fdebug |= 1 << sm_idx; // RXSTALL
                }
                _ => {}
            }
            // Forced IRQ WAIT retries neither raise the flag again nor advance PC.
            if let super::execute::StallReason::IrqWait(irq_num) = reason {
                self.sm[sm_idx].stall = Some(super::execute::StallReason::ExecIrqWait {
                    raw,
                    irq_num: *irq_num,
                });
            } else {
                let raw = if V::Port::V1
                    && raw >> 13 == 2
                    && matches!(reason, super::execute::StallReason::PushFull)
                {
                    0x8020 | (raw & 0x1f00)
                } else {
                    raw
                };
                self.sm[sm_idx].stall = Some(super::execute::StallReason::ExecStall(raw));
            }
        }
        if V::Port::V1 {
            self.schedule_forced(sm_idx, now);
            self.refresh_scheduler();
            self.refresh_next_due();
        }
        V::effects(std::mem::take(&mut self.cycle))
    }

    fn write_execctrl(&mut self, sm_idx: usize, value: u32) {
        let c = &mut self.sm_config[sm_idx];
        self.sm[sm_idx].set_output_control(((value >> 17) & 127) as u8);
        c.wrap_top = ((value >> 12) & 0x1F) as u8;
        c.wrap_bottom = ((value >> 7) & 0x1F) as u8;
        c.side_set_pindirs = (value >> 29) & 1 != 0;
        self.side_en_hw[sm_idx] = (value >> 30) & 1 != 0;
        c.jmp_pin = ((value >> 24) & 0x1F) as u8;
        if let Some(e) = V::extension_mut(&mut self.ext) {
            e.sm[sm_idx].status_irq = value & 64 != 0;
            c.status_sel_rx = value & 32 != 0;
            c.status_n = (value & 31) as u8;
        } else {
            c.status_sel_rx = (value >> 4) & 1 != 0;
            c.status_n = (value & 0xF) as u8;
        }

        self.refresh_scheduler();
        self.recompute_sideset(sm_idx);
    }

    fn write_shiftctrl(&mut self, sm_idx: usize, value: u32) {
        let c = &mut self.sm_config[sm_idx];
        c.pull_threshold = ((value >> 25) & 0x1F) as u8;
        c.push_threshold = ((value >> 20) & 0x1F) as u8;
        c.out_shift_right = (value >> 19) & 1 != 0;
        c.in_shift_right = (value >> 18) & 1 != 0;
        c.autopull = (value >> 17) & 1 != 0;
        c.autopush = (value >> 16) & 1 != 0;
        if let Some(ext) = V::extension_mut(&mut self.ext) {
            ext.sm[sm_idx].in_count = (value & 31) as u8;
            ext.sm[sm_idx].join(&mut self.fifo[sm_idx], value);
            return;
        }
        // FJOIN_RX (bit31), FJOIN_TX (bit30)
        let join_rx = (value >> 31) & 1 != 0;
        let join_tx = (value >> 30) & 1 != 0;
        self.fifo[sm_idx].set_join(join_tx, join_rx);
    }

    fn write_pinctrl(&mut self, sm_idx: usize, value: u32) {
        let c = &mut self.sm_config[sm_idx];
        self.sideset_count_hw[sm_idx] = ((value >> 29) & 0x7) as u8;
        c.set_count = ((value >> 26) & 0x7) as u8;
        c.out_count = ((value >> 20) & 0x3F) as u8;
        c.in_base = ((value >> 15) & 0x1F) as u8;
        c.sideset_base = ((value >> 10) & 0x1F) as u8;
        c.set_base = ((value >> 5) & 0x1F) as u8;
        c.out_base = (value & 0x1F) as u8;

        self.recompute_sideset(sm_idx);
    }

    /// Recompute SmConfig.side_set from hardware SIDESET_COUNT and SIDE_EN.
    ///
    /// PINCTRL.SIDESET_COUNT is the total bits used in the delay/side-set field.
    /// EXECCTRL.SIDE_EN controls whether one of those bits is an enable flag.
    /// When SIDESET_COUNT=0, side-set is entirely disabled regardless of SIDE_EN.
    fn recompute_sideset(&mut self, sm_idx: usize) {
        let total = self.sideset_count_hw[sm_idx];
        let side_en = self.side_en_hw[sm_idx];
        let c = &mut self.sm_config[sm_idx];
        if total == 0 {
            c.side_set.count = 0;
            c.side_set.optional = false;
        } else if side_en {
            c.side_set.count = total.saturating_sub(1);
            c.side_set.optional = true;
        } else {
            c.side_set.count = total;
            c.side_set.optional = false;
        }
    }
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::super::instruction::*;
    use super::super::{RP2040_PIO_MAP, RP2350_PIO_MAP};
    use super::*;
    use crate::write_kind::WriteKind;
    use mimop::time::Tick;

    // V0 interrupt offsets overlap the V1 storage window.
    const INTR: u32 = RP2040_PIO_MAP.intr;
    const IRQ0_INTE: u32 = RP2040_PIO_MAP.irq0_inte;
    const IRQ0_INTF: u32 = RP2040_PIO_MAP.irq0_intf;
    const IRQ0_INTS: u32 = RP2040_PIO_MAP.irq0_ints;
    const IRQ1_INTE: u32 = RP2040_PIO_MAP.irq1_inte;
    const IRQ1_INTF: u32 = RP2040_PIO_MAP.irq1_intf;

    fn normal_write(pio: &mut PioBlock, offset: u32, value: u32) {
        pio.write_reg(offset, value, WriteKind::Normal, Tick::ZERO);
    }

    // -----------------------------------------------------------------------
    // Basic register read/write round-trip
    // -----------------------------------------------------------------------

    #[test]
    fn ctrl_readback() {
        let mut pio = PioBlock::new();
        // Enable SM0 and SM2
        normal_write(&mut pio, CTRL, 0x05);
        assert_eq!(pio.read_reg(CTRL) & 0xF, 0x05);
    }

    #[test]
    fn poll_peek_matches_cpu_read_only_for_poll_registers() {
        for offset in (0..0x144).step_by(4) {
            let mut pio = PioBlock::new();
            for (sm, fifo) in (0..).zip(&mut pio.fifo) {
                fifo.tx_push(0x1000 + sm);
                fifo.rx_push(0x2000 + sm);
            }
            pio.fdebug = 0x0102_0408;
            let pollable = PioBlock::is_poll_register(offset);
            assert_eq!(pollable, matches!(offset, FSTAT | FDEBUG | FLEVEL));
            let expected = pio.cpu_read(offset);
            assert_eq!(
                pio.poll_peek(offset),
                pollable.then_some(expected),
                "offset {offset:#06x}"
            );
        }
    }

    #[test]
    fn fstat_default_all_empty() {
        let pio = PioBlock::new();
        let fstat = pio.read_reg(FSTAT);
        // Reset value: RXEMPTY[11:8]=0xF, TXEMPTY[27:24]=0xF → 0x0F00_0F00
        assert_eq!(fstat, 0x0F00_0F00);
        // No full flags
        assert_eq!(fstat & 0x000F_000F, 0);
    }

    #[test]
    fn txf_write_updates_fstat_and_flevel() {
        let mut pio = PioBlock::new();
        // Write to TXF0
        normal_write(&mut pio, TXF0, 0xDEADBEEF);
        // FSTAT: TXEMPTY bit for SM0 should be clear (bit 24)
        let fstat = pio.read_reg(FSTAT);
        assert_eq!(fstat & (1 << 24), 0, "TX0 should not be empty");
        // FLEVEL: TX0 level = 1
        let flevel = pio.read_reg(FLEVEL);
        assert_eq!(flevel & 0xF, 1);
    }

    #[test]
    fn txf_overflow_sets_fdebug() {
        let mut pio = PioBlock::new();
        // Fill TX0 FIFO (depth 4)
        for i in 0..4 {
            normal_write(&mut pio, TXF0, i);
        }
        assert_eq!(pio.read_reg(FDEBUG) & (1 << 16), 0, "no overflow yet");
        // 5th write overflows
        normal_write(&mut pio, TXF0, 99);
        assert_ne!(pio.read_reg(FDEBUG) & (1 << 16), 0, "TXOVER[0] set");
        // W1C to clear
        normal_write(&mut pio, FDEBUG, 1 << 16);
        assert_eq!(pio.read_reg(FDEBUG) & (1 << 16), 0, "TXOVER[0] cleared");
    }

    #[test]
    fn rxf_read_pops_fifo() {
        let mut pio = PioBlock::new();
        // Push directly to RX FIFO for SM1
        pio.fifo[1].rx_push(0x42);
        pio.fifo[1].rx_push(0x43);
        // Read via register (destructive)
        let val = pio.read_reg_mut(RXF0 + 4); // RXF1
        assert_eq!(val, 0x42);
        let val = pio.read_reg_mut(RXF0 + 4);
        assert_eq!(val, 0x43);
    }

    #[test]
    fn rxf_underflow_sets_fdebug() {
        let mut pio = PioBlock::new();
        // Read from empty RX FIFO
        let val = pio.read_reg_mut(RXF0);
        assert_eq!(val, 0);
        assert_ne!(pio.read_reg(FDEBUG) & (1 << 8), 0, "RXUNDER[0] set");
    }

    #[test]
    fn irq_flags_w1c() {
        let mut pio = PioBlock::new();
        pio.irq_flags = 0b10101010;
        assert_eq!(pio.read_reg(IRQ), 0xAA);
        // W1C: clear bits 1 and 3
        normal_write(&mut pio, IRQ, 0b00001010);
        assert_eq!(pio.irq_flags, 0b10100000);
    }

    #[test]
    fn irq_force() {
        let mut pio = PioBlock::new();
        normal_write(&mut pio, IRQ_FORCE, 0x05);
        assert_eq!(pio.irq_flags, 0x05);
    }

    #[test]
    fn dbg_cfginfo() {
        let pio = PioBlock::new();
        let info = pio.read_reg(DBG_CFGINFO);
        assert_eq!((info >> 16) & 0xFFFF, 32); // IMEM_SIZE
        assert_eq!((info >> 8) & 0xF, 4); // SM_COUNT
        assert_eq!(info & 0x3F, 4); // FIFO_DEPTH
    }

    #[test]
    fn instr_mem_write_read() {
        let mut pio = PioBlock::new();
        normal_write(&mut pio, INSTR_MEM_BASE, 0xE001); // SET PINS, 1
        normal_write(&mut pio, INSTR_MEM_BASE + 4, 0x0000); // JMP 0
        assert_eq!(pio.read_reg(INSTR_MEM_BASE), 0xE001);
        assert_eq!(pio.read_reg(INSTR_MEM_BASE + 4), 0x0000);
        assert_eq!(pio.instr_mem[0], 0xE001);
    }

    // -----------------------------------------------------------------------
    // SM config registers
    // -----------------------------------------------------------------------

    #[test]
    fn sm_clkdiv_roundtrip() {
        let mut pio = PioBlock::new();
        // Set SM0 CLKDIV: int=125, frac=0
        let clkdiv_val = 125u32 << 16;
        normal_write(&mut pio, SM0_BASE + SM_CLKDIV, clkdiv_val);
        assert_eq!(pio.clkdiv[0].int, 125);
        assert_eq!(pio.clkdiv[0].frac, 0);
        assert_eq!(pio.read_reg(SM0_BASE + SM_CLKDIV), clkdiv_val);
    }

    #[test]
    fn sm_execctrl_roundtrip() {
        let mut pio = PioBlock::new();
        // wrap_top=15, wrap_bottom=3, jmp_pin=7, side_set_pindirs=true
        let val = (1u32 << 29) | (7u32 << 24) | (15u32 << 12) | (3u32 << 7);
        normal_write(&mut pio, SM0_BASE + SM_EXECCTRL, val);
        assert_eq!(pio.sm_config[0].wrap_top, 15);
        assert_eq!(pio.sm_config[0].wrap_bottom, 3);
        assert_eq!(pio.sm_config[0].jmp_pin, 7);
        assert!(pio.sm_config[0].side_set_pindirs);
        assert_eq!(pio.read_reg(SM0_BASE + SM_EXECCTRL), val);
    }

    #[test]
    fn sm_shiftctrl_roundtrip() {
        let mut pio = PioBlock::new();
        // autopush=true, autopull=true, in_shift_right=false, out_shift_right=true,
        // push_thresh=8, pull_thresh=32 (encoded as 0)
        let val = (8u32 << 20)      // push_thresh=8
            | (1u32 << 19)      // in_shift_right=false
            | (1u32 << 17)      // autopull
            | (1u32 << 16); // autopush
        normal_write(&mut pio, SM0_BASE + SM_SHIFTCTRL, val);
        assert!(pio.sm_config[0].autopush);
        assert!(pio.sm_config[0].autopull);
        assert!(!pio.sm_config[0].in_shift_right);
        assert!(pio.sm_config[0].out_shift_right);
        assert_eq!(pio.sm_config[0].push_threshold, 8);
        assert_eq!(pio.sm_config[0].pull_threshold, 0); // 0 = 32
        assert_eq!(pio.read_reg(SM0_BASE + SM_SHIFTCTRL), val);
    }

    #[test]
    fn sm_pinctrl_roundtrip() {
        let mut pio = PioBlock::new();
        // sideset_count=2, set_count=5, out_count=1, in_base=10,
        // sideset_base=20, set_base=15, out_base=25
        let val = (2u32 << 29)
            | (5u32 << 26)
            | (1u32 << 20)
            | (10u32 << 15)
            | (20u32 << 10)
            | (15u32 << 5)
            | 25u32;
        normal_write(&mut pio, SM0_BASE + SM_PINCTRL, val);
        assert_eq!(pio.sm_config[0].set_count, 5);
        assert_eq!(pio.sm_config[0].out_count, 1);
        assert_eq!(pio.sm_config[0].in_base, 10);
        assert_eq!(pio.sm_config[0].sideset_base, 20);
        assert_eq!(pio.sm_config[0].set_base, 15);
        assert_eq!(pio.sm_config[0].out_base, 25);
        assert_eq!(pio.read_reg(SM0_BASE + SM_PINCTRL), val);
    }

    #[test]
    fn sm_addr_returns_pc() {
        let mut pio = PioBlock::new();
        pio.sm[2].pc = 17;
        assert_eq!(pio.read_reg(SM0_BASE + 2 * SM_STRIDE + SM_ADDR), 17);
    }

    #[test]
    fn sm1_register_stride() {
        let mut pio = PioBlock::new();
        // Write SM1 CLKDIV
        let clkdiv_val = (250u32 << 16) | (128u32 << 8);
        normal_write(&mut pio, SM0_BASE + SM_STRIDE + SM_CLKDIV, clkdiv_val);
        assert_eq!(pio.clkdiv[1].int, 250);
        assert_eq!(pio.clkdiv[1].frac, 128);
        // SM0 unchanged
        assert_eq!(pio.clkdiv[0].int, 1);
    }

    // -----------------------------------------------------------------------
    // SM_INSTR forced execution
    // -----------------------------------------------------------------------

    #[test]
    fn sm_instr_forced_exec_set_pindirs() {
        let mut pio = PioBlock::new();
        // Configure SM0 set_base=0, set_count=1
        let pinctrl = 1u32 << 26;
        normal_write(&mut pio, SM0_BASE + SM_PINCTRL, pinctrl);
        // Force execute SET PINDIRS, 1 (even though SM is disabled)
        let set_pindirs_1 = encode(
            &PioInstruction {
                opcode: Opcode::Set {
                    destination: SetDestination::Pindirs,
                    data: 1,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        normal_write(&mut pio, SM0_BASE + SM_INSTR, set_pindirs_1 as u32);
        // GPIO OE should reflect the forced instruction
        assert_ne!(pio.gpio_oe() & 1, 0, "pin 0 OE should be set");
    }

    #[test]
    fn sm_instr_forced_exec_disabled_sm() {
        let mut pio = PioBlock::new();
        // SM not enabled — forced exec should still work
        assert!(!pio.sm_enabled(0));
        let set_x_5 = encode(
            &PioInstruction {
                opcode: Opcode::Set {
                    destination: SetDestination::X,
                    data: 5,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        normal_write(&mut pio, SM0_BASE + SM_INSTR, set_x_5 as u32);
        assert_eq!(pio.sm[0].x, 5);
    }

    // -----------------------------------------------------------------------
    // SET/CLR/XOR alias handling
    // -----------------------------------------------------------------------

    #[test]
    fn set_alias_on_irq_inte() {
        let mut pio = PioBlock::new();
        // Normal write to set some bits
        pio.write_reg(IRQ0_INTE, 0x00F, WriteKind::Normal, Tick::ZERO);
        assert_eq!(pio.read_reg(IRQ0_INTE), 0x00F);
        // SET alias: OR in more bits
        pio.write_reg(IRQ0_INTE, 0x0F0, WriteKind::Set, Tick::ZERO);
        assert_eq!(pio.read_reg(IRQ0_INTE), 0x0FF);
        // CLR alias: clear some bits
        pio.write_reg(IRQ0_INTE, 0x00F, WriteKind::Clr, Tick::ZERO);
        assert_eq!(pio.read_reg(IRQ0_INTE), 0x0F0);
    }

    // -----------------------------------------------------------------------
    // Interrupt registers
    // -----------------------------------------------------------------------

    #[test]
    fn intr_reflects_fifo_and_irq_state() {
        let mut pio = PioBlock::new();
        // Push to RX FIFO of SM0 — should set RXNEMPTY bit 0
        pio.fifo[0].rx_push(42);
        let intr = pio.read_reg(INTR);
        assert_ne!(intr & 1, 0, "RXNEMPTY[0]");
        // All TX not full initially — bits[7:4] should be 0xF
        assert_eq!(intr & 0xF0, 0xF0, "TXNFULL all set");
        // Set IRQ flag 2 — should appear in bits[11:8]
        pio.irq_flags = 0x04;
        let intr = pio.read_reg(INTR);
        assert_ne!(intr & (1 << 10), 0, "SM_IRQ[2]");
    }

    #[test]
    fn ints_masks_intr() {
        let mut pio = PioBlock::new();
        // Enable TXNFULL[0] interrupt (bit 4)
        pio.write_reg(IRQ0_INTE, 1 << 4, WriteKind::Normal, Tick::ZERO);
        // TX0 is empty (not full) — TXNFULL should be asserted
        let ints = pio.read_reg(IRQ0_INTS);
        assert_ne!(ints & (1 << 4), 0, "TXNFULL[0] masked through");
        // RXNEMPTY[0] not enabled — should not appear
        assert_eq!(ints & 1, 0, "RXNEMPTY[0] masked out");
    }

    // -----------------------------------------------------------------------
    // FIFO join via SHIFTCTRL
    // -----------------------------------------------------------------------

    #[test]
    fn shiftctrl_fjoin_tx() {
        let mut pio = PioBlock::new();
        // Set FJOIN_TX (bit 30)
        let val = 1u32 << 30;
        normal_write(&mut pio, SM0_BASE + SM_SHIFTCTRL, val);
        // TX FIFO should now have depth 8
        for i in 0..8 {
            assert!(pio.fifo[0].tx_push(i), "push {} should succeed", i);
        }
        assert!(pio.fifo[0].tx_full());
        // Readback
        assert_eq!(pio.read_reg(SM0_BASE + SM_SHIFTCTRL) & (1 << 30), 1 << 30);
    }

    // -----------------------------------------------------------------------
    // TXF → SM → RXF end-to-end via register interface
    // -----------------------------------------------------------------------

    #[test]
    fn txf_to_sm_to_rxf_via_registers() {
        let mut pio = PioBlock::new();
        // Program: PULL block (addr 0), MOV ISR OSR (addr 1),
        //          PUSH noblock (addr 2), JMP 0 (addr 3)
        // PULL puts TX FIFO data into OSR.
        // MOV ISR, OSR copies it to ISR.
        // PUSH pushes ISR to RX FIFO.
        let pull_block = encode(
            &PioInstruction {
                opcode: Opcode::Pull {
                    if_empty: false,
                    block: true,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        let mov_isr_osr = encode(
            &PioInstruction {
                opcode: Opcode::Mov {
                    destination: MovDestination::Isr,
                    op: MovOp::None,
                    source: MovSource::Osr,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        let push_noblock = encode(
            &PioInstruction {
                opcode: Opcode::Push {
                    if_full: false,
                    block: false,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        let jmp_0 = encode(
            &PioInstruction {
                opcode: Opcode::Jmp {
                    condition: JmpCondition::Always,
                    address: 0,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );

        // Write program via INSTR_MEM registers
        normal_write(&mut pio, INSTR_MEM_BASE, pull_block as u32);
        normal_write(&mut pio, INSTR_MEM_BASE + 4, mov_isr_osr as u32);
        normal_write(&mut pio, INSTR_MEM_BASE + 8, push_noblock as u32);
        normal_write(&mut pio, INSTR_MEM_BASE + 12, jmp_0 as u32);

        // Configure SM0: wrap_top=3, wrap_bottom=0
        let execctrl = 3u32 << 12;
        normal_write(&mut pio, SM0_BASE + SM_EXECCTRL, execctrl);

        // Push data to TXF0 via register
        normal_write(&mut pio, TXF0, 0xCAFEBABE);

        // Enable SM0
        pio.set_ctrl(0x01, Tick(0));

        // Step: PULL (TX FIFO → OSR)
        pio.step(Tick(1), 0);
        // Step: MOV ISR, OSR
        pio.step(Tick(2), 0);
        // Step: PUSH (ISR → RX FIFO)
        pio.step(Tick(3), 0);

        // Read RXF0 via register
        let rx_val = pio.read_reg_mut(RXF0);
        assert_eq!(rx_val, 0xCAFEBABE);
    }

    // -----------------------------------------------------------------------
    // DBG_PADOUT / DBG_PADOE
    // -----------------------------------------------------------------------

    #[test]
    fn dbg_padout_reflects_gpio_state() {
        let mut pio = PioBlock::new();
        // Configure SM0: set_base=5, set_count=1
        let pinctrl = (1u32 << 26) | (5u32 << 5);
        normal_write(&mut pio, SM0_BASE + SM_PINCTRL, pinctrl);
        // Program: SET PINS, 1
        let set_pins_1 = encode(
            &PioInstruction {
                opcode: Opcode::Set {
                    destination: SetDestination::Pins,
                    data: 1,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        normal_write(&mut pio, INSTR_MEM_BASE, set_pins_1 as u32);
        // Enable SM0
        pio.set_ctrl(0x01, Tick(0));
        pio.step(Tick(1), 0);
        // DBG_PADOUT should show pin 5 high
        assert_ne!(pio.read_reg(DBG_PADOUT) & (1 << 5), 0);
    }

    // -----------------------------------------------------------------------
    // F1: SM_RESTART preserves PC, OSR data, FIFO
    // -----------------------------------------------------------------------

    #[test]
    fn sm_restart_preserves_pc_osr_fifo() {
        let mut pio = PioBlock::new();
        pio.sm[0].pc = 5;
        pio.sm[0].osr = 0xDEAD;
        pio.sm[0].isr = 0xBEEF;
        pio.fifo[0].tx_push(42);
        // SM_RESTART via CTRL (bit4 = SM0 restart, bit0 = SM0 enable)
        pio.set_ctrl(0x11, Tick(0));
        assert_eq!(pio.sm[0].pc, 5, "PC preserved");
        assert_eq!(pio.sm[0].osr, 0xDEAD, "OSR data preserved");
        assert_eq!(pio.sm[0].isr, 0, "ISR data cleared by restart");
        assert!(!pio.fifo[0].tx_empty(), "FIFO preserved");
        // Shift counts are reset
        assert_eq!(pio.sm[0].isr_shift_count, 0);
        assert_eq!(pio.sm[0].osr_shift_count, 32);
    }

    // -----------------------------------------------------------------------
    // F2: SM_INSTR stall is latched
    // -----------------------------------------------------------------------

    #[test]
    fn sm_instr_stall_latched() {
        let mut pio = PioBlock::new();
        // Force execute PULL block on empty TX FIFO → should stall
        let pull_block = encode(
            &PioInstruction {
                opcode: Opcode::Pull {
                    if_empty: false,
                    block: true,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        normal_write(&mut pio, SM0_BASE + SM_INSTR, pull_block as u32);
        assert!(pio.sm[0].stall.is_some(), "stall should be latched");
    }

    // -----------------------------------------------------------------------
    // F4: IRQ0_INTF is RW (not W1C)
    // -----------------------------------------------------------------------

    #[test]
    fn intf_normal_write_is_rw() {
        let mut pio = PioBlock::new();
        // Normal write should set the value
        pio.write_reg(IRQ0_INTF, 0x05, WriteKind::Normal, Tick::ZERO);
        assert_eq!(pio.read_reg(IRQ0_INTF), 0x05);
        // Write again — overwrites, not W1C
        pio.write_reg(IRQ0_INTF, 0x0A, WriteKind::Normal, Tick::ZERO);
        assert_eq!(pio.read_reg(IRQ0_INTF), 0x0A);
        // INTS should reflect forced bits
        let ints = pio.read_reg(IRQ0_INTS);
        assert_ne!(ints & 0x0A, 0, "INTF bits should appear in INTS");
    }

    // -----------------------------------------------------------------------
    // F5: SIDE_EN round-trip via EXECCTRL
    // -----------------------------------------------------------------------

    #[test]
    fn side_en_roundtrip() {
        let mut pio = PioBlock::new();
        // Set SIDE_EN (bit30) + wrap_top=7, wrap_bottom=2
        let val = (1u32 << 30) | (7u32 << 12) | (2u32 << 7);
        normal_write(&mut pio, SM0_BASE + SM_EXECCTRL, val);
        // With SIDESET_COUNT=0, optional is false for decode (no side-set bits)
        assert!(
            !pio.sm_config[0].side_set.optional,
            "optional false when sideset_count=0"
        );
        assert_eq!(pio.sm_config[0].side_set.total_bits(), 0, "total_bits=0");
        // But hardware SIDE_EN bit is readable
        let readback = pio.read_reg(SM0_BASE + SM_EXECCTRL);
        assert_ne!(readback & (1 << 30), 0, "SIDE_EN bit readable");
        // Now set PINCTRL with SIDESET_COUNT=2 (total bits)
        // With SIDE_EN=1: optional=true, data bits = 2-1 = 1
        let pinctrl = (2u32 << 29) | (1u32 << 26);
        normal_write(&mut pio, SM0_BASE + SM_PINCTRL, pinctrl);
        assert_eq!(
            pio.sm_config[0].side_set.count, 1,
            "data bits = total - 1 when optional"
        );
        assert!(
            pio.sm_config[0].side_set.optional,
            "optional true when sideset_count>0 and SIDE_EN"
        );
    }

    // -----------------------------------------------------------------------
    // F6: FDEBUG TXSTALL/RXSTALL
    // -----------------------------------------------------------------------

    #[test]
    fn fdebug_txstall_on_pull_empty() {
        let mut pio = PioBlock::new();
        // Program: PULL block (will stall on empty TX FIFO)
        let pull_block = encode(
            &PioInstruction {
                opcode: Opcode::Pull {
                    if_empty: false,
                    block: true,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        normal_write(&mut pio, INSTR_MEM_BASE, pull_block as u32);
        pio.set_ctrl(0x01, Tick(0));
        pio.step(Tick(1), 0);
        // TXSTALL bit for SM0 (bit 24)
        assert_ne!(
            pio.read_reg(FDEBUG) & (1 << 24),
            0,
            "TXSTALL[0] should be set"
        );
    }

    // -----------------------------------------------------------------------
    // CR1: SIDE_EN recomputes side-set width
    // -----------------------------------------------------------------------

    #[test]
    fn side_en_recomputes_sideset_count() {
        let mut pio = PioBlock::new();
        // First set PINCTRL: SIDESET_COUNT=2 (total bits), no SIDE_EN yet
        let pinctrl = (2u32 << 29) | (1u32 << 26);
        normal_write(&mut pio, SM0_BASE + SM_PINCTRL, pinctrl);
        assert_eq!(
            pio.sm_config[0].side_set.count, 2,
            "non-optional: count = total"
        );
        assert!(!pio.sm_config[0].side_set.optional);

        // Now enable SIDE_EN via EXECCTRL — should recompute count to 1
        let execctrl = 1u32 << 30;
        normal_write(&mut pio, SM0_BASE + SM_EXECCTRL, execctrl);
        assert!(pio.sm_config[0].side_set.optional);
        assert_eq!(
            pio.sm_config[0].side_set.count, 1,
            "enabling SIDE_EN: count = total - 1"
        );

        // PINCTRL readback should still show SIDESET_COUNT = 2
        let readback = pio.read_reg(SM0_BASE + SM_PINCTRL);
        assert_eq!(
            (readback >> 29) & 0x7,
            2,
            "SIDESET_COUNT unchanged in PINCTRL"
        );

        // EXECCTRL readback should show SIDE_EN=1
        let readback_exec = pio.read_reg(SM0_BASE + SM_EXECCTRL);
        assert_ne!(readback_exec & (1 << 30), 0, "SIDE_EN readable");

        // Disable SIDE_EN — should recompute count back to 2
        let execctrl_no_side_en = 0u32;
        normal_write(&mut pio, SM0_BASE + SM_EXECCTRL, execctrl_no_side_en);
        assert!(!pio.sm_config[0].side_set.optional);
        assert_eq!(
            pio.sm_config[0].side_set.count, 2,
            "disabling SIDE_EN: count = total"
        );
    }

    // -----------------------------------------------------------------------
    // CR2: SM_INSTR uses live GPIO input
    // -----------------------------------------------------------------------

    #[test]
    fn sm_instr_uses_last_gpio_in() {
        let mut pio = PioBlock::new();
        // Simulate a step with gpio_in = 0x20 (pin 5 high)
        // No SMs enabled, but this updates last_gpio_in
        pio.step(Tick(0), 0x20);

        // Configure SM0: jmp_pin = 5
        let execctrl = (5u32 << 24) | (31u32 << 12);
        normal_write(&mut pio, SM0_BASE + SM_EXECCTRL, execctrl);

        // Force execute JMP PIN, 10 — should jump because pin 5 is high
        let jmp_pin_10 = encode(
            &PioInstruction {
                opcode: Opcode::Jmp {
                    condition: JmpCondition::Pin,
                    address: 10,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        normal_write(&mut pio, SM0_BASE + SM_INSTR, jmp_pin_10 as u32);
        assert_eq!(
            pio.sm[0].pc, 10,
            "JMP PIN should see pin 5 high from last_gpio_in"
        );
    }

    // -----------------------------------------------------------------------
    // CR3: Forced PULL sets FDEBUG TXSTALL
    // -----------------------------------------------------------------------

    #[test]
    fn forced_pull_sets_fdebug_txstall() {
        let mut pio = PioBlock::new();
        let pull_block = encode(
            &PioInstruction {
                opcode: Opcode::Pull {
                    if_empty: false,
                    block: true,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        // Force execute PULL block on empty TX FIFO
        normal_write(&mut pio, SM0_BASE + SM_INSTR, pull_block as u32);
        // TXSTALL should be set for forced instructions too
        assert_ne!(
            pio.read_reg(FDEBUG) & (1 << 24),
            0,
            "TXSTALL[0] from forced PULL"
        );
        // Stall should be latched as ExecStall
        assert!(pio.sm[0].stall.is_some());
    }

    // -----------------------------------------------------------------------
    // CR4: INSTR_MEM alias writes
    // -----------------------------------------------------------------------

    #[test]
    fn instr_mem_set_alias() {
        let mut pio = PioBlock::new();
        // Normal write: set instruction to 0xE001
        normal_write(&mut pio, INSTR_MEM_BASE, 0xE001);
        assert_eq!(pio.instr_mem[0], 0xE001);
        // SET alias: OR in bits
        pio.write_reg(INSTR_MEM_BASE, 0x0010, WriteKind::Set, Tick::ZERO);
        assert_eq!(pio.instr_mem[0], 0xE011, "SET should OR bits");
        // CLR alias: clear bits
        pio.write_reg(INSTR_MEM_BASE, 0x0001, WriteKind::Clr, Tick::ZERO);
        assert_eq!(pio.instr_mem[0], 0xE010, "CLR should clear bits");
        // XOR alias
        pio.write_reg(INSTR_MEM_BASE, 0x00FF, WriteKind::Xor, Tick::ZERO);
        assert_eq!(pio.instr_mem[0], 0xE0EF, "XOR should flip bits");
    }

    // -----------------------------------------------------------------------
    // CR2-1: EXEC_STALLED bit in EXECCTRL reads
    // -----------------------------------------------------------------------

    #[test]
    fn exec_stalled_bit_in_execctrl() {
        let mut pio = PioBlock::new();
        // No stall initially
        assert_eq!(
            pio.read_reg(SM0_BASE + SM_EXECCTRL) & (1 << 31),
            0,
            "no EXEC_STALLED"
        );
        // Force a PULL block on empty TX → stall → ExecStall latched
        let pull_block = encode(
            &PioInstruction {
                opcode: Opcode::Pull {
                    if_empty: false,
                    block: true,
                },
                delay: 0,
                side_set: None,
            },
            SideSetConfig::none(),
        );
        normal_write(&mut pio, SM0_BASE + SM_INSTR, pull_block as u32);
        assert_ne!(
            pio.read_reg(SM0_BASE + SM_EXECCTRL) & (1 << 31),
            0,
            "EXEC_STALLED should be set"
        );
    }

    // -----------------------------------------------------------------------
    // CR2-2: SHIFTCTRL write doesn't flush FIFOs when join mode unchanged
    // -----------------------------------------------------------------------

    #[test]
    fn shiftctrl_atomic_fifo_clear_preserves_join() {
        let mut pio = PioBlock::new();
        let offset = SM0_BASE + SM_SHIFTCTRL;
        normal_write(&mut pio, offset, 1 << 30);
        normal_write(&mut pio, TXF0, 123);
        for expected in [3, 1] {
            pio.write_reg(offset, 1 << 31, WriteKind::Xor, Tick::ZERO);
            assert_eq!(pio.read_reg(offset) >> 30, expected);
        }
        assert_eq!(pio.fifo[0].tx_depth_config(), 8);
        assert_eq!(pio.fifo[0].tx_level(), 0);
    }

    #[test]
    fn shiftctrl_write_preserves_fifo_when_join_unchanged() {
        let mut pio = PioBlock::new();
        // Push data to TX FIFO
        normal_write(&mut pio, TXF0, 0xDEAD);
        assert_eq!(pio.fifo[0].tx_level(), 1);
        // Write SHIFTCTRL changing only autopush (no FJOIN change)
        let val = 1u32 << 16; // AUTOPUSH only
        normal_write(&mut pio, SM0_BASE + SM_SHIFTCTRL, val);
        assert!(pio.sm_config[0].autopush);
        assert_eq!(pio.fifo[0].tx_level(), 1, "TX FIFO should be preserved");
    }

    // -----------------------------------------------------------------------
    // CR2-4: SIDESET_COUNT=0 with SIDE_EN=1 gives total_bits=0
    // -----------------------------------------------------------------------

    #[test]
    fn sideset_count_zero_with_side_en_gives_zero_total_bits() {
        let mut pio = PioBlock::new();
        // Set SIDE_EN=1 via EXECCTRL
        let execctrl = 1u32 << 30;
        normal_write(&mut pio, SM0_BASE + SM_EXECCTRL, execctrl);
        // Set PINCTRL SIDESET_COUNT=0
        let pinctrl = 0u32; // all zeros
        normal_write(&mut pio, SM0_BASE + SM_PINCTRL, pinctrl);
        // total_bits should be 0 (no side-set at all, full 5-bit delay)
        assert_eq!(pio.sm_config[0].side_set.total_bits(), 0);
        assert_eq!(pio.sm_config[0].side_set.count, 0);
        assert!(
            !pio.sm_config[0].side_set.optional,
            "optional false when no side-set"
        );
        // But EXECCTRL readback still shows SIDE_EN=1
        assert_ne!(pio.read_reg(SM0_BASE + SM_EXECCTRL) & (1 << 30), 0);

        // Also test: set PINCTRL first, then EXECCTRL
        let mut pio2 = PioBlock::new();
        normal_write(&mut pio2, SM0_BASE + SM_PINCTRL, 0); // SIDESET_COUNT=0
        normal_write(&mut pio2, SM0_BASE + SM_EXECCTRL, 1u32 << 30); // SIDE_EN=1
        assert_eq!(pio2.sm_config[0].side_set.total_bits(), 0);
    }

    // -----------------------------------------------------------------------
    // CR2-3: SM_RESTART clears ISR data
    // -----------------------------------------------------------------------

    #[test]
    fn sm_restart_clears_isr() {
        let mut pio = PioBlock::new();
        pio.sm[0].isr = 0xBEEF;
        pio.sm[0].isr_shift_count = 16;
        pio.set_ctrl(0x11, Tick(0)); // enable + restart SM0
        assert_eq!(pio.sm[0].isr, 0, "ISR cleared by SM_RESTART");
        assert_eq!(pio.sm[0].isr_shift_count, 0, "ISR shift count cleared");
    }

    // -----------------------------------------------------------------------
    // has_irq_enabled — fast check for whether PIO IRQ settling is needed
    // -----------------------------------------------------------------------

    #[test]
    fn has_irq_enabled_default_false() {
        let pio = PioBlock::new();
        assert!(!pio.has_irq_enabled(), "no IRQs enabled by default");
    }

    #[test]
    fn has_irq_enabled_after_inte_set() {
        let mut pio = PioBlock::new();
        pio.write_reg(IRQ0_INTE, 0x001, WriteKind::Normal, Tick(0));
        assert!(pio.has_irq_enabled(), "IRQ0 INTE set should enable");
    }

    #[test]
    fn has_irq_enabled_after_intf_set() {
        let mut pio = PioBlock::new();
        pio.write_reg(IRQ0_INTF, 0x010, WriteKind::Normal, Tick(0));
        assert!(pio.has_irq_enabled(), "IRQ0 INTF force should enable");
    }

    #[test]
    fn has_irq_enabled_irq1() {
        let mut pio = PioBlock::new();
        pio.write_reg(IRQ1_INTE, 0x100, WriteKind::Normal, Tick(0));
        assert!(pio.has_irq_enabled(), "IRQ1 INTE set should enable");
    }

    #[test]
    fn has_irq_enabled_cleared_after_disable() {
        let mut pio = PioBlock::new();
        pio.write_reg(IRQ0_INTE, 0x001, WriteKind::Normal, Tick(0));
        assert!(pio.has_irq_enabled());
        // Clear by writing 0
        pio.write_reg(IRQ0_INTE, 0x000, WriteKind::Normal, Tick(0));
        assert!(
            !pio.has_irq_enabled(),
            "should be false after clearing INTE"
        );
    }

    #[test]
    fn irq_cache_tracks_all_four_registers() {
        let mut pio = PioBlock::new();
        assert!(!pio.has_irq_enabled());

        // Enable via IRQ1_INTE
        pio.write_reg(IRQ1_INTE, 0x001, WriteKind::Normal, Tick(0));
        assert!(pio.has_irq_enabled(), "IRQ1_INTE should enable");

        // Clear IRQ1_INTE, enable via IRQ0_INTF
        pio.write_reg(IRQ1_INTE, 0x000, WriteKind::Normal, Tick(0));
        pio.write_reg(IRQ0_INTF, 0x001, WriteKind::Normal, Tick(0));
        assert!(pio.has_irq_enabled(), "IRQ0_INTF should enable");

        // Clear IRQ0_INTF, enable via IRQ1_INTF
        pio.write_reg(IRQ0_INTF, 0x000, WriteKind::Normal, Tick(0));
        pio.write_reg(IRQ1_INTF, 0x001, WriteKind::Normal, Tick(0));
        assert!(pio.has_irq_enabled(), "IRQ1_INTF should enable");

        // Clear all — should be false
        pio.write_reg(IRQ1_INTF, 0x000, WriteKind::Normal, Tick(0));
        assert!(!pio.has_irq_enabled(), "all cleared");
    }

    #[test]
    fn irq_cache_survives_set_clr_aliases() {
        let mut pio = PioBlock::new();

        // SET alias
        pio.write_reg(IRQ0_INTE, 0x00F, WriteKind::Set, Tick(0));
        assert!(pio.has_irq_enabled());

        // CLR alias back to zero
        pio.write_reg(IRQ0_INTE, 0x00F, WriteKind::Clr, Tick(0));
        assert!(!pio.has_irq_enabled(), "CLR should update cache");

        // XOR alias to toggle on
        pio.write_reg(IRQ0_INTE, 0x001, WriteKind::Xor, Tick(0));
        assert!(pio.has_irq_enabled(), "XOR should update cache");
    }

    // -----------------------------------------------------------------------
    // PioRegMap — SoC-specific INTR/IRQ* offset divergence (P0)
    // -----------------------------------------------------------------------

    #[test]
    fn rp2040_and_rp2350_intr_offsets_diverge() {
        // The shape (7 contiguous u32 registers) is the same on both
        // SoCs, but RP2350 inserts the RXFx_PUTGETy/GPIOBASE block
        // ahead of INTR.
        assert_eq!(RP2040_PIO_MAP.intr, 0x128);
        assert_eq!(RP2350_PIO_MAP.intr, 0x16C);
        assert_eq!(RP2350_PIO_MAP.intr - RP2040_PIO_MAP.intr, 0x44);
        // All seven INTR-family registers shift by the same delta.
        let pairs = [
            (RP2040_PIO_MAP.irq0_inte, RP2350_PIO_MAP.irq0_inte),
            (RP2040_PIO_MAP.irq0_intf, RP2350_PIO_MAP.irq0_intf),
            (RP2040_PIO_MAP.irq0_ints, RP2350_PIO_MAP.irq0_ints),
            (RP2040_PIO_MAP.irq1_inte, RP2350_PIO_MAP.irq1_inte),
            (RP2040_PIO_MAP.irq1_intf, RP2350_PIO_MAP.irq1_intf),
            (RP2040_PIO_MAP.irq1_ints, RP2350_PIO_MAP.irq1_ints),
        ];
        for (rp2040, rp2350) in pairs {
            assert_eq!(rp2350 - rp2040, 0x44);
        }
        // GPIOBASE is RP2350-only and lives just below INTR.
        assert_eq!(RP2350_PIO_MAP.gpiobase, Some(0x168));
        assert_eq!(RP2040_PIO_MAP.gpiobase, None);
    }

    #[test]
    fn rp2350_block_intr_uses_2350_offsets() {
        let mut pio = PioBlockV1::new();
        // INTR write absorbed; reads compose from FIFO/IRQ state.
        // Reset state has all four TX FIFOs not-full → TXNFULL bits[7:4]=0xF.
        assert_eq!(pio.read_reg(RP2350_PIO_MAP.intr) & 0xF0, 0xF0);
        // RP2040 offset must NOT alias to the same register on a 2350 block.
        assert_eq!(pio.read_reg(RP2040_PIO_MAP.intr), 0);

        // IRQ0_INTE round-trips at the RP2350 offset (0x170).
        pio.write_reg(RP2350_PIO_MAP.irq0_inte, 0x00F, WriteKind::Normal, Tick(0));
        assert_eq!(pio.read_reg(RP2350_PIO_MAP.irq0_inte), 0x00F);
        assert!(pio.has_irq_enabled());

        // Writing to the RP2040 INTE offset on a 2350 block must NOT
        // touch IRQ0_INTE. Random storage access is disabled at reset.
        pio.write_reg(RP2040_PIO_MAP.irq0_inte, 0x0F0, WriteKind::Normal, Tick(0));
        assert_eq!(
            pio.read_reg(RP2350_PIO_MAP.irq0_inte),
            0x00F,
            "RP2040 offset must not clobber RP2350 INTE"
        );

        // IRQ0_INTS computes from INTR & INTE | INTF at the RP2350 offset.
        // TXNFULL[0..3] (bits 4..7) are asserted; with INTE=0x00F only
        // RXNEMPTY bits are enabled — none asserted at reset.
        assert_eq!(pio.read_reg(RP2350_PIO_MAP.irq0_ints), 0);
    }

    #[test]
    fn rp2350_block_irq1_intf_force_visible_in_ints() {
        let mut pio = PioBlockV1::new();
        pio.write_reg(RP2350_PIO_MAP.irq1_intf, 0x005, WriteKind::Normal, Tick(0));
        assert_eq!(pio.read_reg(RP2350_PIO_MAP.irq1_intf), 0x005);
        // INTF bits appear directly in INTS without INTE gating.
        assert_ne!(pio.read_reg(RP2350_PIO_MAP.irq1_ints) & 0x005, 0);
    }
}
