//! Single-core Cortex-M4F machine.
mod debug;
mod faults;
mod host;
mod observe;
mod save;
use crate::{
    bus::Stm32l476Bus,
    cpu::{CpuState, DecodeCache},
    cpu_bus::CpuBus,
    elf::{ElfError, ElfLoadResult},
    exception,
    poll_ff::{self, Backoff},
    scs::Scs,
    sleep::{SleepKind, SleepState},
};
use mimop::lenient_mmio::{LenientBus, LenientMmio};
use mimop::{
    board::{FaultPolicy, MmioPolicy, OpLimitPolicy},
    bus::{BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::v7m::{
    cpu_bus::{AccessContext, CpuView},
    path_counters::PathCounters,
    system::{self, Exit},
};
use mimop_cortex_m::v7m::{
    decode_cache::InsnFlags,
    execute::{CpuError, FusedState},
    fetch_policy::DirectFetch,
    state::ExecMode,
};

/// Single-core STM32L476 machine.
pub struct Stm32l476System {
    cpu: CpuState,
    debug: mimop::debug::DebugState,
    cache: DecodeCache,
    bus: Stm32l476Bus,
    lenient_mmio: Option<Box<LenientMmio>>,
    scs: Scs,
    tick: Tick,
    halt: Option<String>,
    executed: u64,
    path_counters: PathCounters,
    lse_present: bool,
    fault_policy: FaultPolicy,
    sleep: SleepState,
    boundary_dirty: bool,
    poll_ff_backoff: Backoff,
    op_limit_policy: OpLimitPolicy,
    op_limit_warnings: mimop::op_limits::OpLimitRecorder,
}
impl Stm32l476System {
    /// Create a machine with the board LSE presence flag.
    pub fn new(lse_present: bool) -> Self {
        Self::with_oscillators(lse_present, None)
    }
    pub fn with_oscillators(lse_present: bool, hse_hz: Option<u32>) -> Self {
        Self {
            cpu: fresh_cpu(),
            debug: Default::default(),
            cache: DecodeCache::new(),
            bus: Stm32l476Bus::with_oscillators(lse_present, hse_hz),
            lenient_mmio: None,
            scs: Scs::new(),
            tick: Tick(0),
            halt: None,
            executed: 0,
            path_counters: PathCounters::default(),
            lse_present,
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
        let mut staged = Stm32l476Bus::with_oscillators(self.lse_present, self.bus.rcc().hse_hz);
        let result = crate::elf::load_elf(&mut staged, bytes)?;
        staged.inherit_cables(&mut self.bus);
        staged.inherit_analog(&self.bus);
        self.bus = staged;
        self.set_mmio_policy(mmio_policy);
        // The warnings describe the previous image; the policy stays.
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
    /// Report a controller-detected error at a main flash byte address.
    pub fn inject_flash_ecc(&mut self, address: u32, double: bool) -> bool {
        let i = address.wrapping_sub(0x08000000) as usize;
        if i >= crate::memory_map::FLASH_SIZE as usize || !self.bus.programmer.report_ecc(i, double)
        {
            return false;
        }
        self.boundary_dirty = true;
        self.bus.mark_flash_irq();
        if double {
            self.bus.update_breaks();
            let _ = self.scs.write(0xe000ed04, 1 << 31);
        }
        true
    }
    /// Stop the HSE clock while the clock security system watches it. Without
    /// CSSON and HSERDY the failure is not detected and nothing changes.
    pub fn inject_hse_failure(&mut self) -> bool {
        self.boundary_dirty = true;
        self.bus.fail_hse()
    }
    /// Report a parity error of an SRAM2 read, which raises an NMI (RM0351
    /// §2.4.1). Needs SRAM2_PE in the option bytes.
    pub fn inject_sram_parity_error(&mut self) -> bool {
        if !self.bus.sram_parity_error() {
            return false;
        }
        self.boundary_dirty = true;
        self.scs.hold_nmi(true);
        true
    }
    /// Set the VDD that the programmable voltage detector compares. 3300 mV initially.
    pub fn set_vdd_mv(&mut self, mv: u32) {
        self.boundary_dirty = true;
        self.bus.set_vdd_mv(mv);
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
        self.bus = self
            .bus
            .rebuilt_for_reset(self.lse_present, self.tick, cause);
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
        self.bus.programmer.deadline().is_some() && self.probe_flash_read()
    }
    #[inline(never)]
    fn probe_flash_read(&self) -> bool {
        let mut probe = mimop_stm32_common::flash_wait::ReadProbe::new(|a, n| {
            if self
                .bus
                .programmer
                .waits(a, crate::memory_map::FLASH_SIZE as usize)
            {
                None
            } else {
                Some(self.peek(a, n).unwrap_or(0))
            }
        });
        let _ = mimop_cortex_m::v7m::execute::execute_one(&mut self.cpu.clone(), &mut probe, &());
        probe.blocked
    }

    /// Execute one instruction and service due peripheral events.
    pub fn step_one(&mut self) -> bool {
        self.step_one_impl::<false>()
    }
    fn step_one_impl<const DEBUG: bool>(&mut self) -> bool {
        if self.scs.mpu_enabled() {
            self.execute::<true, DEBUG>()
        } else {
            self.execute::<false, DEBUG>()
        }
    }
    fn execute<const CHECK: bool, const DEBUG: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            self.bus.set_now(self.tick);
            return false;
        }
        if self.boundary_dirty || self.sleep.kind.is_some() {
            self.service_boundary();
        }
        self.after_boundary::<CHECK, DEBUG>()
    }
    #[inline(always)]
    fn after_boundary<const CHECK: bool, const DEBUG: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            return false;
        }
        if self.sleep.kind.is_some() || self.flash_wait() {
            self.advance_sleep(Tick(self.tick.0 + 1));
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
        let exit = result.is_err() || control_exit;
        if exit {
            self.handle_exit::<DEBUG>(result, pc);
            if DEBUG && self.debug.trapped() {
                return false;
            }
        }
        let systick_due = self.scs.systick_deadline() <= self.tick.0;
        if systick_due {
            self.scs.consume_systick(self.tick.0);
        }
        let event_due = self.bus.advance_to(self.tick);
        if touched || event_due {
            self.sample_irq_lines();
        }
        if touched || event_due || systick_due {
            self.sleep.observe_pending(&self.scs);
        }
        if touched || event_due || systick_due || exit {
            self.boundary_dirty |= self.scs.any_pending();
        }
        self.finish_sleep_entry();
        self.halt.is_none()
    }
    /// Host input must be arbitrated before the CLI can skip an idle interval.
    pub fn deep_sleep_deadline(&self) -> Option<u64> {
        (self.bus.power.stopped() && !self.boundary_dirty)
            .then(|| self.bus.next_event().map_or(u64::MAX, |t| t.0))
    }
    /// Execute instructions through a shared CPU bus until the limit or a halt.
    pub fn run_until(&mut self, limit: Tick) {
        if self.debug.halted() {
            while self.tick < limit && self.halt.is_none() {
                self.bus.debug_watchdogs(self.tick, true);
                let end = self.bus.next_event().unwrap_or(limit).min(limit);
                self.tick = end;
                if self.bus.power.stopped() {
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
        while self.tick < limit && (!WATCH_CLOCK || self.sys_clk_hz() == hz) {
            if self.sleep.kind.is_some() || self.flash_wait() {
                self.service_boundary();
                if self.halt.is_some() {
                    break;
                }
                if self.sleep.kind.is_some() || self.flash_wait() {
                    self.skip_sleep(limit);
                    continue;
                }
            }
            if !self.step_one_impl::<DEBUG>() {
                break;
            }
        }
    }

    fn skip_sleep(&mut self, limit: Tick) {
        let peripheral = self.bus.next_event().map_or(u64::MAX, |t| t.0);
        let due = peripheral.min(self.scs.systick_deadline());
        let end = Tick(limit.0.min(due));
        self.path_counters.record_sleep(end.0 - self.tick.0);
        // A host slice ending strictly before the next event cannot wake
        // ordinary sleep. Stop still needs clock gating and DWT accounting.
        if end.0 < due && !self.bus.power.stopped() {
            self.tick = end;
            self.bus.set_now(end);
        } else {
            self.advance_sleep(end);
        }
    }
    fn advance_sleep(&mut self, end: Tick) {
        if self.bus.power.stopped() {
            self.scs.skip_dwt_ticks(end.0 - self.tick.0);
        }
        self.tick = end;
        self.service_boundary();
    }

    fn run_until_impl<const WATCH_CLOCK: bool, const DEBUG: bool>(&mut self, limit: Tick) {
        let hz = if WATCH_CLOCK { self.sys_clk_hz() } else { 0 };
        if self.lenient_mmio.is_some() {
            return self.run_until_lenient::<WATCH_CLOCK, DEBUG>(limit, hz);
        }
        // Host writes can leave a request pending without a guest SCS store.
        if self.tick < limit && self.scs.has_control_request() && !self.step_one_impl::<DEBUG>() {
            return;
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
            // Sleep entry and event deadlines already arbitrate wakeup.
            // Host changes invalidate that decision through boundary_dirty.
            if !std::mem::take(&mut resumed) && (self.boundary_dirty || self.bus.power.stopped()) {
                self.service_boundary();
                if self.halt.is_some() {
                    break;
                }
                // Finish the entry step when waking from Stop changes HCLK.
                if WATCH_CLOCK && self.sys_clk_hz() != hz {
                    batch_limit = Tick(self.tick.0 + 1);
                }
            }
            if self.sleep.kind.is_some() || self.flash_wait() {
                self.skip_sleep(batch_limit);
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
        let before = self.executed;
        let mut fused = FusedState::new();
        let peripheral_end = self.bus.next_event().map_or(limit, |due| due.min(limit));
        let mut batch_end = Tick(peripheral_end.0.min(self.scs.systick_deadline()));
        if self.bus.programmer.deadline().is_some() {
            batch_end = Tick(self.tick.0 + 1);
        }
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
                self.executed += 1;
                if outcome.is_fault() || outcome.flags().has(exit_flags) || wrapper.touched_scs {
                    break Some((pc, fused.finish(outcome)));
                }
                if outcome.flags().has(InsnFlags::MEM) && wrapper.needs_boundary {
                    break None;
                }
                if self.tick >= batch_end {
                    break None;
                }
            };
            (cold, wrapper.poll_paused)
        };
        let ran = self.executed - before;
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
        self.boundary_dirty |= self.scs.any_pending();
        self.finish_sleep_entry();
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

    // Both execution paths must sample events at the retirement tick before
    // gating clocks, including on the last exception return with SLEEPONEXIT.
    #[inline(never)]
    fn finish_sleep_entry(&mut self) {
        if self.sleep.kind.is_none() || self.halt.is_some() {
            return;
        }
        self.enter_sleep();
    }

    #[inline(never)]
    fn enter_sleep(&mut self) {
        const SLEEPDEEP: u32 = 1 << 2;
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        self.boundary_dirty = self.scs.any_pending();
        if self.sleep.wake(&self.cpu, &self.scs) {
            return;
        }
        let deep = self.scs.scr() & SLEEPDEEP != 0;
        if deep && self.bus.low_power_reset() {
            if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::LowPower) {
                self.halt = Some(e);
            }
            return;
        }
        if let Err(reason) = self.bus.enter_sleep(deep) {
            self.sleep.kind = None;
            self.halt = Some(format!("{reason} at PC {:#010x}", self.cpu.pc()));
        } else if deep {
            self.scs.pause_systick(self.tick.0);
        }
    }

    #[cold]
    fn exception_halt(&mut self, reason: String) {
        if reason.starts_with("lockup:") {
            self.bus.core_lockup();
        }
        self.halt = Some(reason);
    }

    fn service_boundary(&mut self) {
        self.service_boundary_impl::<true>()
    }

    fn service_boundary_impl<const DELIVER: bool>(&mut self) {
        // Tails consume deadlines through the current tick. A masked pending
        // exception still needs arbitration after a register-only CPSIE.
        self.bus.set_now(self.tick);
        if self.bus.programmer.launch {
            if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::Options) {
                self.halt = Some(e);
            }
            return;
        }
        if self.bus.power.resets() {
            if let Some(cause) =
                mimop_stm32_common::power::reset(self.bus.iwdg.expired, self.bus.reset_wake())
                && let Err(e) = self.system_reset(cause)
            {
                self.halt = Some(e);
            }
            return;
        }
        if self.scs.systick_deadline() <= self.tick.0 {
            self.scs.consume_systick(self.tick.0);
        }
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        self.boundary_dirty = self.scs.any_pending();
        if !self.sleep.wake(&self.cpu, &self.scs) {
            return;
        }
        if self.bus.power != crate::sleep::PowerState::Run {
            if self.bus.power.stopped() {
                self.scs.resume_systick(self.tick.0);
            }
            self.bus.wake();
            self.sample_irq_lines();
            self.sleep.observe_pending(&self.scs);
            self.boundary_dirty = self.scs.any_pending();
        }
        if !DELIVER || !self.boundary_dirty {
            return;
        }
        if let Some(n) = exception::choose(&self.cpu, &self.scs) {
            if let Err(reason) = exception::take(&mut self.cpu, &mut self.bus, &mut self.scs, n) {
                self.exception_halt(reason);
            } else {
                self.apply_exception_limits();
                self.sleep.event = true;
                self.sleep.observe_pending(&self.scs);
                self.boundary_dirty = self.scs.any_pending();
            }
        }
    }

    fn sample_irq_lines(&mut self) {
        self.bus.sample_flash(&mut self.scs.nvic);
        if std::mem::take(&mut self.bus.programmer.changed) {
            self.poll_ff_backoff = Backoff::default();
        }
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
        if self.bus.lptim.configured() {
            for (i, irq) in [65, 66].into_iter().enumerate() {
                self.scs.nvic.set_line(irq, self.bus.lptim.irq(i));
            }
        }
        const WWDG_IRQ: usize = 0;
        if self.bus.wwdg.read(mimop_stm32_common::ip::wwdg::CR) & mimop_stm32_common::ip::wwdg::WDGA
            != 0
        {
            self.scs.nvic.set_line(WWDG_IRQ, self.bus.wwdg.irq());
        }
        // The NMI repeats until firmware clears CSSF (RM0351 §6.2.10).
        self.scs.hold_nmi(self.bus.clock_failed());
        self.sleep.event |= self.bus.take_exti_event();
        self.bus.sample_io_lines(&mut self.scs.nvic);
        self.scs.nvic.repend_held();
        if self.bus.attention_pending() {
            self.service_bus_attention();
        }
    }

    // Preserve L476 halt precedence: strict limits take priority over unsupported operations.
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
            crate::lenient_policy::Stm32Policy::new(),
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
            && let Err(error) = self.retry_unmapped_error(error, pc)
        {
            if let CpuError::BusError(BusError::Unmapped { address }) = &error
                && let Some((name, _, _)) = crate::lenient_policy::Stm32Policy::decode(*address)
            {
                let kind = if name == "FLASH" || name.starts_with("TIM") {
                    "register"
                } else {
                    "peripheral"
                };
                self.halt = Some(format!(
                    "unimplemented STM32L476 {kind} {name} at {address:#010x} PC {pc:#010x}"
                ));
                return;
            }
            // As on F411, unimplemented PPB registers
            // are silicon gaps, never eligible for lenient peripheral storage.
            if let Some(reason) =
                system::silicon_halt(&error, pc, mimop_cortex_m::v7m::scs::unmodelled_m4_ppb)
            {
                self.halt = Some(reason);
                return;
            }
            if self.fault_policy == FaultPolicy::Deliver
                && let Some((n, bits, bfar)) = exception::classify(&error)
            {
                if let Err(reason) =
                    exception::fault(&mut self.cpu, &mut self.bus, &mut self.scs, n, bits, bfar)
                {
                    self.exception_halt(reason);
                } else {
                    self.apply_exception_limits();
                    self.sleep.event = true;
                }
                return;
            }
            self.halt = Some(system::cpu_halt(&error, pc));
            return;
        }
        if self.cpu.mode() == ExecMode::Handler
            && mimop_cortex_m::v7m::exc_return::is_exc_return(self.cpu.pc())
        {
            if let Err(reason) =
                exception::return_from(&mut self.cpu, &mut self.bus, &mut self.scs, pc)
            {
                self.exception_halt(reason);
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
            Some(Exit::Halt(reason)) => self.exception_halt(reason),
            Some(Exit::Reset) => {
                if let Err(error) = self.system_reset(mimop_stm32_common::ip::ResetCause::Software)
                {
                    self.halt = Some(error);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_bus_halt_round_trips() {
        use mimop::state::SaveState;

        let mut source = Stm32l476System::new(false);
        source
            .bus
            .attention_mut()
            .set_unsupported("unsupported: test".into());
        let mut restored = Stm32l476System::new(false);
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
}

pub use mimop_stm32_common::bmp;
mimop_stm32_common::impl_bmp_machine! { [] Stm32l476System,4,0x415,
 fn mapped(&mut self,_ap:u8,a:u32)->Option<u32>{bmp::component(Self::CORE,a).or_else(||self.debug_read_mapped_word(a))}
 fn run(&mut self,end:mimop::time::Tick){self.run_until(end)}
}

#[cfg(test)]
mod boundary;
