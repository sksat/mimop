//! Single-core Cortex-M3 machine.
mod debug;
mod observe;
use crate::{
    bus::Stm32f103Bus,
    cpu::{CpuState, DecodeCache},
    cpu_bus::CpuBus,
    elf::{ElfError, ElfLoadResult},
    exception,
    poll_ff::{self, Backoff},
    scs::Scs,
    sleep::{SleepKind, SleepState},
};
use crate::{
    i2c::{I2cComponent, I2cId, I2cPort},
    spi::{SpiComponent, SpiId, SpiPort},
};
use mimop::lenient_mmio::{LenientBus, LenientMmio};
use mimop::{
    board::{FaultPolicy, MmioPolicy, OpLimitPolicy},
    bus::{BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::v7m::{
    decode_cache::InsnFlags,
    execute::{CpuError, FusedState},
    fetch_policy::DirectFetch,
    state::ExecMode,
};
use mimop_cortex_m::v7m::{
    path_counters::PathCounters,
    system::{self, Exit},
};

/// Single-core STM32F103 machine.
pub struct Stm32f103System {
    cpu: CpuState,
    debug: mimop::debug::DebugState,
    cache: DecodeCache,
    bus: Stm32f103Bus,
    lenient_mmio: Option<Box<LenientMmio>>,
    scs: Scs,
    tick: Tick,
    halt: Option<String>,
    executed: u64,
    path_counters: PathCounters,
    hse_hz: Option<u32>,
    fault_policy: FaultPolicy,
    sleep: SleepState,
    boundary_dirty: bool,
    poll_ff_backoff: Backoff,
    op_limit_policy: OpLimitPolicy,
    op_limit_warnings: mimop::op_limits::OpLimitRecorder,
}
impl Stm32f103System {
    /// Instance connection bypasses AF checks. Optional GPIO CS is active low.
    pub fn attach_spi_component(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<(crate::gpio::PortId, usize)>,
    ) -> usize {
        self.bus_mut().attach_spi_component(id, model, cs)
    }
    pub fn attach_spi_component_routed(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<crate::gpio::Pad>,
        pads: crate::spi::SpiPads,
    ) -> usize {
        self.bus_mut()
            .attach_spi_component_routed(id, model, cs, pads)
    }
    pub fn attach_i2c_component_routed(
        &mut self,
        id: I2cId,
        model: I2cComponent,
        pads: (crate::gpio::Pad, crate::gpio::Pad),
    ) -> usize {
        self.bus_mut().attach_i2c_component_routed(id, model, pads)
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        self.bus().spi_port(id)
    }
    /// Instance connection bypasses SCL/SDA pad checks.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.bus_mut().attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.bus().i2c_port(id)
    }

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
        if xor == 0
            || addr < 0x0800_0000
            || addr - 0x0800_0000 >= u64::from(crate::memory_map::FLASH_SIZE)
        {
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
    pub const SRAM_FAULT_LEN: u64 = crate::memory_map::SRAM_SIZE as u64;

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
            bus: Stm32f103Bus::new(hse_hz),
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
        let mut staged = Stm32f103Bus::new(self.hse_hz);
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
            if a & !0x08000000 < crate::memory_map::FLASH_SIZE {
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
        self.execute::<false, DEBUG>()
    }
    fn execute<const FUSED: bool, const DEBUG: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            self.bus.set_now(self.tick);
            return false;
        }
        if self.boundary_dirty || self.sleep.kind.is_some() {
            self.service_boundary();
        }
        self.after_boundary::<FUSED, DEBUG>()
    }
    #[inline(always)]
    fn after_boundary<const FUSED: bool, const DEBUG: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            return false;
        }
        if self.sleep.kind.is_some() || self.flash_wait() {
            self.tick = Tick(self.tick.0 + 1);
            self.service_boundary();
            return self.halt.is_none();
        }
        let pc = self.cpu.pc();
        let privileged = self.cpu.mode() == ExecMode::Handler || self.cpu.control() & 1 == 0;
        let mut wrapper = CpuBus::new(&mut self.bus, &mut self.scs, privileged);
        wrapper.tick = self.tick;
        let mut fused = FusedState::new();
        let outcome = crate::cpu::execute::execute_one_cached_classified::<FUSED, _, _, _>(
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
            if !std::mem::take(&mut resumed) && (self.boundary_dirty || self.sleep.kind.is_some()) {
                self.service_boundary();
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
                self.service_boundary();
                continue;
            }
            let before = self.executed;
            let mut fused = FusedState::new();
            let serial_end = self
                .bus
                .next_event()
                .map_or(batch_limit, |due| due.min(batch_limit));
            let mut batch_end = Tick(serial_end.0.min(self.scs.systick_deadline()));
            if self.bus.flash_interface().deadline().is_some() {
                batch_end = Tick(self.tick.0 + 1);
            }
            let try_poll = self.poll_ff_backoff.try_batch();
            if !try_poll {
                batch_end = Tick(
                    batch_end.0.min(
                        self.tick
                            .0
                            .saturating_add(self.poll_ff_backoff.suppressed_batch_span()),
                    ),
                );
            }
            let privileged = self.cpu.mode() == ExecMode::Handler || self.cpu.control() & 1 == 0;
            let exit_flags = if self.cpu.mode() == ExecMode::Handler {
                InsnFlags::EXIT | InsnFlags::MAY_WRITE_PC
            } else {
                InsnFlags::EXIT
            };
            let (cold, paused) = {
                let mut wrapper = CpuBus::new(&mut self.bus, &mut self.scs, privileged);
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
                    if outcome.is_fault() || outcome.flags().has(exit_flags) || wrapper.touched_scs
                    {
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
            if cold.is_none() && paused && self.tick < batch_end {
                self.poll_pause(batch_end);
                // The paused read changed no boundary-visible state and a
                // proof only advances CPU state and tick inside the window,
                // so execution resumes without the tail or the boundary
                // service; the pause is not a batch exit.
                if self.tick < batch_end {
                    self.path_counters.batched_ticks += ran;
                    resumed = true;
                    continue;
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
        }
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

    fn service_boundary(&mut self) {
        self.service_boundary_impl::<true>()
    }

    fn service_boundary_impl<const DELIVER: bool>(&mut self) {
        if self.bus.stopped && self.advance_deep_sleep() {
            return;
        }
        // Tails consume deadlines through the current tick. A masked pending
        // exception still needs arbitration after a register-only CPSIE.
        self.bus.set_now(self.tick);
        if self.scs.systick_deadline() <= self.tick.0 {
            self.scs.consume_systick(self.tick.0);
        }
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        self.boundary_dirty = self.scs.any_pending();
        if !self.sleep.wake(&self.cpu, &self.scs) {
            return;
        }
        if self.bus.stopped {
            self.bus.resume_stop();
            self.scs.resume_systick(self.tick.0);
        }
        if !DELIVER || !self.boundary_dirty {
            return;
        }
        if let Some(n) = exception::choose(&self.cpu, &self.scs) {
            if let Err(reason) = exception::take(&mut self.cpu, &mut self.bus, &mut self.scs, n) {
                self.halt = Some(reason);
            } else {
                self.sleep.event = true;
                self.sleep.observe_pending(&self.scs);
                self.boundary_dirty = self.scs.any_pending();
            }
        }
    }

    fn sample_irq_lines(&mut self) {
        if self.bus.take_flash_change() {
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
        const WWDG_IRQ: usize = 0;
        if self.bus.wwdg.read(mimop_stm32_common::ip::wwdg::CR) & mimop_stm32_common::ip::wwdg::WDGA
            != 0
        {
            self.scs.nvic.set_line(WWDG_IRQ, self.bus.wwdg.irq());
        }
        self.sleep.event |= self.bus.take_exti_event();
        // The NMI repeats until firmware clears CSSF (RM0008 §7.2.7).
        self.scs.hold_nmi(self.bus.clock_failed());
        self.bus.sample_io_lines(&mut self.scs.nvic);
        self.scs.nvic.repend_held();
        if self.bus.attention_pending() {
            self.service_bus_attention();
        }
    }

    // Preserve F103 halt precedence: strict limits take priority over unsupported operations.
    #[cold]
    fn service_bus_attention(&mut self) {
        if self.bus.has_op_limits() {
            let violations = self.bus.take_op_limits();
            self.op_limit_warnings.apply(
                self.op_limit_policy,
                violations,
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
    fn retry_unmapped_step(
        &mut self,
        pc: u32,
    ) -> Result<(), CpuError<mimop_cortex_m::v7m::CortexM3>> {
        let privileged = self.cpu.mode() == ExecMode::Handler || self.cpu.control() & 1 == 0;
        let mut inner = CpuBus::new(&mut self.bus, &mut self.scs, privileged);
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
        error: CpuError<mimop_cortex_m::v7m::CortexM3>,
        pc: u32,
    ) -> Result<(), CpuError<mimop_cortex_m::v7m::CortexM3>> {
        if matches!(&error, CpuError::BusError(BusError::Unmapped { .. }))
            && self.lenient_mmio.is_some()
        {
            self.retry_unmapped_step(pc)
        } else {
            Err(error)
        }
    }

    #[cold]
    fn handle_exit<const DEBUG: bool>(
        &mut self,
        result: Result<(), CpuError<mimop_cortex_m::v7m::CortexM3>>,
        pc: u32,
    ) {
        if DEBUG && matches!(result, Err(CpuError::Breakpoint { .. })) && self.debug_bkpt() {
            return;
        }
        if let Err(error) = result
            && let Err(error) = self.retry_unmapped_error(error, pc)
        {
            if let Some(reason) =
                system::silicon_halt(&error, pc, crate::silicon_map::unmodelled_silicon)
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
                    self.halt = Some(reason);
                } else {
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
                self.halt = Some(reason);
                return;
            }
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
            Some(Exit::Reset) => {
                if let Err(error) = self.system_reset(mimop_stm32_common::ip::ResetCause::Software)
                {
                    self.halt = Some(error);
                }
            }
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
                        self.halt = Some(e.into());
                    }
                }
            }
        }
    }

    /// Capture a side-effect-free state view at the current virtual tick.
    pub fn snapshot(&self) -> crate::snapshot::Stm32f103Snapshot {
        crate::snapshot::Stm32f103Snapshot::capture(self)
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
                self.lenient_mmio = Some(Box::new(LenientMmio::with_reset_values(
                    crate::lenient_reset_values::RESET_VALUES,
                )))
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

    pub fn lenient_mmio_warning_count(&self) -> usize {
        self.lenient_mmio
            .as_deref()
            .map_or(0, |mmio| mmio.warnings().len())
    }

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
    pub fn bus(&self) -> &Stm32f103Bus {
        &self.bus
    }
    /// Modify memory and peripherals for setup.
    pub fn bus_mut(&mut self) -> &mut Stm32f103Bus {
        self.boundary_dirty = true;
        &mut self.bus
    }
    /// Inject a host byte at a routed RX pad and latch its interrupt level.
    pub fn inject_rx_on_pin(&mut self, port: crate::gpio::PortId, pin: usize, data: u16) -> bool {
        self.boundary_dirty = true;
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
        self.boundary_dirty = true;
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
        self.boundary_dirty = true;
        let accepted = self.bus.push_rx_error_on_pin(port, pin, data, error, at);
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        accepted
    }
    /// Inspect system control state.
    pub fn scs(&self) -> &Scs {
        &self.scs
    }
    /// Allow host setup of system control state before execution.
    pub fn scs_mut(&mut self) -> &mut Scs {
        self.bus.invalidate_irq_lines();
        self.boundary_dirty = true;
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
        self.boundary_dirty = true;
        let mut wrapper = CpuBus::new(&mut self.bus, &mut self.scs, true);
        wrapper.tick = self.tick;
        if let Some(store) = self.lenient_mmio.as_mut() {
            store.without_warning_records(|store| {
                LenientBus::new(
                    wrapper,
                    store,
                    self.cpu.pc(),
                    self.tick.0,
                    crate::lenient_policy::Stm32Policy::new(),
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
        if let Some(store) = self.lenient_mmio.as_mut() {
            store.without_warning_records(|store| {
                Self::write_bus(
                    &mut LenientBus::new(
                        wrapper,
                        store,
                        self.cpu.pc(),
                        self.tick.0,
                        crate::lenient_policy::Stm32Policy::new(),
                    ),
                    address,
                    data,
                )
            })
        } else {
            Self::write_bus(&mut wrapper, address, data)
        }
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

impl Stm32f103System {
    /// Capture state at a public execution boundary.
    pub fn to_state(&self) -> Result<crate::state::Stm32f103State, mimop::state::StateError> {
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
        bus.sync(*tick);
        bus.iwdg.sync(self.tick.0);
        bus.wwdg.sync(self.tick.0);
        Ok(crate::state::Stm32f103State {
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

    /// Validate architectural state before rebuilding the derived pad routing.
    pub fn from_state(
        mut state: crate::state::Stm32f103State,
    ) -> Result<Self, mimop::state::StateError> {
        use mimop::state::RestoreState;
        state.validate_restored()?;
        state.rebuild_caches();
        let mut system = Self::new(state.hse_hz);
        system.lenient_mmio = state
            .lenient_mmio
            .map(|state| {
                LenientMmio::from_state(
                    state,
                    crate::lenient_reset_values::RESET_VALUES,
                    crate::lenient_policy::Stm32Policy::decode,
                )
            })
            .transpose()?
            .map(Box::new);
        system.cpu = state.cpu;
        system.bus = state.bus;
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

impl mimop::state::SaveState for Stm32f103System {
    fn save_state_with(
        &self,
        codec: mimop::state::StateCodec,
    ) -> Result<Vec<u8>, mimop::state::StateError> {
        mimop::state::encode_state_with(
            mimop::state::StateMeta {
                id: "mimop-stm32f103",
                variant: &[],
                schema_version: crate::state::STM32F103_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &self.to_state()?,
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), mimop::state::StateError> {
        let (_, state) = mimop::state::decode_state(
            bytes,
            "mimop-stm32f103",
            crate::state::STM32F103_STATE_SCHEMA_VERSION,
        )?;
        let mut restored = Self::from_state(state)?;
        restored.debug = std::mem::take(&mut self.debug);
        restored.debug.clear_skip();
        *self = restored;
        Ok(())
    }
}

pub use mimop_stm32_common::bmp;
mimop_stm32_common::impl_bmp_machine! { [] Stm32f103System,3,0x410,
 fn mapped(&mut self,_ap:u8,a:u32)->Option<u32>{bmp::component(Self::CORE,a).or_else(||self.debug_read_mapped_word(a))}
 fn run(&mut self,end:mimop::time::Tick){self.run_until(end)}
}

#[cfg(test)]
mod boundary;
