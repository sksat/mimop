use super::*;
use crate::{
    i2c::{I2cComponent, I2cId, I2cPort},
    spi::{SpiComponent, SpiId, SpiPort},
};
impl Stm32h743System {
    pub fn attach_qspi_flash(
        &mut self,
        wiring: crate::bus::QspiWiring,
        flash: mimop::components::spi_nor::SpiNor,
    ) -> usize {
        self.bus_mut().attach_qspi_flash(wiring, flash)
    }
    pub fn qspi_storage(&self, id: usize) -> &[u8] {
        self.bus().qspi_storage(id)
    }
    pub fn qspi_storage_mut(&mut self, id: usize) -> &mut [u8] {
        self.bus_mut().qspi_storage_mut(id)
    }

    /// CS is active low. With no GPIO specified the component is always selected.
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
        self.bus.spi_port(id)
    }
    /// Remove every SPI and I2C component, routed or not.
    pub fn detach_bus_components(&mut self) {
        self.bus_mut().detach_bus_components()
    }
    /// Instance connection bypasses the SCL and SDA pads.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.bus_mut().attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.bus.i2c_port(id)
    }

    /// Capture a side-effect-free state view at the current virtual tick.
    pub fn snapshot(&self) -> crate::snapshot::Stm32h743Snapshot {
        crate::snapshot::Stm32h743Snapshot::capture(self)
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
    /// Read elapsed CPU clock instruction ticks.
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
    pub fn bus(&self) -> &Stm32h743Bus {
        &self.bus
    }
    /// Modify memory and peripherals for setup.
    pub fn bus_mut(&mut self) -> &mut Stm32h743Bus {
        self.boundary_dirty = true;
        &mut self.bus
    }
    pub fn take_tx(&mut self, id: UsartId) -> Vec<TxFrame> {
        self.bus.take_tx(id)
    }
    pub fn gpio_levels(&self, port: crate::gpio::PortId) -> u16 {
        self.bus.gpio(port).pad_levels()
    }
    /// External drives share the current instruction boundary with EXTI and capture.
    pub fn sample_gpio_inputs(&mut self) {
        self.boundary_dirty = true;
        self.sample_irq_lines(self.cpu.pc());
        self.sleep.observe_pending(&self.scs);
        self.wake();
    }
    pub fn inject_rx(&mut self, id: UsartId, data: u16) -> bool {
        if self.bus.power.deep() || !self.bus.usart(id).rx_enabled() {
            return false;
        }
        self.bus.usart_mut(id).inject_rx(data, self.tick);
        self.bus.drive_rts();
        self.bus.service_dma();
        self.boundary_dirty = true;
        self.sample_irq_lines(self.cpu.pc());
        self.sleep.observe_pending(&self.scs);
        true
    }
    pub fn push_rx(&mut self, id: UsartId, data: u16, at: Tick) -> bool {
        self.bus_mut().usart_mut(id).push_rx(data, at)
    }
    pub fn push_rx_error(
        &mut self,
        id: UsartId,
        data: u16,
        error: mimop::fault::UartLineError,
        at: Tick,
    ) -> bool {
        self.bus_mut().usart_mut(id).push_rx_error(data, error, at)
    }
    /// Inspect system control state.
    pub fn scs(&self) -> &Scs {
        &self.scs
    }
    /// Allow host setup of system control state before execution.
    pub fn scs_mut(&mut self) -> &mut Scs {
        self.boundary_dirty = true;
        &mut self.scs
    }
    /// Virtual tick frequency after D1CPRE, before the AHB prescaler.
    pub fn sys_clk_hz(&self) -> u32 {
        self.bus.rcc().clocks().cpu_hz
    }
    /// Inspect memory without bus side effects.
    pub fn peek(&self, address: u32, width: usize) -> Option<u32> {
        // Debug patches must be able to repair words rejected by the CPU and poll proof.
        if (1..=4).contains(&width)
            && let Some((0, _)) = crate::memory_map::window(address, width as u32)
        {
            let mut bytes = [0; 4];
            bytes[..width].copy_from_slice(self.bus.memory_slice(address, width)?);
            return Some(u32::from_le_bytes(bytes));
        }
        self.bus
            .peek(address, width)
            .or_else(|| self.bus.peek_adc(address, width, self.tick))
            .or_else(|| self.bus.peek_signature(address, width))
    }
    /// Read a word through the CPU memory view.
    pub fn cpu_read32(&mut self, address: u32) -> Result<u32, BusError> {
        self.boundary_dirty = true;
        let context = AccessContext::fixed(true, self.negative_priority());
        let part = self.bus.part();
        let mut wrapper = CpuView::<_, true, _>::new(&mut self.bus, &mut self.scs, context);
        wrapper.tick = self.tick;
        let result = if let Some(store) = self.lenient_mmio.as_mut() {
            store.without_warning_records(|store| {
                LenientBus::new(wrapper, store, self.cpu.pc(), self.tick.0, part)
                    .read32(&(), address)
            })
        } else {
            wrapper.read32(&(), address)
        };
        self.bus.flash_if.replace_stall(0);
        result
    }
    /// Write a word through the CPU memory view.
    pub fn cpu_write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.write_cpu_view(address, &value.to_le_bytes(), false)
    }
    /// Write for a debugger, which the DWT lock does not stop.
    pub(super) fn cpu_write_sized(&mut self, address: u32, data: &[u8]) -> Result<(), BusError> {
        self.write_cpu_view(address, data, true)
    }
    fn write_cpu_view(
        &mut self,
        address: u32,
        data: &[u8],
        debugger: bool,
    ) -> Result<(), BusError> {
        if debugger && let Some(locked) = self.scs.pass_dwt_lock() {
            let result = self.write_cpu_view(address, data, false);
            self.scs.restore_dwt_lock(locked);
            return result;
        }
        self.boundary_dirty = true;
        let context = AccessContext::fixed(true, self.negative_priority());
        let part = self.bus.part();
        let mut wrapper = CpuView::<_, true, _>::new(&mut self.bus, &mut self.scs, context);
        wrapper.tick = self.tick;
        let result = if let Some(store) = self.lenient_mmio.as_mut() {
            store.without_warning_records(|store| {
                Self::write_bus(
                    &mut LenientBus::new(wrapper, store, self.cpu.pc(), self.tick.0, part),
                    address,
                    data,
                )
            })
        } else {
            Self::write_bus(&mut wrapper, address, data)
        };
        self.bus.flash_if.replace_stall(0);
        self.transfer_scs_op_limits();
        result
    }
}

impl Stm32h743System {
    /// Set the external voltage at the current CPU tick.
    pub fn set_adc_pad(
        &mut self,
        pad: crate::adc::Pad,
        mv: Option<u32>,
    ) -> Result<(), &'static str> {
        self.bus.advance_to(self.tick);
        self.bus_mut().set_adc_pad(pad, mv)
    }
    pub fn adc_pad(&self, pad: crate::adc::Pad) -> Option<u32> {
        self.bus.adc_pad(pad)
    }
}
