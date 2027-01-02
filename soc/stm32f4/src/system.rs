//! Single-core Cortex-M4F machine.
mod debug;
mod observe;
use crate::{
    bus::Stm32f4Bus,
    chip::F4Chip,
    cpu::{CpuState, DecodeCache},
    elf::{ElfError, ElfLoadResult},
    exception,
    f411::Stm32f411,
    poll_ff::{self, Backoff},
    sleep::SleepKind,
};
use mimop::lenient_mmio::{LenientBus, LenientMmio};
use mimop::{
    board::{FaultPolicy, MmioPolicy, OpLimitPolicy},
    bus::{BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::v7m::{
    cpu_bus::{AccessContext, CpuBus, CpuView},
    path_counters::PathCounters,
    scs::{MpuBank, Scs},
    sleep::SleepState,
    system::{self, Exit},
};
use mimop_cortex_m::v7m::{
    decode_cache::InsnFlags,
    execute::{CpuError, FusedState},
    fetch_policy::DirectFetch,
    state::ExecMode,
};
use mimop_stm32_common::lenient_policy::Stm32Policy;

pub type Stm32f411System = Stm32f4System<Stm32f411>;

/// Single-core STM32F4 machine.
pub struct Stm32f4System<C: F4Chip> {
    cpu: CpuState,
    debug: mimop::debug::DebugState,
    cache: DecodeCache,
    bus: Stm32f4Bus<C>,
    lenient_mmio: Option<Box<LenientMmio>>,
    scs: Scs<C>,
    tick: Tick,
    halt: Option<String>,
    executed: u64,
    path_counters: PathCounters,
    hse_hz: Option<u32>,
    fault_policy: FaultPolicy,
    sleep: SleepState<C>,
    boundary_dirty: bool,
    poll_ff_backoff: Backoff,
    op_limit_policy: OpLimitPolicy,
    op_limit_warnings: mimop::op_limits::OpLimitRecorder,
}
impl<C: F4Chip> Stm32f4System<C> {
    pub fn inject_reg_xor(
        &mut self,
        core: u8,
        reg: &str,
        xor: u32,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let mask = mimop::fault::register_xor_mask(reg, false)
            .ok_or_else(|| InputError::InvalidArgument(format!("register {reg}")))?;
        if core != 0 || xor == 0 || xor & !mask != 0 {
            return Err(InputError::InvalidArgument(format!(
                "register XOR {reg} on core {core}"
            )));
        }
        // Input events occur after a completed instruction, including any exception transition.
        let regs = &mut self.cpu.reg;
        match reg {
            "sp" => {
                let value = regs.sp() ^ xor;
                regs.set_sp(value);
            }
            "lr" => regs.r[14] ^= xor,
            "pc" => regs.r[15] ^= xor,
            "xpsr" => {
                let value = regs.xpsr() ^ xor;
                regs.restore_xpsr(value);
            }
            _ => {
                let n: usize = reg[1..]
                    .parse()
                    .map_err(|_| InputError::InvalidArgument(format!("register {reg}")))?;
                regs.r[n] ^= xor;
            }
        }
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
        Ok(())
    }

    pub fn inject_flash_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        if xor == 0 || addr < 0x0800_0000 || addr - 0x0800_0000 >= u64::from(C::FLASH_SIZE) {
            return Err(InputError::InvalidArgument(format!(
                "flash XOR at {addr:#x}"
            )));
        }
        let addr = addr as u32;
        let value = self
            .bus
            .peek(addr, 1)
            .ok_or_else(|| InputError::InvalidArgument(format!("flash address {addr:#x}")))?
            as u8
            ^ xor;
        self.bus.load_flash((addr - 0x0800_0000) as usize, &[value]);
        self.cache = DecodeCache::new();
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
        Ok(())
    }
    pub const SRAM_FAULT_BASE: u64 = 0x2000_0000;
    pub const SRAM_FAULT_LEN: u64 = C::SRAM_SIZE as u64;

    pub fn inject_sram_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        use mimop::bus::BusAccessor;
        if !(Self::SRAM_FAULT_BASE..Self::SRAM_FAULT_BASE + Self::SRAM_FAULT_LEN).contains(&addr)
            || xor == 0
        {
            return Err(InputError::InvalidArgument(format!(
                "SRAM XOR at {addr:#x}"
            )));
        }
        let addr = addr as u32;
        let value = self
            .bus
            .peek(addr, 1)
            .ok_or_else(|| InputError::InvalidArgument(format!("SRAM address {addr:#x}")))?
            as u8
            ^ xor;
        self.bus
            .write8(&(), addr, value)
            .map_err(|e| InputError::InvalidArgument(format!("{e:?}")))?;
        self.cache = DecodeCache::new();
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
        Ok(())
    }
    /// Create a machine with the optional HSE frequency.
    pub fn new(hse_hz: Option<u32>) -> Self {
        Self {
            cpu: fresh_cpu(),
            debug: Default::default(),
            cache: DecodeCache::new(),
            bus: Stm32f4Bus::new(hse_hz),
            lenient_mmio: None,
            scs: Scs::new(),
            tick: Tick(0),
            halt: None,
            executed: 0,
            path_counters: PathCounters::default(),
            hse_hz,
            fault_policy: FaultPolicy::Deliver,
            sleep: SleepState::default(),
            boundary_dirty: true,
            poll_ff_backoff: Backoff::default(),
            op_limit_policy: OpLimitPolicy::default(),
            op_limit_warnings: Default::default(),
        }
    }
    /// Load an ARM ELF into a fresh erased-flash machine at tick zero and boot its reset vector.
    pub fn load_elf(&mut self, bytes: &[u8]) -> Result<ElfLoadResult, ElfError> {
        let mmio_policy = self.mmio_policy();
        let op_limit_policy = self.op_limit_policy;
        let mut staged = Stm32f4Bus::new(self.hse_hz);
        let result = crate::elf::load_elf(&mut staged, bytes)?;
        staged.inherit_cables(&mut self.bus);
        staged.inherit_analog(&self.bus);
        self.bus = staged;
        self.set_mmio_policy(mmio_policy);
        self.op_limit_policy = op_limit_policy;
        self.op_limit_warnings = Default::default();
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        self.tick = Tick(0);
        self.executed = 0;
        self.path_counters = PathCounters::default();
        self.reset_core();
        self.boot_vectors().map_err(ElfError::Reset)?;
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        Ok(result)
    }
    /// Reset hardware and restart from flash vectors without rewinding virtual time.
    pub fn reset(&mut self) -> Result<(), String> {
        self.system_reset(mimop_stm32_common::ip::ResetCause::Pin)
    }
    pub fn last_watchdog_reset(&self) -> Option<(&'static str, Tick)> {
        self.bus.last_watchdog_reset
    }
    /// Stop the HSE clock while the clock security system watches it. Without
    /// CSSON and HSERDY the failure is not detected and nothing changes.
    pub fn inject_hse_failure(&mut self) -> bool {
        self.boundary_dirty = true;
        self.bus.fail_hse()
    }
    pub fn inject_watchdog_reset(&mut self) -> Result<(), String> {
        self.system_reset(mimop_stm32_common::ip::ResetCause::Iwdg)
    }
    fn system_reset(&mut self, cause: mimop_stm32_common::ip::ResetCause) -> Result<(), String> {
        let event = match cause {
            mimop_stm32_common::ip::ResetCause::Iwdg => Some(("IWDG", self.tick)),
            mimop_stm32_common::ip::ResetCause::Wwdg => Some(("WWDG", self.tick)),
            _ => self.bus.last_watchdog_reset,
        };
        self.reset_hardware(cause);
        self.bus.last_watchdog_reset = event;
        self.reset_core();
        self.boot_vectors()?;
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        Ok(())
    }
    fn reset_hardware(&mut self, cause: mimop_stm32_common::ip::ResetCause) {
        self.bus = self.bus.rebuilt_for_reset(self.hse_hz, self.tick, cause);
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_values();
        }
    }
    fn reset_core(&mut self) {
        self.debug.clear_skip();
        self.scs.reset_at(self.tick.0);
        self.cpu = fresh_cpu();
        self.cache = DecodeCache::new();
        self.halt = None;
        self.sleep = SleepState::default();
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
    }
    fn boot_vectors(&mut self) -> Result<(), String> {
        let sp = self.bus.peek(0, 4).ok_or("missing initial SP vector")?;
        let vector = self.bus.peek(4, 4).ok_or("missing reset vector")?;
        if vector & 1 == 0 {
            return Err(format!("reset vector {vector:#010x} has Thumb bit clear"));
        }
        self.cpu.set_sp_main(sp & !3);
        self.cpu.set_pc(vector & !1);
        Ok(())
    }
    fn flash_wait(&self) -> bool {
        self.bus.flash_interface().deadline().is_some() && self.probe_flash_read()
    }
    #[inline(never)]
    fn probe_flash_read(&self) -> bool {
        let mut probe = mimop_stm32_common::flash_wait::ReadProbe::new(|a, n| {
            if a & !0x08000000 < C::FLASH_SIZE {
                None
            } else {
                Some(self.peek(a, n).unwrap_or(0))
            }
        });
        let _ = mimop_cortex_m::v7m::execute::execute_one(&mut self.cpu.clone(), &mut probe, &());
        probe.blocked
    }

    /// Execute one instruction and service due serial events.
    pub fn step_one(&mut self) -> bool {
        self.step_one_impl::<false>()
    }
    fn step_one_impl<const DEBUG: bool>(&mut self) -> bool {
        if self.scs.mpu_enabled() {
            self.execute_checked::<DEBUG>()
        } else {
            self.execute::<false, DEBUG>()
        }
    }
    // Keep the checked executor out of the normal step.
    #[inline(never)]
    fn execute_checked<const DEBUG: bool>(&mut self) -> bool {
        self.execute::<true, DEBUG>()
    }
    fn execute<const CHECK: bool, const DEBUG: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            self.bus.set_now(self.tick);
            return false;
        }
        let deadline = self.service_boundary();
        self.after_boundary::<CHECK, DEBUG>(deadline)
    }
    fn after_boundary<const CHECK: bool, const DEBUG: bool>(
        &mut self,
        deadline: Option<Tick>,
    ) -> bool {
        if self.halt.is_some() {
            return false;
        }
        if self.sleep.kind.is_some() || self.flash_wait() {
            self.tick = Tick(self.tick.0 + 1);
            let _ = self.service_boundary();
            return self.halt.is_none();
        }
        let pc = self.cpu.pc();
        let context = AccessContext::current::<CHECK, _>(&self.cpu, &self.scs);
        let mut wrapper = CpuView::<_, CHECK, _>::new(&mut self.bus, &mut self.scs, context);
        wrapper.tick = self.tick;
        let mut fused = FusedState::new();
        let outcome = crate::cpu::execute::execute_one_cached_classified::<false, _, _, _>(
            &mut self.cpu,
            &mut wrapper,
            &(),
            &mut (),
            &mut self.cache,
            &mut DirectFetch,
            &mut fused,
        );
        let result = fused.finish(outcome);
        let touched = wrapper.touched_mmio || wrapper.touched_scs;
        let control_exit = wrapper.touched_scs
            || self.scs.has_control_request()
            || self.cpu.wfi_requested
            || self.cpu.wfe_requested
            || self.cpu.sev_requested
            || (self.cpu.mode() == ExecMode::Handler
                && mimop_cortex_m::v7m::exc_return::is_exc_return(self.cpu.pc()));
        self.tick = Tick(self.tick.0 + 1);
        self.executed += 1;
        if result.is_err() || control_exit {
            self.handle_exit::<DEBUG>(result, pc);
            if DEBUG && self.debug.trapped() {
                return false;
            }
        }
        if self.scs.systick_deadline() <= self.tick.0 {
            self.scs.consume_systick(self.tick.0);
            self.sleep.observe_pending(&self.scs);
        }
        let event_due = self.bus.set_now_with_deadline(self.tick, deadline);
        if touched || event_due {
            self.sample_irq_lines();
            self.sleep.observe_pending(&self.scs);
        }
        self.halt.is_none()
    }
    /// Host input must be arbitrated before the CLI can skip an idle interval.
    pub fn deep_sleep_deadline(&self) -> Option<u64> {
        (self.bus.stopped && !self.boundary_dirty)
            .then(|| self.bus.next_event().map_or(u64::MAX, |t| t.0))
    }
    /// Execute instructions through a shared CPU bus until the limit or a halt.
    pub fn run_until(&mut self, limit: Tick) {
        if self.debug.halted() {
            while self.tick < limit && self.halt.is_none() {
                self.bus.debug_watchdogs(self.tick, true);
                let end = self.bus.next_event().unwrap_or(limit).min(limit);
                self.tick = end;
                if self.bus.stopped {
                    self.service_boundary_impl::<false>();
                } else {
                    self.bus.set_now(end);
                    self.sample_irq_lines();
                }
            }
            // Resume and single-step must arbitrate before executing the next instruction.
            self.boundary_dirty = true;
            self.bus.debug_watchdogs(self.tick, false);
            return;
        }

        self.run_until_mode::<false>(limit);
    }
    fn run_until_mode<const DEBUG: bool>(&mut self, limit: Tick) {
        self.run_until_impl::<false, DEBUG>(limit);
    }

    pub fn run_until_clock_change(&mut self, limit: Tick) {
        self.run_until_impl::<true, false>(limit);
    }

    #[cold]
    #[inline(never)]
    fn run_until_lenient<const WATCH_CLOCK: bool, const DEBUG: bool>(
        &mut self,
        limit: Tick,
        hz: u32,
    ) {
        while self.tick < limit
            && (!WATCH_CLOCK || self.sys_clk_hz() == hz)
            && self.step_one_impl::<DEBUG>()
        {}
    }

    fn run_until_impl<const WATCH_CLOCK: bool, const DEBUG: bool>(&mut self, limit: Tick) {
        let hz = if WATCH_CLOCK { self.sys_clk_hz() } else { 0 };
        if self.lenient_mmio.is_some() {
            return self.run_until_lenient::<WATCH_CLOCK, DEBUG>(limit, hz);
        }
        if self.halt.is_some() {
            self.bus.set_now(self.tick);
            return;
        }
        self.bus.set_now(self.tick);
        let mut resumed = false;
        while self.tick < limit
            && self.halt.is_none()
            && (!DEBUG || !self.debug.trapped())
            && (!WATCH_CLOCK || self.sys_clk_hz() == hz)
        {
            let mut batch_limit = limit;
            if !std::mem::take(&mut resumed) {
                let _ = self.service_boundary();
                if self.halt.is_some() {
                    break;
                }
                if WATCH_CLOCK && self.sys_clk_hz() != hz {
                    batch_limit = Tick(self.tick.0 + 1);
                }
            }
            if self.sleep.kind.is_some() || self.flash_wait() {
                let serial = self.bus.next_event().map_or(batch_limit.0, |t| t.0);
                let before = self.tick.0;
                self.tick = Tick(batch_limit.0.min(serial).min(self.scs.systick_deadline()));
                self.path_counters.record_sleep(self.tick.0 - before);
                let _ = self.service_boundary();
                continue;
            }
            resumed = if self.scs.mpu_enabled() {
                self.run_checked_batch::<DEBUG>(batch_limit)
            } else {
                let privileged =
                    self.cpu.mode() == ExecMode::Handler || self.cpu.control() & 1 == 0;
                self.run_batch::<DEBUG, false, _>(batch_limit, privileged)
            };
        }
    }

    // Keep the checked executor out of the normal dispatch loop.
    #[inline(never)]
    fn run_checked_batch<const DEBUG: bool>(&mut self, limit: Tick) -> bool {
        let context = AccessContext::current::<true, _>(&self.cpu, &self.scs);
        self.run_batch::<DEBUG, true, _>(limit, context)
    }

    // SCS writes, privilege changes and exception transitions end the batch.
    // Poll proofs bypass the CPU view and cannot establish MPU permissions.
    fn run_batch<const DEBUG: bool, const CHECK: bool, P: Copy + Into<AccessContext>>(
        &mut self,
        limit: Tick,
        context: P,
    ) -> bool {
        let before = self.tick.0;
        let mut fused = FusedState::new();
        let serial_end = self.bus.next_event().map_or(limit, |due| due.min(limit));
        let mut batch_end = Tick(serial_end.0.min(self.scs.systick_deadline()));
        let try_poll = !CHECK && self.poll_ff_backoff.try_batch();
        if !CHECK && !try_poll {
            batch_end = Tick(
                batch_end.0.min(
                    self.tick
                        .0
                        .saturating_add(self.poll_ff_backoff.suppressed_batch_span()),
                ),
            );
        }
        let execute_end = if self.bus.flash_interface().deadline().is_some() {
            Tick(self.tick.0 + 1)
        } else {
            batch_end
        };
        let exit_flags = if self.cpu.mode() == ExecMode::Handler {
            InsnFlags::EXIT | InsnFlags::MAY_WRITE_PC
        } else {
            InsnFlags::EXIT
        };
        let (cold, paused) = {
            let mut wrapper = CpuView::<_, CHECK, _>::new(&mut self.bus, &mut self.scs, context);
            wrapper.poll_hint_ends_batch = try_poll;
            let cold = loop {
                let pc = self.cpu.pc();
                wrapper.tick = self.tick;
                let outcome = crate::cpu::execute::execute_one_cached_classified::<true, _, _, _>(
                    &mut self.cpu,
                    &mut wrapper,
                    &(),
                    &mut (),
                    &mut self.cache,
                    &mut DirectFetch,
                    &mut fused,
                );
                self.tick = Tick(self.tick.0 + 1);
                if outcome.is_fault() || outcome.flags().has(exit_flags) || wrapper.touched_scs {
                    break Some((pc, fused.finish(outcome)));
                }
                if outcome.flags().has(InsnFlags::MEM) && wrapper.needs_boundary {
                    break None;
                }
                if self.tick >= execute_end {
                    break None;
                }
            };
            (cold, wrapper.poll_paused)
        };
        // F4 batches retire exactly one instruction per tick before any poll skip.
        let ran = self.tick.0 - before;
        self.executed += ran;
        if !CHECK && cold.is_none() && paused && self.tick < batch_end {
            self.poll_pause(batch_end);
            // The paused read changed no boundary-visible state and a
            // proof only advances CPU state and tick inside the window,
            // so execution resumes without the tail or the boundary
            // service; the pause is not a batch exit.
            if self.tick < batch_end {
                self.path_counters.batched_ticks += ran;
                return true;
            }
        }
        self.path_counters.record_batch(ran);
        if let Some((pc, result)) = cold {
            self.handle_exit::<DEBUG>(result, pc);
        }
        self.scs.consume_systick(self.tick.0);
        self.bus.set_now(self.tick);
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        false
    }

    /// Prove and skip polling laps after a batch paused at a pollable read.
    #[cold]
    #[inline(never)]
    fn poll_pause(&mut self, batch_end: Tick) {
        let pc = self.cpu.pc();
        let skipped = poll_ff::fast_forward(
            &self.cpu,
            &mut self.cache,
            &self.bus,
            &self.scs,
            self.tick,
            batch_end,
            &mut self.poll_ff_backoff,
            &mut self.path_counters.poll_proof_attempts,
        );
        // A window too short for one lap says nothing about provability.
        if batch_end.0.saturating_sub(self.tick.0) >= 16 {
            self.poll_ff_backoff.finish_batch(skipped != 0, pc);
        }
        self.tick = Tick(self.tick.0 + skipped);
        self.executed += skipped;
        self.path_counters.poll_ff_ticks += skipped;
        self.path_counters.batched_ticks += skipped;
    }

    /// A reset wake bypasses normal exception delivery.
    #[cold]
    fn advance_deep_sleep(&mut self) -> bool {
        self.scs.skip_dwt_ticks(self.tick.0 - self.bus.now().0);
        let wake = self.bus.advance_stop(self.tick);
        if !self.bus.standby() {
            return false;
        }
        if let Some(cause) = mimop_stm32_common::power::reset(self.bus.iwdg.expired, wake)
            && let Err(e) = self.system_reset(cause)
        {
            self.halt = Some(e);
        }
        true
    }

    #[inline(always)]
    fn service_boundary(&mut self) -> Option<Tick> {
        self.service_boundary_impl::<true>()
    }

    #[inline(always)]
    fn service_boundary_impl<const DELIVER: bool>(&mut self) -> Option<Tick> {
        let mut deadline = self.bus.next_event();
        if !self.boundary_dirty
            && self.sleep.kind.is_none()
            && self.scs.systick_deadline() > self.tick.0
            && deadline.is_none_or(|due| due > self.tick)
            && !self.scs.any_pending()
        {
            return deadline;
        }
        self.boundary_dirty = false;
        if self.bus.stopped {
            if self.advance_deep_sleep() {
                return self.bus.next_event();
            }
            deadline = self.bus.next_event();
        }
        if self.bus.now() != self.tick && self.bus.set_now_with_deadline(self.tick, deadline) {
            deadline = self.bus.next_event();
        }
        if self.scs.systick_deadline() <= self.tick.0 {
            self.scs.consume_systick(self.tick.0);
        }
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        if !self.sleep.wake(&self.cpu, &self.scs) {
            return self.bus.next_event_if_dirty(deadline);
        }
        if self.bus.stopped {
            self.bus.resume_stop();
            self.scs.resume_systick(self.tick.0);
            deadline = self.bus.next_event();
        }
        if !DELIVER || !self.scs.any_pending() {
            return self.bus.next_event_if_dirty(deadline);
        }
        if let Some(n) = exception::choose(&self.cpu, &self.scs) {
            if let Err(reason) = exception::take(&mut self.cpu, &mut self.bus, &mut self.scs, n) {
                self.halt = Some(reason);
            } else {
                self.apply_exception_limits();
                self.sleep.event = true;
                self.sleep.observe_pending(&self.scs);
            }
        }
        self.bus.next_event_if_dirty(deadline)
    }

    fn sample_irq_lines(&mut self) {
        let watchdog = self.bus.irq_sample_mask() & crate::bus::IRQ_WATCHDOG != 0;
        if watchdog {
            if self.bus.iwdg.expired {
                if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::Iwdg) {
                    self.halt = Some(e);
                }
                return;
            }
            if self.bus.wwdg.expired {
                if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::Wwdg) {
                    self.halt = Some(e);
                }
                return;
            }
            const WWDG_IRQ: usize = 0;
            if self.bus.wwdg.read(mimop_stm32_common::ip::wwdg::CR)
                & mimop_stm32_common::ip::wwdg::WDGA
                != 0
            {
                self.scs.nvic.set_line(WWDG_IRQ, self.bus.wwdg.irq());
            }
        }
        if self.bus.exti_sample_pending() {
            self.sample_exti_inputs();
        }
        let mut sources = self.bus.irq_sample_mask();
        if sources != 0 {
            sources &= !crate::bus::IRQ_WATCHDOG;
            let mut rearm = if watchdog && self.scs.nvic.line_level(0) {
                crate::bus::IRQ_WATCHDOG
            } else {
                0
            };
            while sources != 0 {
                let source = sources.isolate_lowest_one();
                sources &= !source;
                match source {
                    crate::bus::IRQ_USB => {
                        let level = self.bus.usb_irq();
                        if C::NAME == "Stm32f446" {
                            for (n, base) in [19, 63].into_iter().enumerate() {
                                for (i, high) in self.bus.can.irqs(n).into_iter().enumerate() {
                                    self.scs.nvic.set_line(base + i, high);
                                    if high {
                                        rearm |= source;
                                    }
                                }
                            }
                        }
                        self.scs.nvic.set_line(67, level);
                        if level {
                            rearm |= source;
                        }
                    }
                    crate::bus::IRQ_FLASH => {
                        self.poll_ff_backoff = Backoff::default();
                        self.scs.nvic.set_line(4, self.bus.flash_interface().irq());
                    }
                    crate::bus::IRQ_EXTI => {
                        // An asserted EXTI line re-pends after an ICPR clear.
                        self.bus.take_exti_irq_dirty();
                        let exti = self.bus.exti();
                        for (irq, mask) in [
                            (1, 1 << 16),
                            (2, 1 << 21),
                            (3, 1 << 22),
                            (6, 1 << 0),
                            (7, 1 << 1),
                            (8, 1 << 2),
                            (9, 1 << 3),
                            (10, 1 << 4),
                            (23, 0x3e0),
                            (40, 0xfc00),
                            (41, 1 << 17),
                            (42, 1 << 18),
                        ] {
                            let level = exti.irq(mask);
                            self.scs.nvic.set_line(irq, level);
                            if level {
                                rearm |= source;
                            }
                        }
                    }
                    crate::bus::IRQ_CSS => {
                        // The NMI repeats until firmware clears CSSF (RM0383 §6.2.7).
                        let failed = self.bus.clock_failed();
                        self.scs.hold_nmi(failed);
                        if failed {
                            rearm |= source;
                        }
                    }
                    crate::bus::IRQ_ADC => {
                        let level = self.bus.sample_adc_irq();
                        self.scs.nvic.set_line(18, level);
                        if level {
                            rearm |= source;
                        }
                    }
                    crate::bus::IRQ_PORTS => {
                        if self
                            .bus
                            .sample_ports(|irq, level| self.scs.nvic.set_line(irq, level))
                        {
                            rearm |= crate::bus::IRQ_PORTS_HELD;
                        }
                    }
                    crate::bus::IRQ_PORTS_HELD => {
                        // ICPR clears pending, not the sampled peripheral level.
                        self.scs.nvic.repend_held();
                        rearm |= source;
                    }
                    crate::bus::IRQ_SERIAL | crate::bus::IRQ_TIM | crate::bus::IRQ_DMA => {
                        if self.bus.sample_irq_group(source, |irq, level| {
                            self.scs.nvic.set_line(irq, level)
                        }) {
                            rearm |= source;
                        }
                    }
                    _ => {}
                }
            }
            self.bus.finish_irq_sample(rearm);
        }
        if self.bus.attention_pending() {
            self.service_bus_attention();
        }
    }

    // Preserve F411 halt precedence: strict limits take priority over unsupported operations.
    #[cold]
    fn service_bus_attention(&mut self) {
        if self.bus.has_op_limits() {
            self.op_limit_warnings.apply(
                self.op_limit_policy,
                self.bus.take_op_limits(),
                self.tick.0,
                self.cpu.pc(),
                &mut self.halt,
            );
        }
        if self.halt.is_none()
            && let Some(reason) = self.bus.take_unsupported()
        {
            self.halt = Some(format!("{reason} at PC {:#010x}", self.cpu.pc()));
        }
    }

    #[cold]
    fn sample_exti_inputs(&mut self) {
        if self.bus.sample_exti() {
            self.sleep.event = true;
        }
        if let Some(reason) = self.bus.take_unsupported() {
            self.halt = Some(format!("{reason} at PC {:#010x}", self.cpu.pc()));
        }
    }

    #[cold]
    #[inline(never)]
    fn retry_unmapped_step<const CHECK: bool>(
        &mut self,
        pc: u32,
    ) -> Result<(), CpuError<mimop_cortex_m::v7m::CortexM4F>> {
        let context = AccessContext::current::<CHECK, _>(&self.cpu, &self.scs);
        let mut inner = CpuView::<_, CHECK, _>::new(&mut self.bus, &mut self.scs, context);
        inner.tick = Tick(self.tick.0 - 1);
        let mut wrapper = LenientBus::new(
            inner,
            self.lenient_mmio.as_mut().expect("lenient MMIO enabled"),
            pc,
            self.tick.0 - 1,
            Stm32Policy::<C>::new(),
        );
        let mut fused = FusedState::new();
        let outcome = crate::cpu::execute::execute_one_cached_classified::<false, _, _, _>(
            &mut self.cpu,
            &mut wrapper,
            &(),
            &mut (),
            &mut self.cache,
            &mut DirectFetch,
            &mut fused,
        );
        fused.finish(outcome)
    }

    #[cold]
    #[inline(never)]
    fn retry_unmapped_error(
        &mut self,
        error: CpuError<mimop_cortex_m::v7m::CortexM4F>,
        pc: u32,
    ) -> Result<(), CpuError<mimop_cortex_m::v7m::CortexM4F>> {
        if matches!(&error, CpuError::BusError(BusError::Unmapped { .. }))
            && self.lenient_mmio.is_some()
        {
            if self.scs.mpu_enabled() {
                self.retry_unmapped_step::<true>(pc)
            } else {
                self.retry_unmapped_step::<false>(pc)
            }
        } else {
            Err(error)
        }
    }

    #[cold]
    fn handle_exit<const DEBUG: bool>(
        &mut self,
        result: Result<(), CpuError<mimop_cortex_m::v7m::CortexM4F>>,
        pc: u32,
    ) {
        if DEBUG && matches!(result, Err(CpuError::Breakpoint { .. })) && self.debug_bkpt() {
            return;
        }
        if let Err(error) = result
            && self.handle_error(error, pc)
        {
            return;
        }
        if self.cpu.mode() == ExecMode::Handler
            && mimop_cortex_m::v7m::exc_return::is_exc_return(self.cpu.pc())
        {
            if let Err(reason) =
                exception::return_from(&mut self.cpu, &mut self.bus, &mut self.scs, pc)
            {
                self.halt = Some(reason);
                return;
            }
            self.apply_exception_limits();
            self.sleep.event = true;
            if let Some(reason) =
                system::sleep_on_exit(self.cpu.mode(), &self.scs, &mut self.sleep, pc)
            {
                self.halt = Some(reason);
            }
        }
        match system::take_control(
            &mut self.cpu,
            &mut self.scs,
            &mut self.sleep,
            pc,
            self.bus.attention_mut(),
        ) {
            None => {}
            Some(Exit::Halt(reason)) => self.halt = Some(reason),
            Some(Exit::Reset) => self.handle_reset_exit(),
        }
        if self.sleep.kind.is_some() && self.scs.scr() & 4 != 0 && self.halt.is_none() {
            self.bus.set_now(self.tick);
            self.scs.consume_systick(self.tick.0);
            self.sample_irq_lines();
            self.sleep.observe_pending(&self.scs);
            if !self.sleep.wake(&self.cpu, &self.scs) {
                if self.bus.low_power_reset() {
                    if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::LowPower)
                    {
                        self.halt = Some(e);
                    }
                    return;
                }
                match self.bus.enter_stop() {
                    Ok(()) => self.scs.pause_systick(self.tick.0),
                    Err(e) => {
                        self.sleep.kind = None;
                        self.halt = Some(e);
                    }
                }
            }
        }
    }

    #[inline]
    fn apply_exception_limits(&mut self) {
        if self.scs.exception_limits_pending() {
            self.report_exception_limits();
        }
    }

    #[cold]
    #[inline(never)]
    fn report_exception_limits(&mut self) {
        self.scs.apply_exception_limits(
            &mut self.op_limit_warnings,
            self.op_limit_policy,
            self.tick.0,
            self.cpu.pc(),
            &mut self.halt,
        );
    }

    #[cold]
    fn transfer_scs_op_limits(&mut self) {
        self.bus.push_op_limits(self.scs.take_op_limits());
    }

    // Faults and resets are rarer than exception returns, which FreeRTOS takes
    // on every context switch; keeping them out of `handle_exit` keeps its
    // frame small for that common exit.
    #[cold]
    #[inline(never)]
    fn handle_error(&mut self, error: CpuError<mimop_cortex_m::v7m::CortexM4F>, pc: u32) -> bool {
        let Err(error) = self.retry_unmapped_error(error, pc) else {
            return false;
        };
        if let Some(reason) = system::silicon_halt(&error, pc, C::unmodelled_silicon) {
            self.halt = Some(reason);
            return true;
        }
        if self.fault_policy == FaultPolicy::Deliver
            && let Some((n, bits, bfar)) = exception::classify(&error)
        {
            if let Err(reason) =
                exception::fault(&mut self.cpu, &mut self.bus, &mut self.scs, n, bits, bfar)
            {
                self.halt = Some(reason);
            } else {
                self.apply_exception_limits();
                self.sleep.event = true;
            }
            return true;
        }
        self.halt = Some(system::cpu_halt(&error, pc));
        true
    }

    #[cold]
    #[inline(never)]
    fn handle_reset_exit(&mut self) {
        if let Err(error) = self.system_reset(mimop_stm32_common::ip::ResetCause::Software) {
            self.halt = Some(error);
        }
    }

    /// Capture a side-effect-free state view at the current virtual tick.
    pub fn snapshot(&self) -> crate::snapshot::Stm32f4Snapshot<C> {
        crate::snapshot::Stm32f4Snapshot::capture(self)
    }
    /// Report whether execution has stopped.
    pub fn is_halted(&self) -> bool {
        self.halt.is_some()
    }
    /// Report whether the core is waiting for an event or exception.
    pub fn is_sleeping(&self) -> bool {
        self.sleep.kind.is_some()
    }
    /// Capture the architected sleep kind.
    pub fn sleep_kind(&self) -> Option<SleepKind> {
        self.sleep.kind
    }
    /// Capture the architected event register.
    pub fn event_register(&self) -> bool {
        self.sleep.event
    }
    /// Describe the current halt.
    pub fn halt_reason(&self) -> Option<&str> {
        self.halt.as_deref()
    }
    /// Read elapsed HCLK instruction ticks.
    pub fn current_tick(&self) -> Tick {
        self.tick
    }
    /// Count executed instructions since construction or the last ELF load.
    pub fn executed_instructions(&self) -> u64 {
        self.executed
    }
    /// Instructions executed through multi-instruction `run_until` batches.
    pub fn batched_ticks(&self) -> u64 {
        self.path_counters.batched_ticks
    }
    /// Instruction ticks skipped by proven polling laps inside batches.
    pub fn poll_ff_ticks(&self) -> u64 {
        self.path_counters.poll_ff_ticks
    }

    /// Diagnostic count of polling-lap proof attempts.
    pub fn poll_proof_attempts(&self) -> u64 {
        self.path_counters.poll_proof_attempts
    }
    /// Number of `run_until` instruction batches completed.
    pub fn batch_exits(&self) -> u64 {
        self.path_counters.batch_exits
    }
    /// Virtual ticks skipped while sleeping inside `run_until`.
    pub fn sleep_ff_ticks(&self) -> u64 {
        self.path_counters.sleep_ff_ticks
    }
    /// Inspect CPU state.
    pub fn cpu(&self) -> &CpuState {
        &self.cpu
    }
    /// Modify CPU state for debugging or setup.
    pub fn cpu_mut(&mut self) -> &mut CpuState {
        &mut self.cpu
    }
    /// Expose synchronous fault delivery policy for snapshots.
    pub fn fault_policy(&self) -> FaultPolicy {
        self.fault_policy
    }
    /// Select whether synchronous faults halt before delivery.
    pub fn set_fault_policy(&mut self, policy: FaultPolicy) {
        self.fault_policy = policy;
    }
    /// Select whether unmodelled device peripherals fault or act as plain registers.
    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) {
        match policy {
            MmioPolicy::Strict => self.lenient_mmio = None,
            MmioPolicy::Lenient if self.lenient_mmio.is_none() => {
                self.lenient_mmio = Some(Box::new(LenientMmio::with_reset_values(C::RESET_VALUES)))
            }
            MmioPolicy::Lenient => {}
        }
    }
    /// Report the active unmodelled-MMIO policy.
    pub fn mmio_policy(&self) -> MmioPolicy {
        if self.lenient_mmio.is_some() {
            MmioPolicy::Lenient
        } else {
            MmioPolicy::Strict
        }
    }
    pub fn set_op_limit_policy(&mut self, policy: OpLimitPolicy) {
        self.op_limit_policy = policy;
    }
    pub fn op_limit_policy(&self) -> OpLimitPolicy {
        self.op_limit_policy
    }
    pub fn op_limit_warnings(&self) -> Vec<String> {
        self.op_limit_warnings.warning_lines()
    }
    /// Number of distinct lenient MMIO accesses recorded.
    pub fn lenient_mmio_warning_count(&self) -> usize {
        self.lenient_mmio
            .as_deref()
            .map_or(0, |mmio| mmio.warnings().len())
    }

    /// Return lenient MMIO diagnostics starting at an index.
    pub fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.lenient_mmio.as_deref().map_or_else(Vec::new, |mmio| {
            mmio.warnings()
                .get(start..)
                .unwrap_or_default()
                .iter()
                .map(ToString::to_string)
                .collect()
        })
    }

    /// Return first-access diagnostics recorded by lenient MMIO mode.
    pub fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.lenient_mmio
            .as_deref()
            .map_or_else(Vec::new, LenientMmio::warning_lines)
    }
    /// Inspect memory and peripherals.
    pub fn bus(&self) -> &Stm32f4Bus<C> {
        &self.bus
    }
    /// Modify memory and peripherals for setup.
    pub fn bus_mut(&mut self) -> &mut Stm32f4Bus<C> {
        self.boundary_dirty = true;
        &mut self.bus
    }
    /// Inject a host byte at a routed RX pad and latch its interrupt level.
    pub fn inject_rx_on_pin(&mut self, port: crate::gpio::PortId, pin: usize, data: u16) -> bool {
        let accepted = self.bus.inject_rx_on_pin(port, pin, data, self.tick);
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        accepted
    }
    /// Queue a host wire frame at a routed RX pad.
    pub fn push_rx_on_pin(
        &mut self,
        port: crate::gpio::PortId,
        pin: usize,
        data: u16,
        at: Tick,
    ) -> bool {
        let accepted = self.bus.push_rx_on_pin(port, pin, data, at);
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        accepted
    }
    pub fn push_rx_error_on_pin(
        &mut self,
        port: crate::gpio::PortId,
        pin: usize,
        data: u16,
        error: mimop::fault::UartLineError,
        at: Tick,
    ) -> bool {
        let accepted = self.bus.push_rx_error_on_pin(port, pin, data, error, at);
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        accepted
    }

    /// Instance connection without AF checks. GPIO chip select is active low.
    pub fn attach_spi_component(
        &mut self,
        id: crate::spi::SpiId,
        model: crate::spi::SpiComponent,
        cs: Option<(crate::gpio::PortId, usize)>,
    ) -> usize {
        self.bus.attach_spi_component(id, model, cs)
    }
    pub fn attach_spi_component_routed(
        &mut self,
        id: crate::spi::SpiId,
        model: crate::spi::SpiComponent,
        cs: Option<crate::gpio::Pad>,
        pads: crate::spi::SpiPads,
    ) -> usize {
        self.bus.attach_spi_component_routed(id, model, cs, pads)
    }
    pub fn attach_i2c_component_routed(
        &mut self,
        id: crate::i2c::I2cId,
        model: crate::i2c::I2cComponent,
        pads: (crate::gpio::Pad, crate::gpio::Pad),
    ) -> usize {
        self.bus.attach_i2c_component_routed(id, model, pads)
    }
    pub fn spi_port(&self, id: crate::spi::SpiId) -> &crate::spi::SpiPort {
        self.bus.spi_port(id)
    }
    /// Instance connection without AF checks.
    pub fn attach_i2c_component(
        &mut self,
        id: crate::i2c::I2cId,
        model: crate::i2c::I2cComponent,
    ) -> usize {
        self.bus.attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: crate::i2c::I2cId) -> &crate::i2c::I2cPort {
        self.bus.i2c_port(id)
    }
    /// Inspect system control state.
    pub fn scs(&self) -> &Scs<C> {
        &self.scs
    }
    /// Allow host setup of system control state before execution.
    pub fn scs_mut(&mut self) -> &mut Scs<C> {
        self.boundary_dirty = true;
        self.bus.invalidate_exti_irq();
        &mut self.scs
    }
    /// Read current HCLK; firmware SYSCLK switches change this value.
    pub fn sys_clk_hz(&self) -> u32 {
        self.bus.rcc().clocks().hclk_hz
    }
    /// Inspect memory without bus side effects.
    pub fn peek(&self, address: u32, width: usize) -> Option<u32> {
        self.bus.peek(address, width)
    }
    /// Read a word through the CPU memory view.
    pub fn cpu_read32(&mut self, address: u32) -> Result<u32, BusError> {
        let mut wrapper = CpuBus::new(&mut self.bus, &mut self.scs, true);
        wrapper.tick = self.tick;
        if let Some(store) = self.lenient_mmio.as_mut() {
            store.without_warning_records(|store| {
                LenientBus::new(
                    wrapper,
                    store,
                    self.cpu.pc(),
                    self.tick.0,
                    Stm32Policy::<C>::new(),
                )
                .read32(&(), address)
            })
        } else {
            wrapper.read32(&(), address)
        }
    }
    /// Write a word through the CPU memory view.
    pub fn cpu_write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.cpu_write_sized(address, &value.to_le_bytes())
    }
    fn cpu_write_sized(&mut self, address: u32, data: &[u8]) -> Result<(), BusError> {
        self.boundary_dirty = true;
        let mut wrapper = CpuBus::new(&mut self.bus, &mut self.scs, true);
        wrapper.tick = self.tick;
        let result = if let Some(store) = self.lenient_mmio.as_mut() {
            store.without_warning_records(|store| {
                Self::write_bus(
                    &mut LenientBus::new(
                        wrapper,
                        store,
                        self.cpu.pc(),
                        self.tick.0,
                        Stm32Policy::<C>::new(),
                    ),
                    address,
                    data,
                )
            })
        } else {
            Self::write_bus(&mut wrapper, address, data)
        };
        self.transfer_scs_op_limits();
        result
    }
}
fn fresh_cpu() -> CpuState {
    CpuState {
        reg: Default::default(),
        wfe_requested: false,
        wfi_requested: false,
        sev_requested: false,
        coproc: (),
        local_monitor: None,
        observe: Default::default(),
    }
}

