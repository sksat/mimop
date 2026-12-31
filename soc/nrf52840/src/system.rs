use crate::{Chip, bus::Bus};
use mimop::time::Tick;
use mimop_cortex_m::v7m::{
    CortexM4F,
    decode_cache::{DecodeCache, InsnFlags},
    exc_return::is_exc_return,
    execute::FusedState,
    fetch_policy::DirectFetch,
    fused::execute_one_cached_classified,
    state::{CpuState, ExecMode},
};
use mimop_cortex_m::v7m::{
    bus::{PollBus, V7mBus},
    cpu_bus::{AccessContext, CpuView},
    delivery as exception,
    scs::Scs,
    sleep::SleepState,
    system::{self, Exit},
};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct System {
    pub bus: Bus,
    pub cpu: CpuState<CortexM4F>,
    scs: Scs<Chip>,
    sleep: SleepState<Chip>,
    #[serde(skip, default = "DecodeCache::new")]
    cache: DecodeCache<CortexM4F>,
    pub tick: Tick,
    pub executed: u64,
    pub halt: Option<String>,
}
impl Default for System {
    fn default() -> Self {
        Self {
            bus: Bus::default(),
            cpu: fresh_cpu(),
            scs: Scs::new(),
            sleep: Default::default(),
            cache: DecodeCache::new(),
            tick: Tick(0),
            executed: 0,
            halt: None,
        }
    }
}
impl System {
    pub fn boot(&mut self) {
        self.cpu = fresh_cpu();
        self.cpu.set_sp_main(self.bus.peek(0, 4).unwrap() & !3);
        self.cpu.set_pc(self.bus.peek(4, 4).unwrap() & !1);
        self.scs.reset_at(self.tick.0);
        self.sleep = Default::default();
        self.cache = DecodeCache::new();
    }
    pub fn sync(&mut self) {
        self.bus.set_now(self.tick);
        if let Some(reason) = self.bus.failure.take() {
            self.halt = Some(reason)
        }
        if self.scs.systick_deadline() <= self.tick.0 {
            self.scs.consume_systick(self.tick.0)
        }
        match self.bus.sample(&mut self.scs.nvic) {
            crate::bus::Action::None => {}
            crate::bus::Action::Flush => self.cache = DecodeCache::new(),
            crate::bus::Action::Reset => {
                self.bus.dog_reset();
                self.boot()
            }
        }
        self.sleep.observe_pending(&self.scs);
    }
    pub fn idle_deadline(&self) -> Option<u64> {
        if self.sleep.clone().wake(&self.cpu, &self.scs) {
            return None;
        }
        Some(
            self.bus
                .next_event()
                .map_or(u64::MAX, |t| t.0)
                .min(self.scs.systick_deadline()),
        )
    }
    pub fn run(&mut self, end: Tick, mut observe: impl FnMut(&Self)) {
        while self.tick < end && self.halt.is_none() {
            if let Err(reason) = self.batch(end) {
                self.halt = Some(reason)
            }
            self.sync();
            observe(self);
        }
    }
    fn batch(&mut self, end: Tick) -> Result<(), String> {
        let was_sleeping = self.sleep.kind.is_some();
        let awake = self.sleep.wake(&self.cpu, &self.scs);
        if awake && was_sleeping {
            self.bus.watchdog_sleep(false);
        }
        let until = self
            .bus
            .next_event()
            .unwrap_or(end)
            .min(end)
            .min(Tick(self.scs.systick_deadline()));
        if !awake {
            self.tick = until;
            return Ok(());
        }
        if let Some(n) = exception::choose(&self.cpu, &self.scs) {
            exception::take(&mut self.cpu, &mut self.bus, &mut self.scs, n)?;
            self.sleep.event = true;
        }
        let exits = if self.cpu.mode() == ExecMode::Handler {
            InsnFlags::EXIT | InsnFlags::MAY_WRITE_PC
        } else {
            InsnFlags::EXIT
        };
        let context = AccessContext::current::<true, _>(&self.cpu, &self.scs);
        let mut view = CpuView::<_, true, _>::new(&mut self.bus, &mut self.scs, context);
        let mut fused = FusedState::new();
        let pc = loop {
            let pc = self.cpu.pc();
            view.tick = self.tick;
            let outcome = execute_one_cached_classified::<true, _, _, _>(
                &mut self.cpu,
                &mut view,
                &(),
                &mut (),
                &mut self.cache,
                &mut DirectFetch,
                &mut fused,
            );
            self.tick.0 += 1;
            self.executed += 1;
            if outcome.is_fault() || outcome.flags().has(exits) || view.touched_scs {
                fused.finish(outcome).map_err(|e| {
                    use mimop::bus::BusError;
                    use mimop_cortex_m::v7m::execute::CpuError;
                    if let CpuError::BusError(BusError::Unmapped { address }) = e {
                        format!(
                            "unsupported {} at {address:#010x} PC {pc:#010x}",
                            crate::bus::name(address)
                        )
                    } else {
                        system::cpu_halt(&e, pc)
                    }
                })?;
                break pc;
            }
            if view.needs_boundary || self.tick >= until {
                return Ok(());
            }
        };
        if self.cpu.mode() == ExecMode::Handler && is_exc_return(self.cpu.pc()) {
            exception::return_from(&mut self.cpu, &mut self.bus, &mut self.scs, pc)?;
            self.sleep.event = true;
            if let Some(reason) =
                system::sleep_on_exit(self.cpu.mode(), &self.scs, &mut self.sleep, pc)
            {
                return Err(reason);
            }
        }
        match system::take_control(
            &mut self.cpu,
            &mut self.scs,
            &mut self.sleep,
            pc,
            &mut Default::default(),
        ) {
            Some(Exit::Reset) => {
                self.bus.reset();
                self.boot()
            }
            Some(Exit::Halt(reason)) => return Err(reason),
            None => {}
        }
        if self.sleep.kind.is_some() {
            self.bus.watchdog_sleep(true);
        }
        Ok(())
    }
}
fn fresh_cpu() -> CpuState<CortexM4F> {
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

impl System {
    pub fn validate(&self) -> Result<(), mimop::state::StateError> {
        use mimop::state::StateError;
        system::validate_monitor(&self.cpu)?;
        system::validate_nvic(&self.scs)?;
        self.scs
            .mpu()
            .ok_or_else(|| StateError::InvalidState("missing MPU".into()))?
            .validate()
            .map_err(|s| StateError::InvalidState(s.into()))?;
        if self.executed > self.tick.0
            || !self.bus.valid(self.tick.0)
            || self.tick.0 == u64::MAX
            || self.scs.systick_deadline() <= self.tick.0
        {
            return Err(StateError::InvalidState(
                "nRF52840 memory, clock or peripheral state".into(),
            ));
        }
        Ok(())
    }
}

impl mimop::usb::link::Controller for System {
    type Device = crate::usbd::Device;

    fn link(&self) -> &mimop::usb::link::Link<Self::Device> {
        self.bus.link()
    }
    fn link_mut(&mut self) -> &mut mimop::usb::link::Link<Self::Device> {
        self.bus.link_mut()
    }
    fn change_cable(&mut self, plugged: bool) {
        self.bus.change_cable(plugged);
        // A POWER interrupt can wake the core even when unplugging cancels its last deadline.
        self.sync();
    }
    fn schedule_usb(&mut self) {
        self.bus.schedule_usb()
    }
}

#[cfg(test)]
#[test]
fn unplug_pends_power_without_another_instruction() {
    use mimop::bus::BusAccessor;
    use mimop::usb::UsbHost;
    let mut s = System::default();
    s.bus.usb.wired = true;
    s.set_cable(true);
    s.bus.write32(&(), 0x40000304, 1 << 8).unwrap();
    s.set_cable(false);
    assert!(s.scs.nvic.is_pending(0));
}
