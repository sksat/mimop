//! Single-core Cortex-M4F machine.
use crate::{
    bus::Stm32f411Bus,
    cpu::{CpuState, DecodeCache},
    cpu_bus::CpuBus,
    elf::{ElfError, ElfLoadResult},
    exception,
    scs::Scs,
};
use essiun_core::{
    board::FaultPolicy,
    bus::{BusAccessor, BusError},
    time::Tick,
};
use essiun_cortex_m::mainline::{
    decode_cache::InsnFlags,
    execute::{CpuError, FusedState},
    fetch_policy::DirectFetch,
    state::ExecMode,
};

/// Single-core STM32F411 machine.
pub struct Stm32f411System {
    cpu: CpuState,
    cache: DecodeCache,
    bus: Stm32f411Bus,
    scs: Scs,
    tick: Tick,
    halt: Option<String>,
    executed: u64,
    hse_hz: Option<u32>,
    fault_policy: FaultPolicy,
}
impl Stm32f411System {
    /// Create a machine with the optional HSE frequency.
    pub fn new(hse_hz: Option<u32>) -> Self {
        Self {
            cpu: fresh_cpu(),
            cache: DecodeCache::new(),
            bus: Stm32f411Bus::new(hse_hz),
            scs: Scs::new(),
            tick: Tick(0),
            halt: None,
            executed: 0,
            hse_hz,
            fault_policy: FaultPolicy::Deliver,
        }
    }
    /// Load an ARM ELF into a fresh erased-flash machine at tick zero and boot its reset vector.
    pub fn load_elf(&mut self, bytes: &[u8]) -> Result<ElfLoadResult, ElfError> {
        let mut staged = Stm32f411Bus::new(self.hse_hz);
        let result = crate::elf::load_elf(&mut staged, bytes)?;
        self.bus = staged;
        self.tick = Tick(0);
        self.executed = 0;
        self.reset_core();
        self.boot_vectors().map_err(ElfError::Reset)?;
        Ok(result)
    }
    /// Reset hardware and restart from flash vectors without rewinding virtual time.
    pub fn reset(&mut self) -> Result<(), String> {
        self.reset_hardware();
        self.reset_core();
        self.boot_vectors()
    }
    fn reset_hardware(&mut self) {
        self.bus = self.bus.rebuilt_for_reset(self.hse_hz, self.tick);
    }
    fn reset_core(&mut self) {
        self.scs.reset_at(self.tick.0);
        self.cpu = fresh_cpu();
        self.cache = DecodeCache::new();
        self.halt = None;
    }
    fn boot_vectors(&mut self) -> Result<(), String> {
        let sp = self.bus.peek(0, 4).ok_or("missing initial SP vector")?;
        let vector = self.bus.peek(4, 4).ok_or("missing reset vector")?;
        if vector & 1 == 0 {
            return Err(format!("reset vector {vector:#010x} has Thumb bit clear"));
        }
        self.cpu.sp_main = sp & !3;
        self.cpu.pc = vector & !1;
        Ok(())
    }
    /// Execute one instruction and service due serial events.
    pub fn step_one(&mut self) -> bool {
        self.execute::<false>()
    }
    fn execute<const FUSED: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            self.bus.set_now(self.tick);
            return false;
        }
        self.service_boundary();
        if self.halt.is_some() {
            return false;
        }
        let pc = self.cpu.pc;
        self.bus.set_now(self.tick);
        let privileged = self.cpu.mode == ExecMode::Handler || self.cpu.control & 1 == 0;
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
        self.tick = Tick(self.tick.0 + 1);
        self.executed += 1;
        self.handle_exit(result, pc);
        self.scs.consume_systick(self.tick.0);
        self.bus.set_now(self.tick);
        self.halt.is_none()
    }
    /// Execute instructions through a shared CPU bus until the limit or a halt.
    pub fn run_until(&mut self, limit: Tick) {
        if self.halt.is_some() {
            self.bus.set_now(self.tick);
            return;
        }
        self.bus.set_now(self.tick);
        while self.tick < limit && self.halt.is_none() {
            self.service_boundary();
            if self.halt.is_some() {
                break;
            }
            let mut fused = FusedState::new();
            let serial_end = self.bus.next_event().map_or(limit, |due| due.min(limit));
            let batch_end = Tick(serial_end.0.min(self.scs.systick_deadline()));
            let privileged = self.cpu.mode == ExecMode::Handler || self.cpu.control & 1 == 0;
            let exit_flags = if self.cpu.mode == ExecMode::Handler {
                InsnFlags::EXIT | InsnFlags::MAY_WRITE_PC
            } else {
                InsnFlags::EXIT
            };
            let cold = {
                let mut wrapper = CpuBus::new(&mut self.bus, &mut self.scs, privileged);
                loop {
                    let pc = self.cpu.pc;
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
                    let exit = outcome.is_fault()
                        || outcome.flags().has(exit_flags)
                        || wrapper.touched_scs
                        || self.cpu.wfi_requested
                        || self.cpu.wfe_requested;
                    if exit {
                        break Some((pc, fused.finish(outcome)));
                    }
                    if outcome.flags().has(InsnFlags::MEM) && wrapper.touched_mmio {
                        break None;
                    }
                    if self.tick >= batch_end {
                        break None;
                    }
                }
            };
            if let Some((pc, result)) = cold {
                self.handle_exit(result, pc);
            }
            self.scs.consume_systick(self.tick.0);
            self.bus.set_now(self.tick);
        }
    }

    fn service_boundary(&mut self) {
        self.bus.set_now(self.tick);
        self.scs.consume_systick(self.tick.0);
        if !self.scs.any_pending() {
            return;
        }
        if let Some(n) = exception::choose(&self.cpu, &self.scs)
            && let Err(reason) = exception::take(&mut self.cpu, &mut self.bus, &mut self.scs, n)
        {
            self.halt = Some(reason);
        }
    }

    #[cold]
    fn handle_exit(
        &mut self,
        result: Result<(), CpuError<essiun_cortex_m::mainline::CortexM4F>>,
        pc: u32,
    ) {
        if let Err(error) = result {
            if let CpuError::BusError(BusError::Unmapped { address })
            | CpuError::FetchError(BusError::Unmapped { address }) = &error
                && crate::silicon_map::unmodelled_slave(*address)
            {
                self.halt = Some(format!(
                    "unmodelled silicon address {address:#010x} at PC {pc:#010x}"
                ));
                return;
            }
            if self.fault_policy == FaultPolicy::Deliver
                && let Some((n, bits, bfar)) = exception::classify(&error)
            {
                if let Err(reason) =
                    exception::fault(&mut self.cpu, &mut self.bus, &mut self.scs, n, bits, bfar)
                {
                    self.halt = Some(reason);
                }
                return;
            }
            let address = match &error {
                CpuError::BusError(BusError::Unmapped { address })
                | CpuError::BusError(BusError::Alignment { address, .. })
                | CpuError::BusError(BusError::ReadOnly { address })
                | CpuError::BusError(BusError::AccessViolation { address })
                | CpuError::BusError(BusError::PrivilegeViolation { address })
                | CpuError::FetchError(BusError::Unmapped { address })
                | CpuError::FetchError(BusError::Alignment { address, .. })
                | CpuError::FetchError(BusError::ReadOnly { address })
                | CpuError::FetchError(BusError::AccessViolation { address })
                | CpuError::FetchError(BusError::PrivilegeViolation { address }) => {
                    format!(" at address {address:#010x}")
                }
                _ => String::new(),
            };
            self.halt = Some(format!("CPU error at PC {pc:#010x}: {error:?}{address}"));
        } else if let Err(reason) =
            exception::return_from(&mut self.cpu, &mut self.bus, &mut self.scs, pc)
        {
            self.halt = Some(reason);
        } else if let Some(reason) = self.scs.take_unsupported() {
            self.halt = Some(format!("{reason} at PC {pc:#010x}"));
        } else if self.scs.take_reset_request() {
            if let Err(error) = self.reset() {
                self.halt = Some(error);
            }
        } else if self.cpu.wfi_requested {
            self.halt = Some(format!(
                "WFI unsupported: no exception delivery yet at PC {pc:#010x}"
            ));
        } else if self.cpu.wfe_requested {
            self.halt = Some(format!(
                "WFE unsupported: no exception delivery yet at PC {pc:#010x}"
            ));
        }
    }

    /// Capture a side-effect-free state view at the current virtual tick.
    pub fn snapshot(&self) -> crate::snapshot::Stm32f411Snapshot {
        crate::snapshot::Stm32f411Snapshot::capture(self)
    }
    /// Report whether execution has stopped.
    pub fn is_halted(&self) -> bool {
        self.halt.is_some()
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
    /// Inspect memory and peripherals.
    pub fn bus(&self) -> &Stm32f411Bus {
        &self.bus
    }
    /// Modify memory and peripherals for setup.
    pub fn bus_mut(&mut self) -> &mut Stm32f411Bus {
        &mut self.bus
    }
    /// Inspect system control state.
    pub fn scs(&self) -> &Scs {
        &self.scs
    }
    /// Allow host setup of system control state before execution.
    pub fn scs_mut(&mut self) -> &mut Scs {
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
        wrapper.read32(&(), address)
    }
    /// Write a word through the CPU memory view.
    pub fn cpu_write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        let mut wrapper = CpuBus::new(&mut self.bus, &mut self.scs, true);
        wrapper.tick = self.tick;
        wrapper.write32(&(), address, value)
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
    }
}