impl<C: F4Chip> Stm32f4System<C> {
    /// Capture state at a public execution boundary.
    pub fn to_state(&self) -> Result<crate::state::Stm32f4State<C>, mimop::state::StateError> {
        use mimop::state::StateError;
        let Self {
            cpu,
            debug: _, // Host session survives restores but is never serialized.
            cache: _, // cache: a cold DecodeCache::new() is safe
            bus,
            lenient_mmio,
            scs,
            tick,
            halt,
            executed,         // public instruction counter reported by Board
            path_counters: _, // diagnostic counters
            hse_hz,
            fault_policy,
            sleep,
            boundary_dirty: _,  // cache: true forces boundary resampling
            poll_ff_backoff: _, // performance-only polling hint
            op_limit_policy,
            op_limit_warnings,
        } = self;
        if scs.has_unsupported_state() {
            return Err(StateError::Unsupported(
                "pending unsupported SCS access".into(),
            ));
        }
        let mut bus = bus.clone();
        if bus.flash_interface().deadline().is_some() {
            bus.set_now(self.tick);
        }
        bus.canonicalize_state();
        bus.iwdg.sync(self.tick.0);
        bus.wwdg.sync(self.tick.0);
        Ok(crate::state::Stm32f4State {
            cpu: cpu.clone(),
            bus,
            lenient_mmio: lenient_mmio.as_deref().map(LenientMmio::to_state),
            scs: scs.clone(),
            tick: *tick,
            halt: halt.clone(),
            executed: *executed,
            hse_hz: *hse_hz,
            fault_policy: *fault_policy,
            sleep: sleep.clone(),
            op_limit_policy: *op_limit_policy,
            op_limit_warnings: op_limit_warnings.to_state(),
        })
    }

