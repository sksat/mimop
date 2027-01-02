//! Single-core Cortex-M7 machine.
mod access;
pub mod bmp;
mod debug;
mod injection;
mod lap;
mod observe;
mod save;
use crate::usart::{TxFrame, UsartId};
use crate::{
    bus::Stm32h743Bus,
    cpu::{CpuState, DecodeCache},
    elf::{ElfError, ElfLoadResult},
    exception,
    poll_ff::{self, Backoff},
    scs::Scs,
    sleep::{PowerState, SleepKind, SleepState},
};
use mimop::lenient_mmio::{LenientBus, LenientMmio};
use mimop::{
    board::{FaultPolicy, MmioPolicy, OpLimitPolicy},
    bus::{BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::v7m::bus::{PollBus, V7mBus};
use mimop_cortex_m::v7m::{
    cpu_bus::{AccessContext, CpuView, Execution},
    path_counters::PathCounters,
    system::{self, Exit},
};
use mimop_cortex_m::v7m::{
    decode_cache::InsnFlags,
    execute::{CpuError, FusedState},
    fetch_policy::{DirectFetch, FetchPolicy},
    state::ExecMode,
};

/// Single-core STM32H743 machine.
///
/// The state the run loop touches on every instruction starts on a cache line
/// of its own. Without that, a peripheral that grows the bus moves the state
/// across line boundaries and changes the wall time of code it does not run.
#[repr(C)]
pub struct Stm32h743System {
    bus: Stm32h743Bus,
    _run_loop: CacheLine,
    tick: Tick,
    executed: u64,
    cache: DecodeCache,
    cpu: CpuState,
    scs: Scs,
    sleep: SleepState,
    boundary_dirty: bool,
    execution: Execution,
    halt: Option<String>,
    poll_ff_backoff: Backoff,
    path_counters: PathCounters,
    fault_policy: FaultPolicy,
    op_limit_policy: OpLimitPolicy,
    op_limit_warnings: mimop::op_limits::OpLimitRecorder,
    debug: mimop::debug::DebugState,
    lenient_mmio: Option<Box<LenientMmio>>,
}
#[repr(align(64))]
struct CacheLine;
impl Stm32h743System {
    /// Create a machine with the optional HSE frequency.
    pub fn new(hse_hz: Option<u32>) -> Self {
        Self::with_hse(hse_hz, false)
    }
    pub fn with_part(part: crate::Part, hse: Option<u32>) -> Self {
        Self::for_part_with_hse(part, hse, false)
    }
    pub fn for_part_with_hse(part: crate::Part, hse: Option<u32>, bypass: bool) -> Self {
        Self::from_bus(Stm32h743Bus::with_part(part, hse, bypass))
    }
    pub fn for_part_with_oscillators(
        part: crate::Part,
        hse: Option<u32>,
        bypass: bool,
        lse_hz: u32,
    ) -> Self {
        Self::with_config(crate::Config {
            part,
            package: crate::Package::Lqfp144,
            hse_hz: hse,
            hse_bypass: bypass,
            lse_hz: Some(lse_hz),
        })
    }
    pub fn with_config(config: crate::Config) -> Self {
        Self::from_bus(Stm32h743Bus::with_config(config))
    }
    /// UM2407 ST-LINK MCO drives OSC_IN in bypass mode.
    pub fn with_hse(hse_hz: Option<u32>, bypass: bool) -> Self {
        Self::for_part_with_hse(crate::Part::H743, hse_hz, bypass)
    }
    pub fn with_oscillators(hse: Option<u32>, bypass: bool, lse_hz: u32) -> Self {
        Self::for_part_with_oscillators(crate::Part::H743, hse, bypass, lse_hz)
    }
    fn from_bus(bus: Stm32h743Bus) -> Self {
        Self {
            cpu: CpuState::default(),
            cache: DecodeCache::new(),
            debug: Default::default(),
            scs: reset_scs(0, bus.part()),
            bus,
            _run_loop: CacheLine,
            lenient_mmio: None,
            tick: Tick(0),
            halt: None,
            executed: 0,
            path_counters: PathCounters::default(),
            fault_policy: FaultPolicy::Deliver,
            sleep: SleepState::default(),
            boundary_dirty: true,
            execution: Execution::Plain,
            poll_ff_backoff: Backoff::default(),
            op_limit_policy: OpLimitPolicy::default(),
            op_limit_warnings: Default::default(),
        }
    }
    /// Load an ARM ELF into a fresh erased-flash machine at tick zero and boot its reset vector.
    pub fn load_elf(&mut self, bytes: &[u8]) -> Result<ElfLoadResult, ElfError> {
        let mut staged = self.bus.fresh();
        let op_limit_policy = self.op_limit_policy;
        let result = crate::elf::load_elf(&mut staged, bytes)?;
        staged.inherit_ports(&mut self.bus);
        staged.inherit_usb(&mut self.bus);
        self.bus = staged;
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
        self.sample_irq_lines(self.cpu.pc());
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
    /// HSECSSON and HSERDY the failure is not detected and nothing changes.
    pub fn inject_hse_failure(&mut self) -> bool {
        self.boundary_dirty = true;
        self.bus.fail_hse()
    }
    /// Set the VDD that the programmable voltage detector compares. 3300 mV initially.
    pub fn set_vdd_mv(&mut self, mv: u32) {
        self.boundary_dirty = true;
        self.bus.set_vdd_mv(mv);
    }
    /// Set the voltage of PVD_IN (PB7). 0 mV initially.
    pub fn set_pvd_in_mv(&mut self, mv: u32) {
        self.boundary_dirty = true;
        self.bus.set_pvd_in_mv(mv);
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
        // Standby removes the core supply, so its exit is a cold reset.
        let dwt_locked = self.bus.power == PowerState::Standby || self.scs.dwt_locked();
        self.reset_hardware(cause);
        self.bus.last_watchdog_reset = event;
        self.reset_core();
        self.scs.restore_dwt_lock(dwt_locked);
        self.boot_vectors()?;
        self.sample_irq_lines(self.cpu.pc());
        self.sleep.observe_pending(&self.scs);
        Ok(())
    }
    fn reset_hardware(&mut self, cause: mimop_stm32_common::ip::ResetCause) {
        self.bus.reset_at(self.tick, cause);
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_values();
        }
    }
    fn reset_core(&mut self) {
        self.debug.clear_skip();
        self.scs = reset_scs(self.tick.0, self.bus.part());
        self.cpu = CpuState::default();
        self.cache = DecodeCache::new();
        self.halt = None;
        self.sleep = SleepState::default();
        self.boundary_dirty = true;
        self.poll_ff_backoff = Backoff::default();
    }
    fn boot_vectors(&mut self) -> Result<(), String> {
        let base = self.bus.flash_if.boot();
        self.scs
            .write(0xe000_ed08, base)
            .map_err(|e| format!("{e:?}"))?;
        let sp = self.bus.peek(base, 4).ok_or("missing initial SP vector")?;
        let vector = self.bus.peek(base + 4, 4).ok_or("missing reset vector")?;
        if sp == u32::MAX || vector == u32::MAX {
            return Err("erased flash boot vectors".into());
        }
        if vector & 1 == 0 {
            return Err(format!("reset vector {vector:#010x} has Thumb bit clear"));
        }
        self.cpu.set_sp_main(sp & !3);
        self.cpu.set_pc(vector & !1);
        Ok(())
    }
    fn negative_priority(&self) -> bool {
        mimop_cortex_m::v7m::delivery::negative_priority(&self.cpu, &self.scs)
    }
    fn access_context<const CHECK: bool>(&self) -> AccessContext {
        AccessContext::current::<CHECK, _>(&self.cpu, &self.scs)
    }
    /// Execute one instruction and service due peripheral events.
    pub fn step_one(&mut self) -> bool {
        self.step_one_impl::<false>()
    }
    fn step_one_impl<const DEBUG: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            self.bus.advance_to(self.tick);
            return false;
        }
        if self.boundary_dirty || self.sleep.kind.is_some() {
            self.service_boundary();
        }
        if self.halt.is_some() {
            return false;
        }
        if self.sleep.kind.is_some() {
            self.tick = Tick(self.tick.0 + 1);
            self.service_boundary();
            return self.halt.is_none();
        }
        match self.execution {
            Execution::Plain => self.execute::<false, false, DEBUG>(),
            Execution::Checked => self.execute::<true, false, DEBUG>(),
            Execution::Flash => self.execute::<true, true, DEBUG>(),
        }
    }
    fn execute<const CHECK: bool, const FLASH: bool, const DEBUG: bool>(&mut self) -> bool {
        let pc = self.cpu.pc();
        let context = self.access_context::<CHECK>();
        let mut wrapper = CpuView::<_, CHECK, _, FLASH>::new(&mut self.bus, &mut self.scs, context);
        wrapper.tick = self.tick;
        let mut fused = FusedState::new();
        let outcome = crate::cpu::execute::execute_one_cached_classified::<false, _, _, _>(
            &mut self.cpu,
            &mut wrapper,
            &(),
            &mut (),
            &mut self.cache,
            &mut crate::cpu_bus::FlashFetch,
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
        if FLASH {
            self.tick = self.bus.flash_if.retire(self.tick);
        }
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
            self.sample_irq_lines(pc);
        }
        if touched || event_due || systick_due {
            self.sleep.observe_pending(&self.scs);
        }
        if touched || event_due || systick_due || exit {
            self.boundary_dirty |= self.scs.any_pending();
        }
        self.halt.is_none()
    }
    /// Execute through the limit or a halt. A flash stall retires atomically
    /// and may advance past the requested tick.
    pub fn run_until(&mut self, limit: Tick) {
        if self.debug.halted() {
            while self.tick < limit && self.halt.is_none() {
                self.bus.debug_watchdogs(self.tick, true);
                let end = self.bus.next_event().unwrap_or(limit).min(limit);
                self.tick = end;
                if self.bus.power == PowerState::Standby {
                    self.scs.skip_dwt_ticks(self.bus.advance_stop(end));
                } else {
                    self.bus.advance_to(end);
                }
                self.sample_irq_lines_impl::<false>(self.cpu.pc());
                if self.bus.power == PowerState::Standby {
                    self.wake();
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

    fn run_until_impl<const WATCH_CLOCK: bool, const DEBUG: bool>(&mut self, limit: Tick) {
        let hz = self.sys_clk_hz();
        // Host writes can leave a request pending without a guest SCS store.
        if self.tick < limit && self.scs.has_control_request() && !self.step_one_impl::<DEBUG>() {
            return;
        }
        if self.halt.is_some() {
            self.bus.advance_to(self.tick);
            return;
        }
        let mut resumed = false;
        while self.tick < limit
            && self.halt.is_none()
            && (!DEBUG || !self.debug.trapped())
            && (!WATCH_CLOCK || self.sys_clk_hz() == hz)
        {
            let mut batch_limit = limit;
            if !std::mem::take(&mut resumed) && (self.boundary_dirty || self.sleep.kind.is_some()) {
                self.service_boundary();
                if self.halt.is_some() {
                    break;
                }
                // step_one spends one more tick after its entry boundary, asleep or awake.
                if WATCH_CLOCK && self.sys_clk_hz() != hz {
                    batch_limit = Tick(self.tick.0 + 1);
                }
            }
            if self.sleep.kind.is_some() {
                let peripheral = self.bus.next_event().map_or(batch_limit.0, |t| t.0);
                let before = self.tick.0;
                self.tick = Tick(
                    batch_limit
                        .0
                        .min(peripheral)
                        .min(self.scs.systick_deadline()),
                );
                self.path_counters.record_sleep(self.tick.0 - before);
                self.service_boundary();
                continue;
            }
            resumed = match self.execution {
                Execution::Plain => self.run_unchecked_batch::<DEBUG>(batch_limit),
                Execution::Checked => self.run_checked_batch::<false, DEBUG>(batch_limit),
                // FMC and ECC can cross a boundary on an instruction fetch alone.
                Execution::Flash if self.bus.precise_memory => {
                    if !self.execute::<true, true, DEBUG>() {
                        break;
                    }
                    false
                }
                Execution::Flash => self.run_checked_batch::<true, DEBUG>(batch_limit),
            };
        }
    }

    // Each executor is compiled on its own, so a change to one path cannot
    // disturb the other's register allocation through the dispatch loop.
    #[inline(never)]
    fn run_unchecked_batch<const DEBUG: bool>(&mut self, limit: Tick) -> bool {
        let privileged = self.cpu.mode() == ExecMode::Handler || self.cpu.control() & 1 == 0;
        if let Some(end) = self.bus.adc_batch_end(limit)
            && self.cpu.pc() < crate::memory_map::SRAM1_BASE
        {
            return self.run_batch::<DEBUG, false, false, { crate::memory_map::SRAM1_BASE }, _, _>(
                end,
                crate::cpu_bus::FlashFetch,
                privileged,
            );
        }
        self.run_batch::<DEBUG, false, false, { u32::MAX }, _, _>(
            limit,
            crate::cpu_bus::FlashFetch,
            privileged,
        )
    }

    #[inline(never)]
    fn run_checked_batch<const FLASH: bool, const DEBUG: bool>(&mut self, limit: Tick) -> bool {
        let context = self.access_context::<true>();
        if !FLASH
            && let Some(end) = self.bus.adc_batch_end(limit)
            && self.cpu.pc() < crate::memory_map::SRAM1_BASE
        {
            return self.run_batch::<DEBUG, true, false, { crate::memory_map::SRAM1_BASE }, _, _>(
                end,
                crate::cpu_bus::FlashFetch,
                context,
            );
        }
        self.run_batch::<DEBUG, true, FLASH, { u32::MAX }, _, _>(
            limit,
            crate::cpu_bus::FlashFetch,
            context,
        )
    }

    /// Only a paused poll can resume without boundary arbitration.
    fn run_batch<
        const DEBUG: bool,
        const CHECK: bool,
        const FLASH: bool,
        const SYNC_FROM: u32,
        F,
        P: Copy + Into<AccessContext>,
    >(
        &mut self,
        limit: Tick,
        mut fetch: F,
        context: P,
    ) -> bool
    where
        F: for<'a> FetchPolicy<(), CpuView<'a, Stm32h743Bus, CHECK, P, FLASH, SYNC_FROM>>,
    {
        let before = if FLASH { self.executed } else { self.tick.0 };
        let mut fused = FusedState::new();
        let peripheral_end = if SYNC_FROM == u32::MAX {
            self.bus.next_event().map_or(limit, |due| due.min(limit))
        } else {
            limit
        };
        let mut batch_end = Tick(peripheral_end.0.min(self.scs.systick_deadline()));
        let polling = SYNC_FROM == u32::MAX && (!CHECK || !self.scs.mpu_enabled());
        let try_poll = polling && self.poll_ff_backoff.try_batch();
        if polling && !try_poll {
            batch_end = Tick(
                batch_end.0.min(
                    self.tick
                        .0
                        .saturating_add(self.poll_ff_backoff.suppressed_batch_span()),
                ),
            );
        }
        // CPS, MSR and SVC carry EXIT. Handler PC writes cover exception
        // return, entry runs at boundaries, and SCS writes end the batch.
        let exit_flags = if self.cpu.mode() == ExecMode::Handler {
            InsnFlags::EXIT | InsnFlags::MAY_WRITE_PC
        } else {
            InsnFlags::EXIT
        };
        let (pc, cold, paused, mmio) = {
            let mut wrapper = CpuView::<_, CHECK, _, FLASH, SYNC_FROM>::new(
                &mut self.bus,
                &mut self.scs,
                context,
            );
            wrapper.poll_hint_ends_batch = try_poll
                || CHECK
                    && !FLASH
                    && !polling
                    && (wrapper.bus.calibrating()
                        || wrapper.bus.iwdg.read(mimop_stm32_common::ip::iwdg::SR) != 0);
            let (pc, cold) = loop {
                let pc = self.cpu.pc();
                wrapper.tick = self.tick;
                let outcome = crate::cpu::execute::execute_one_cached_classified::<true, _, _, _>(
                    &mut self.cpu,
                    &mut wrapper,
                    &(),
                    &mut (),
                    &mut self.cache,
                    &mut fetch,
                    &mut fused,
                );
                self.tick = Tick(self.tick.0 + 1);
                if FLASH {
                    self.tick = wrapper.bus.flash_if.retire(self.tick);
                    self.executed += 1;
                }
                if outcome.is_fault() || outcome.flags().has(exit_flags) || wrapper.touched_scs {
                    break (pc, Some(fused.finish(outcome)));
                }
                if outcome.flags().has(InsnFlags::MEM) && wrapper.needs_boundary {
                    break (pc, None);
                }
                // Never fetch executable DMA memory with deferred writes.
                if SYNC_FROM != u32::MAX && self.cpu.pc() >= SYNC_FROM || self.tick >= batch_end {
                    break (pc, None);
                }
            };
            (pc, cold, wrapper.poll_paused, wrapper.touched_mmio)
        };
        // Only the timed memory path can retire an instruction in more than one tick.
        let ran = if FLASH {
            self.executed - before
        } else {
            let count = self.tick.0 - before;
            self.executed += count;
            count
        };
        if polling && cold.is_none() && paused && self.tick < batch_end {
            self.poll_pause(batch_end);
            // Pure reads cannot affect arbitration before the proven deadline.
            if self.tick < batch_end {
                self.path_counters.batched_ticks += ran;
                return true;
            }
        }
        self.path_counters.record_batch(ran);
        if !DEBUG
            && !FLASH
            && mmio
            && cold.is_none()
            && (paused && !polling
                || self
                    .bus
                    .reload_tick
                    .take()
                    .is_some_and(|t| t.0 + 1 == self.tick.0))
        {
            // A real feed may change the watchdog deadline. Recheck the
            // bound and leave simultaneous events to boundary arbitration.
            let end = if SYNC_FROM == u32::MAX {
                None
            } else {
                self.bus.adc_batch_end(batch_end)
            };
            self.skip_laps(
                end.unwrap_or_else(|| self.bus.next_event().unwrap_or(batch_end).min(batch_end)),
            );
        }
        if SYNC_FROM != u32::MAX {
            self.bus.drain_circular_before(self.tick);
        }
        if let Some(result) = cold {
            self.handle_exit::<DEBUG>(result, pc);
        }
        self.scs.consume_systick(self.tick.0);
        self.bus.advance_to(self.tick);
        self.sample_irq_lines(pc);
        self.sleep.observe_pending(&self.scs);
        self.boundary_dirty |= self.scs.any_pending();
        false
    }

    /// Prove and skip polling laps after a batch paused at a pollable read.
    #[cold]
    #[inline(never)]
    fn poll_pause(&mut self, batch_end: Tick) {
        if self.bus.exact_cache() {
            return;
        }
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

    // Sample retirement-tick events before gating clocks through WFI, WFE
    // or SLEEPONEXIT.
    #[cold]
    fn finish_sleep_entry(&mut self, pc: u32) {
        if self.scs.scr() & 4 != 0
            && let Some(end) = self.bus.flash_if.end()
        {
            self.tick = self.tick.max(Tick(end.0.saturating_add(1)));
        }
        self.scs.consume_systick(self.tick.0);
        self.bus.sync(self.tick);
        self.sample_irq_lines(pc);
        self.sleep.observe_pending(&self.scs);
        self.boundary_dirty = self.scs.any_pending();
        if self.halt.is_some() {
            self.sleep.kind = None;
            return;
        }
        if self.sleep.wake(&self.cpu, &self.scs) {
            return;
        }
        if self.scs.scr() & (1 << 2) == 0 {
            self.bus.power = PowerState::Sleep;
            self.bus.refresh_eth();
            self.bus.refresh_security();
            self.bus.refresh_qspi();
            self.bus.refresh_fdcan();
            self.bus.refresh_adc();
        } else if self.bus.pwr().deep_mode().is_ok_and(|m| {
            self.bus.flash_if.options() & (64 << u32::from(m == PowerState::Standby)) == 0
        }) {
            if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::LowPower) {
                self.halt = Some(e);
            }
        } else if let Err(reason) = self.bus.enter_cstop() {
            self.sleep.kind = None;
            self.halt = Some(format!("unsupported: {reason} at PC {pc:#010x}"));
        } else {
            self.scs.pause_systick(self.tick.0);
        }
    }

    fn wake(&mut self) -> bool {
        if self.sleep.kind.is_none() {
            return true;
        }
        if self.bus.power == PowerState::Standby {
            if (self.bus.pwr().wakeup_pending() || self.bus.rtc_wake())
                && let Err(reason) = self.system_reset(mimop_stm32_common::ip::ResetCause::Pin)
            {
                self.halt = Some(reason);
            }
            return false;
        }
        if !self.sleep.wake(&self.cpu, &self.scs) {
            return false;
        }
        self.finish_wake()
    }

    fn finish_wake(&mut self) -> bool {
        if self.bus.power == PowerState::Sleep {
            self.bus.power = PowerState::Run;
            if !self.bus.clocks_change_in_sleep() {
                return true;
            }
            self.bus.refresh_eth();
            self.bus.refresh_security();
            self.bus.refresh_qspi();
            self.bus.refresh_fdcan();
            self.bus.refresh_adc();
            if self.bus.adc_changes_in_sleep() {
                self.bus.service_dma();
            }
        } else {
            self.scs.resume_systick(self.tick.0);
            if let Err(reason) = self.bus.exit_stop() {
                self.halt = Some(format!(
                    "unsupported: {reason} at PC {:#010x}",
                    self.cpu.pc()
                ));
                return false;
            }
        }
        // The RCC transition can change IRQ levels before the first fetch.
        self.sample_irq_lines(self.cpu.pc());
        self.sleep.observe_pending(&self.scs);
        self.boundary_dirty |= self.scs.any_pending();
        self.halt.is_none()
    }

    #[cold]
    fn exception_halt(&mut self, reason: String) {
        if reason.starts_with("lockup:") {
            self.bus.core_lockup();
        }
        self.halt = Some(reason);
    }
    fn service_boundary(&mut self) {
        // Tails consume deadlines through the current tick. A masked pending
        // exception still needs arbitration after a register-only CPSIE.
        if self.bus.power.deep() {
            self.scs.skip_dwt_ticks(self.bus.advance_stop(self.tick));
        } else {
            self.bus.advance_to(self.tick);
        }
        if self.scs.systick_deadline() <= self.tick.0 {
            self.scs.consume_systick(self.tick.0);
        }
        self.sample_irq_lines(self.cpu.pc());
        self.sleep.observe_pending(&self.scs);
        self.boundary_dirty = self.scs.any_pending();
        // With no eligible pending source, only the event register or
        // a Standby reset can wake the core.
        if !self.boundary_dirty
            && self.bus.power != PowerState::Standby
            && !(self.sleep.kind == Some(SleepKind::Wfe) && self.sleep.event)
        {
            return;
        }
        if self.halt.is_some() || !self.wake() || !self.boundary_dirty {
            return;
        }
        if let Some(n) = exception::choose(&self.cpu, &self.scs) {
            if let Err(reason) = exception::take(&mut self.cpu, &mut self.bus, &mut self.scs, n) {
                self.exception_halt(reason);
            } else {
                self.finish_exception();
                self.sleep.event = true;
                self.sleep.observe_pending(&self.scs);
                self.boundary_dirty = self.scs.any_pending();
            }
        }
    }

    #[cold]
    fn imprecise_fault(&mut self, pc: u32) {
        if self.fault_policy != FaultPolicy::Deliver {
            self.halt = Some(format!("FLASH key bus error at PC {pc:#010x}"));
            return;
        }
        if self.scs.fault_enabled(5) || self.cpu.faultmask {
            self.scs.latch_fault(1 << 10, None, false);
            self.scs.pend_busfault();
        } else if let Err(reason) = exception::fault(
            &mut self.cpu,
            &mut self.bus,
            &mut self.scs,
            5,
            1 << 10,
            None,
        ) {
            self.exception_halt(reason)
        } else {
            self.sleep.event = true;
            self.finish_exception();
        }
    }
    fn sample_irq_lines(&mut self, pc: u32) {
        self.sample_irq_lines_impl::<true>(pc);
    }

    fn sample_irq_lines_impl<const DELIVER: bool>(&mut self, pc: u32) {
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
            for (i, irq) in [93, 138, 139, 140, 141].into_iter().enumerate() {
                self.scs.nvic.set_line(irq, self.bus.lptim.irq(i));
            }
        }
        const WWDG_IRQ: usize = 0;
        if self.bus.wwdg.read(mimop_stm32_common::ip::wwdg::CR) & mimop_stm32_common::ip::wwdg::WDGA
            != 0
        {
            self.scs.nvic.set_line(WWDG_IRQ, self.bus.wwdg.irq());
        }
        // The NMI repeats until firmware clears HSECSSF (RM0433 §8.5.3).
        self.scs.hold_nmi(self.bus.clock_failed());
        let changed = self.bus.take_line_change();
        let serial = std::mem::take(&mut self.bus.usart_lines_dirty);
        if serial != 0 {
            mimop_stm32_common::boundary::sample_lines(
                &UsartId::ALL.map(UsartId::irq),
                serial,
                0,
                |i| self.bus.usart_irq(UsartId::ALL[i]),
                |irq, high| self.scs.nvic.set_line(irq, high),
            );
        }
        self.bus.sample_links(&mut self.scs.nvic);
        if changed {
            for i in 0..7 {
                self.scs
                    .nvic
                    .set_line(103 + i, self.bus.hrtim.as_ref().is_some_and(|h| h.irq(i)));
            }
            if self.bus.take_adc_change() {
                for irq in [18, 127] {
                    self.scs.nvic.set_line(irq, self.bus.adc_irq(irq));
                }
                if self.bus.sample_dfsdm_lines() {
                    for irq in 110..=113 {
                        self.scs.nvic.set_line(irq, self.bus.adc_irq(irq));
                    }
                }
            }
            if self.bus.flash_if.take_line_change() {
                self.scs.nvic.set_line(4, self.bus.flash_if.irq());
            }
            if self.bus.flash_if.imprecise {
                if DELIVER {
                    self.bus.flash_if.imprecise = false;
                    self.imprecise_fault(pc);
                } else {
                    // A debugger write can escalate to HardFault on resume.
                    self.bus.lines_dirty = true;
                }
            }
            if std::mem::take(&mut self.bus.usb_lines_dirty) {
                self.scs.nvic.set_line(77, self.bus.usb_irq(0));
                self.scs.nvic.set_line(101, self.bus.usb_irq(1));
            }
            if self.bus.take_eth_line_change() {
                self.scs.nvic.set_line(61, self.bus.eth_line());
            }
            if std::mem::take(&mut self.bus.fmc_line_dirty) {
                self.scs.nvic.set_line(48, self.bus.fmc_irq());
            }
            self.scs.nvic.set_line(145, self.bus.ramecc_irq);
            self.scs
                .nvic
                .set_line(102, self.bus.mux.irq() && self.bus.rcc().dma_clocks() != 0);
            self.scs
                .nvic
                .set_line(128, self.bus.mux2.irq() && self.bus.rcc().bdma_enabled());
            self.scs.nvic.set_line(90, self.bus.dma2d_irq());
            self.scs.nvic.set_line(122, self.bus.mdma_line());
            if std::mem::take(&mut self.bus.bdma_lines_dirty) {
                for i in 0..8 {
                    self.scs.nvic.set_line(129 + i, self.bus.bdma_line(i));
                }
            }
            let dma = std::mem::take(&mut self.bus.dma_lines_dirty);
            if dma != 0 {
                mimop_stm32_common::boundary::sample_lines(
                    &crate::bus::dma::IRQS,
                    dma,
                    0,
                    |i| self.bus.dma_line(i),
                    |irq, high| self.scs.nvic.set_line(irq, high),
                );
            }
            self.sleep.event |= self.bus.take_exti_event();
            if std::mem::take(&mut self.bus.exti_lines_dirty) {
                for (irq, high) in self.bus.exti.lines() {
                    self.scs.nvic.set_line(irq, high);
                }
            }
            for i in mimop_stm32_common::boundary::indices(std::mem::take(
                &mut self.bus.timer_lines_dirty,
            )) {
                let irq = crate::tim::IRQS[i];
                self.scs.nvic.set_line(irq, self.bus.tim_irq(irq));
            }
        }
        // Host mutations force a boundary. Guest writes to SCS or FLASH and
        // peripheral deadlines also pass through here before the next dispatch.
        self.execution = Execution::select(&self.bus, &self.scs);
        self.scs.nvic.repend_held();
        if self.bus.attention_pending() {
            self.service_bus_attention(pc);
        }
    }

    // Preserve H743 halt precedence: unsupported first, even when limits also need recording.
    #[cold]
    fn service_bus_attention(&mut self, pc: u32) {
        if let Some(reason) = self.bus.take_unsupported() {
            self.halt = Some(format!("{reason} at PC {pc:#010x}"));
        }
        if self.bus.has_op_limits() {
            self.op_limit_warnings.apply(
                self.op_limit_policy,
                self.bus.take_op_limits(),
                self.tick.0,
                pc,
                &mut self.halt,
            );
        }
    }

    #[cold]
    #[inline(never)]
    fn retry_unmapped_step<const CHECK: bool, const FLASH: bool>(
        &mut self,
        pc: u32,
    ) -> Result<(), CpuError<mimop_cortex_m::v7m::CortexM7>> {
        let context = self.access_context::<CHECK>();
        let part = self.bus.part();
        let mut inner = CpuView::<_, CHECK, _, FLASH>::new(&mut self.bus, &mut self.scs, context);
        inner.tick = Tick(self.tick.0 - 1);
        let mut wrapper = LenientBus::new(
            inner,
            self.lenient_mmio.as_mut().expect("lenient MMIO enabled"),
            pc,
            self.tick.0 - 1,
            part,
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
        error: CpuError<mimop_cortex_m::v7m::CortexM7>,
        pc: u32,
    ) -> Result<(), CpuError<mimop_cortex_m::v7m::CortexM7>> {
        if matches!(&error, CpuError::BusError(BusError::Unmapped { address }) if !(0x08000000..0x08200000).contains(address))
            && self.lenient_mmio.is_some()
        {
            match Execution::select(&self.bus, &self.scs) {
                Execution::Plain => self.retry_unmapped_step::<false, false>(pc),
                Execution::Checked => self.retry_unmapped_step::<true, false>(pc),
                Execution::Flash => self.retry_unmapped_step::<true, true>(pc),
            }
        } else {
            Err(error)
        }
    }

    #[cold]
    fn handle_exit<const DEBUG: bool>(
        &mut self,
        result: Result<(), CpuError<mimop_cortex_m::v7m::CortexM7>>,
        pc: u32,
    ) {
        if DEBUG && matches!(result, Err(CpuError::Breakpoint { .. })) && self.debug_bkpt() {
            return;
        }
        if let Err(error) = result
            && let Err(error) = self.retry_unmapped_error(error, pc)
        {
            if let CpuError::BusError(BusError::Unmapped { address })
            | CpuError::FetchError(BusError::Unmapped { address }) = &error
                && let Some(reason) = self.bus.part().unmodelled_reason(*address)
            {
                self.halt = Some(format!("{reason} at PC {pc:#010x}"));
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
                    self.finish_exception();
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
            self.finish_exception();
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
            None if self.sleep.kind.is_some() => {
                if self.scs.scr() & (1 << 2) != 0 || self.bus.clocks_change_in_sleep() {
                    self.finish_sleep_entry(pc)
                } else {
                    self.bus.power = PowerState::Sleep;
                }
            }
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
    fn finish_exception(&mut self) {
        let end = self.bus.flash_if.retire(self.tick);
        if end > self.tick {
            self.tick = end;
            self.scs.consume_systick(end.0);
            self.bus.advance_to(end);
            self.sample_irq_lines(self.cpu.pc());
        }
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
/// RM0433 Rev 9 §2.6 p.138 selects flash. Assume VTOR follows BOOT_ADD0
/// since PM0253 Rev 6 §4.3 Table 50 p.192 leaves reset unknown.
fn reset_scs(tick: u64, part: crate::Part) -> Scs {
    let mut scs = Scs::new();
    scs.reset_at(tick);
    scs.nvic.configure_optional_irq(part == crate::Part::H753);
    scs.write(0xe000_ed08, Stm32h743Bus::BOOT_VECTOR_BASE)
        .expect("VTOR");
    scs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_bus_halt_round_trips() {
        use mimop::state::SaveState;

        let mut source = Stm32h743System::new(None);
        source
            .bus
            .attention_mut()
            .set_unsupported("unsupported: test".into());
        let mut restored = Stm32h743System::new(None);
        restored
            .restore_state(&source.save_state().unwrap())
            .unwrap();
        assert!(restored.bus.attention_pending());
        let pc = restored.cpu.pc();
        restored.sample_irq_lines(pc);
        assert_eq!(
            restored.halt,
            Some(format!("unsupported: test at PC {pc:#010x}"))
        );
    }

    #[test]
    fn simultaneous_bus_events() {
        for policy in [OpLimitPolicy::Strict, OpLimitPolicy::Warn] {
            let mut system = Stm32h743System::new(None);
            system.op_limit_policy = policy;
            let pc = 0x1234;
            system
                .bus
                .attention_mut()
                .set_unsupported("unsupported: test".into());
            system
                .bus
                .push_op_limits(vec![("limit".into(), "details".into())]);
            system.sample_irq_lines(pc);
            let expected = format!("unsupported: test at PC {pc:#010x}");
            assert!(system.bus.take_unsupported().is_none());
            assert_eq!(system.halt, Some(expected));
            assert_eq!(
                system.op_limit_warnings.warnings().len(),
                usize::from(policy == OpLimitPolicy::Warn)
            );
            assert!(!system.bus.has_op_limits());
        }
    }
}

#[cfg(test)]
mod boundary;
