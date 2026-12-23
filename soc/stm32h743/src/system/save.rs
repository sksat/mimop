use super::*;
impl Stm32h743System {
    /// Capture state at a public execution boundary.
    pub fn to_state(&self) -> Result<crate::state::Stm32h743State, essiun_core::state::StateError> {
        use essiun_core::state::StateError;
        let Self {
            _run_loop: _, // alignment marker
            cpu,
            cache: _, // Decode entries can be reconstructed from memory.
            debug: _, // Debugger sessions belong to the host.
            bus,
            lenient_mmio,
            scs,
            tick,
            halt,
            executed,         // public instruction counter reported by BoardSystem
            path_counters: _, // diagnostic counters
            fault_policy,
            sleep,
            op_limit_policy,
            op_limit_warnings,
            boundary_dirty: _,  // Restore forces boundary resampling.
            poll_ff_backoff: _, // performance-only polling hint
        } = self;
        if scs.has_unsupported_state() {
            return Err(StateError::Unsupported(
                "pending unsupported SCS access".into(),
            ));
        }
        let mut bus = bus.clone();
        bus.canonicalize_state(*tick);
        Ok(crate::state::Stm32h743State {
            cpu: cpu.clone(),
            bus,
            lenient_mmio: lenient_mmio.as_deref().map(LenientMmio::to_state),
            scs: scs.clone(),
            tick: *tick,
            halt: halt.clone(),
            executed: *executed,
            fault_policy: *fault_policy,
            sleep: sleep.clone(),
            op_limit_policy: *op_limit_policy,
            op_limit_warnings: op_limit_warnings.to_state(),
        })
    }

    /// Validate architectural state before replacing the live machine.
    pub fn from_state(
        mut state: crate::state::Stm32h743State,
    ) -> Result<Self, essiun_core::state::StateError> {
        use essiun_core::state::RestoreState;
        state.validate_restored()?;
        state.rebuild_caches();
        let part = state.part();
        let mut system = Self::from_bus(state.bus);
        system.lenient_mmio = state
            .lenient_mmio
            .map(|state| {
                LenientMmio::from_state(state, crate::lenient_reset_values::RESET_VALUES, |a| {
                    part.decode(a)
                })
            })
            .transpose()?
            .map(Box::new);
        system.cpu = state.cpu;
        system.scs = state.scs;
        system.tick = state.tick;
        system.halt = state.halt;
        system.executed = state.executed;
        system.fault_policy = state.fault_policy;
        system.sleep = state.sleep;
        system.op_limit_policy = state.op_limit_policy;
        system.op_limit_warnings =
            essiun_core::op_limits::OpLimitRecorder::from_state(state.op_limit_warnings);
        Ok(system)
    }

    /// Fork architectural state at a public execution boundary.
    /// Forks start without an attached debugger or breakpoints.
    pub fn fork(&self) -> Result<Self, essiun_core::state::StateError> {
        Self::from_state(self.to_state()?)
    }
}

impl essiun_core::state::SaveState for Stm32h743System {
    fn save_state_with(
        &self,
        codec: essiun_core::state::StateCodec,
    ) -> Result<Vec<u8>, essiun_core::state::StateError> {
        essiun_core::state::encode_state_with(
            essiun_core::state::StateMeta {
                id: "essiun-stm32h743",
                variant: &essiun_core::state::variant_bytes(&self.bus.part())?,
                schema_version: crate::state::STM32H743_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &self.to_state()?,
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), essiun_core::state::StateError> {
        let (header, state): (_, crate::state::Stm32h743State) = essiun_core::state::decode_state(
            bytes,
            "essiun-stm32h743",
            crate::state::STM32H743_STATE_SCHEMA_VERSION,
        )?;
        if state.part() != self.bus.part()
            || header.variant != essiun_core::state::variant_bytes(&self.bus.part())?
        {
            return Err(essiun_core::state::StateError::InvalidState(format!(
                "STM32 part mismatch: expected {:?}, payload {:?}",
                self.bus.part(),
                state.part()
            )));
        }
        let mut restored = Self::from_state(state)?;
        restored.debug = std::mem::take(&mut self.debug);
        restored.debug.clear_skip();
        *self = restored;
        Ok(())
    }
}