    /// Validate memory geometry and restore deadline caches to dirty.
    pub fn from_state(
        state: crate::state::Stm32f4State<C>,
    ) -> Result<Self, mimop::state::StateError> {
        use mimop::state::StateError;
        if state.bus.stopped && (state.sleep.kind.is_none() || state.scs.scr() & 4 == 0) {
            return Err(StateError::InvalidState("F4 Stop".into()));
        }
        if state.hse_hz != state.bus.rcc().hse_hz() {
            return Err(StateError::InvalidState(
                "inconsistent HSE frequency".into(),
            ));
        }
        if mimop::state::RestoreState::validate_restored(&state.bus).is_err() {
            return Err(StateError::InvalidState(format!(
                "{} memory geometry",
                C::NAME.to_ascii_uppercase()
            )));
        }
        if let Some(mpu) = state.scs.mpu() {
            mpu.validate()
                .map_err(|reason| mimop::state::StateError::InvalidState(reason.into()))?;
        }
        system::validate_monitor(&state.cpu)?;
        system::validate_nvic(&state.scs)?;
        let mut system = Self::new(state.hse_hz);
        system.lenient_mmio = state
            .lenient_mmio
            .map(|state| LenientMmio::from_state(state, C::RESET_VALUES, Stm32Policy::<C>::decode))
            .transpose()?
            .map(Box::new);
        system.cpu = state.cpu;
        system.bus = state.bus;
        mimop::state::RestoreState::rebuild_caches(&mut system.bus);
        system.scs = state.scs;
        system.tick = state.tick;
        system.halt = state.halt;
        system.executed = state.executed;
        system.hse_hz = state.hse_hz;
        system.fault_policy = state.fault_policy;
        system.sleep = state.sleep;
        system.op_limit_policy = state.op_limit_policy;
        system.op_limit_warnings =
            mimop::op_limits::OpLimitRecorder::from_state(state.op_limit_warnings);
        system.boundary_dirty = true;
        Ok(system)
    }

