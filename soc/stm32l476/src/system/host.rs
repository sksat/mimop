use super::*;

impl Stm32l476System {
    /// Capture a side-effect-free state view at the current virtual tick.
    pub fn snapshot(&self) -> crate::snapshot::Stm32l476Snapshot {
        crate::snapshot::Stm32l476Snapshot::capture(self)
    }
    pub fn is_halted(&self) -> bool {
        self.halt.is_some()
    }
    pub fn is_sleeping(&self) -> bool {
        self.sleep.kind.is_some()
    }
    pub fn power_state(&self) -> crate::sleep::PowerState {
        self.bus.power
    }
    pub fn sleep_kind(&self) -> Option<SleepKind> {
        self.sleep.kind
    }
    pub fn event_register(&self) -> bool {
        self.sleep.event
    }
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
    pub fn cpu(&self) -> &CpuState {
        &self.cpu
    }
    pub fn cpu_mut(&mut self) -> &mut CpuState {
        self.boundary_dirty = true;
        &mut self.cpu
    }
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
    /// Return first-access diagnostics recorded by lenient MMIO mode.
    pub fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.lenient_mmio
            .as_deref()
            .map_or_else(Vec::new, LenientMmio::warning_lines)
    }
    pub fn bus(&self) -> &Stm32l476Bus {
        &self.bus
    }
    pub fn bus_mut(&mut self) -> &mut Stm32l476Bus {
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
        error: mimop_core::fault::UartLineError,
        at: Tick,
    ) -> bool {
        self.boundary_dirty = true;
        let accepted = self.bus.push_rx_error_on_pin(port, pin, data, error, at);
        self.sample_irq_lines();
        self.sleep.observe_pending(&self.scs);
        accepted
    }
    pub fn scs(&self) -> &Scs {
        &self.scs
    }
    pub fn scs_mut(&mut self) -> &mut Scs {
        self.bus.invalidate_lines();
        self.boundary_dirty = true;
        &mut self.scs
    }
    /// Read current HCLK; firmware SYSCLK switches change this value.
    pub fn sys_clk_hz(&self) -> u32 {
        self.bus.rcc().hclk_hz()
    }
    /// Inspect memory without bus side effects.
    pub fn peek(&self, address: u32, width: usize) -> Option<u32> {
        self.bus.peek(address, width)
    }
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
    pub fn cpu_write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.cpu_write_sized(address, &value.to_le_bytes())
    }
    pub(super) fn cpu_write_sized(&mut self, address: u32, data: &[u8]) -> Result<(), BusError> {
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
                        crate::lenient_policy::Stm32Policy::new(),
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

use crate::{
    i2c::{I2cComponent, I2cId, I2cPort},
    spi::{SpiComponent, SpiId, SpiPort},
};
impl Stm32l476System {
    /// Instance connection bypasses the AF pads. Optional GPIO CS is active low.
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
        id: crate::spi::SpiId,
        model: crate::spi::SpiComponent,
        cs: Option<crate::gpio::Pad>,
        pads: crate::spi::SpiPads,
    ) -> usize {
        self.bus_mut()
            .attach_spi_component_routed(id, model, cs, pads)
    }
    pub fn attach_i2c_component_routed(
        &mut self,
        id: crate::i2c::I2cId,
        model: crate::i2c::I2cComponent,
        pads: (crate::gpio::Pad, crate::gpio::Pad),
    ) -> usize {
        self.bus_mut().attach_i2c_component_routed(id, model, pads)
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        self.bus().spi_port(id)
    }
    /// Instance connection bypasses the SCL and SDA pads.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.bus_mut().attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.bus().i2c_port(id)
    }
}