    /// Fork architectural state; host pad edge recording starts disabled in the copy.
    pub fn fork(&self) -> Result<Self, mimop::state::StateError> {
        Self::from_state(self.to_state()?)
    }
}

impl<C: F4Chip> mimop::state::SaveState for Stm32f4System<C> {
    fn save_state_with(
        &self,
        codec: mimop::state::StateCodec,
    ) -> Result<Vec<u8>, mimop::state::StateError> {
        mimop::state::encode_state_with(
            mimop::state::StateMeta {
                id: C::STATE_ID,
                variant: &[],
                schema_version: C::STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &self.to_state()?,
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), mimop::state::StateError> {
        let (_, state) = mimop::state::decode_state(bytes, C::STATE_ID, C::STATE_SCHEMA_VERSION)?;
        let mut restored = Self::from_state(state)?;
        restored.debug = std::mem::take(&mut self.debug);
        restored.debug.clear_skip();
        *self = restored;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_boundaries_match_full_sampling() {
        use mimop::state::{RestoreState, SaveState};
        let mut sys = Stm32f411System::new(None);
        let mut full = Stm32f411System::new(None);
        let mut seed = 0xa5ca_1137u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        use crate::{
            gpio::PortId, i2c::I2cId, memory_map as m, spi::SpiId, tim::TimId, usart::UsartId,
        };
        let mut bases = vec![
            m::DMA1_BASE,
            m::DMA2_BASE,
            m::ADC1_BASE,
            m::ADC_COMMON_BASE,
            m::SYSCFG_BASE,
            m::EXTI_BASE,
            m::PWR_BASE,
            0x4000_2c00,
            0x4000_3000,
            m::FLASH_INTERFACE_BASE,
            0x5000_0000,
            m::DBGMCU_BASE,
        ];
        bases.extend(PortId::ALL.map(PortId::base));
        bases.extend(TimId::ALL.map(TimId::base));
        bases.extend(SpiId::ALL.map(SpiId::base));
        bases.extend(I2cId::ALL.map(I2cId::base));
        bases.extend(UsartId::F411.map(UsartId::base));
        let gates = [0x4002_3830, 0x4002_3834, 0x4002_3840, 0x4002_3844];
        let resets = [0x4002_3810, 0x4002_3814, 0x4002_3820, 0x4002_3824];
        for step in 0..2048 {
            let mut write = |a, v| sys.bus.write32(&(), a, v).unwrap();
            match step % 128 {
                i @ 0..=3 => write(gates[i as usize], u32::MAX),
                4 => write(0x4000_3000, 0xcccc),
                5 => write(0x4000_2c00, 0xff),
                6 => write(0xe004_2008, 0x1800),
                7 | 12 => sys.bus.debug_watchdogs(sys.tick, step % 128 == 7),
                8 => write(0x4000_440c, 0x2088),
                9 => write(0x4000_4404, random()),
                10 => write(0x4000_0000, 1),
                11 => write(0x4000_000c, 1),
                13 => sys.restore_state(&sys.save_state().unwrap()).unwrap(),
                14 => write(0x4000_7000, 0),
                15 if step == 15 => {
                    sys.bus.load_sram(0, &0xbf30u16.to_le_bytes());
                    sys.cpu.set_pc(0x2000_0000);
                    sys.cpu_write32(0xe000_ed10, 4).unwrap();
                    sys.run_until(Tick(2));
                    assert!(sys.is_sleeping());
                    sys.reset().unwrap();
                }
                16 => write(m::FLASH_INTERFACE_BASE + 4, 0x4567_0123),
                17 => write(m::FLASH_INTERFACE_BASE + 4, 0xcdef_89ab),
                18 => write(m::FLASH_INTERFACE_BASE + 16, 0x0100_0201),
                19 => write(m::FLASH_BASE + step * 4, random()),
                20 => write(SpiId::One.base(), 0x344),
                21 => write(SpiId::One.base() + 4, 0x40),
                22 => write(SpiId::One.base() + 12, random() & 255),
                23 => write(I2cId::One.base() + 0x1c, 16),
                24 => write(I2cId::One.base(), 0x101),
                25 => write(m::USART2_BASE + 8, 16),
                26 => write(m::USART2_BASE + 4, random()),
                27 => sys.restore_state(&sys.save_state().unwrap()).unwrap(),
                28 => {
                    sys.tick.0 += u64::from(random() % 256 + 1);
                    sys.bus.set_now(sys.tick);
                }
                96..=99 => write(gates[step as usize % 4], random()),
                100..=103 => write(resets[step as usize % 4], random()),
                104..=107 => write(resets[step as usize % 4], 0),
                _ if random() % 4 == 0 => {
                    sys.tick.0 += u64::from(random() % 500);
                    sys.bus.set_now(sys.tick);
                }
                _ => {
                    let a = bases[step as usize % bases.len()] + (random() % 6) * 4;
                    if random() & 1 == 0 {
                        let v = random();
                        let v = match a {
                            // A circular memory-to-memory request can never quiesce.
                            0x4002_6010 | 0x4002_6410 => {
                                v & !(crate::dma::bit::CR_CIRC | crate::dma::bit::CR_DBM)
                            }
                            0x4002_6014 | 0x4002_6414 => v & 15,
                            _ => v,
                        };
                        let _ = sys.bus.write32(&(), a, v);
                    } else {
                        let _ = sys.bus.read32(&(), a);
                    }
                }
            }
            full.bus = sys.bus.clone();
            full.tick = sys.tick;
            full.bus.rebuild_caches();
            assert_eq!(
                sys.bus.next_event(),
                full.bus.next_event(),
                "deadline at {step}"
            );
            sys.sample_irq_lines();
            full.sample_irq_lines();
            for irq in 0..crate::f411::nvic::IRQ_COUNT {
                assert_eq!(
                    sys.scs.nvic.line_level(irq),
                    full.scs.nvic.line_level(irq),
                    "IRQ {irq} at {step}"
                );
            }
        }
    }

    #[test]
    fn cold_loop_stays_resident() {
        // Period 31 distinguishes aliases at both 8 and 16 KiB.
        let mut code: Vec<u16> = (0..12 * 1024).map(|i| 0x3001 + i % 31).collect();
        code.push(0x4738); // BX r7
        let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
        const SRAM: u32 = 0x2000_0000;
        let mut sys = Stm32f411System::new(None);
        sys.bus.load_sram(0, &bytes);
        sys.cpu.set_pc(SRAM);
        sys.cpu.r[7] = SRAM | 1;
        sys.run_until(mimop::time::Tick(code.len() as u64));
        assert_eq!(sys.cpu.pc(), SRAM);
        let cache = &sys.cache;
        for (i, &op) in code.iter().enumerate() {
            let pc = SRAM + 2 * i as u32;
            assert!(cache.contains_fetched(pc, op, None), "miss at {pc:#x}");
        }
    }

    #[test]
    fn pending_bus_halt_round_trips() {
        use mimop::state::SaveState;

        let mut source = Stm32f411System::new(None);
        source
            .bus
            .attention_mut()
            .set_unsupported("unsupported: test".into());
        let mut restored = Stm32f411System::new(None);
        restored
            .restore_state(&source.save_state().unwrap())
            .unwrap();
        assert!(restored.bus.attention_pending());
        let pc = restored.cpu.pc();
        restored.sample_irq_lines();
        assert_eq!(
            restored.halt,
            Some(format!("unsupported: test at PC {pc:#010x}"))
        );
    }

    #[test]
    fn simultaneous_bus_events() {
        for policy in [OpLimitPolicy::Strict, OpLimitPolicy::Warn] {
            let mut system = Stm32f411System::new(None);
            // Clear the initial EXTI sample so sample_exti_inputs does not take the test reason.
            system.sample_irq_lines();
            system.op_limit_policy = policy;
            let pc = system.cpu.pc();
            system
                .bus
                .attention_mut()
                .set_unsupported("unsupported: test".into());
            system
                .bus
                .push_op_limits(vec![("limit".into(), "details".into())]);
            system.sample_irq_lines();
            let expected = format!("unsupported: test at PC {pc:#010x}");
            let expected = if policy == OpLimitPolicy::Strict {
                assert_eq!(
                    system.bus.take_unsupported().as_deref(),
                    Some("unsupported: test")
                );
                format!(
                    "unsupported: limit at PC {pc:#010x} (run with --op-limits warn to continue)"
                )
            } else {
                expected
            };
            assert_eq!(system.halt, Some(expected));
            assert_eq!(
                system.op_limit_warnings.warnings().len(),
                usize::from(policy == OpLimitPolicy::Warn)
            );
            assert!(!system.bus.has_op_limits());
        }
    }
}

pub use mimop_stm32_common::bmp;
mimop_stm32_common::impl_bmp_machine! { [<C:F4Chip>] Stm32f4System<C>,4,C::DBGMCU_IDCODE&4095,
 fn mapped(&mut self,_ap:u8,a:u32)->Option<u32>{bmp::component(Self::CORE,a).or_else(||self.debug_read_mapped_word(a))}
 fn run(&mut self,end:mimop::time::Tick){self.run_until(end)}
}
