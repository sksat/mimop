use super::*;

impl Stm32l476System {
    /// Capture state at a public execution boundary.
    pub fn to_state(&self) -> Result<crate::state::Stm32l476State, essiun_core::state::StateError> {
        use essiun_core::state::StateError;
        let Self {
            cpu,
            debug: _, // Host session survives restores but is never serialized.
            cache: _, // cache: a cold DecodeCache::new() is safe
            bus,
            lenient_mmio,
            scs,
            tick,
            halt,
            executed,         // public instruction counter reported by BoardSystem
            path_counters: _, // diagnostic counters
            lse_present,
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
        // Poll proofs skip lazy SysTick reads. Canonicalize through the last retired
        // tick without clearing COUNTFLAG or consuming the next CPU write's edge.
        let mut scs = scs.clone();
        const SYST_CVR: u32 = 0xe000_e018;
        scs.read_at(SYST_CVR, tick.0.saturating_sub(1)).unwrap();
        Ok(crate::state::Stm32l476State {
            cpu: cpu.clone(),
            bus,
            lenient_mmio: lenient_mmio.as_deref().map(LenientMmio::to_state),
            scs,
            tick: *tick,
            halt: halt.clone(),
            executed: *executed,
            lse_present: *lse_present,
            fault_policy: *fault_policy,
            sleep: sleep.clone(),
            op_limit_policy: *op_limit_policy,
            op_limit_warnings: op_limit_warnings.to_state(),
        })
    }

    /// Validate the full state before replacing the running machine.
    pub fn from_state(
        mut state: crate::state::Stm32l476State,
    ) -> Result<Self, essiun_core::state::StateError> {
        use essiun_core::state::RestoreState;
        state.validate_restored()?;
        state.rebuild_caches();
        let mut system = Self::new(state.lse_present);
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
        system.lse_present = state.lse_present;
        system.fault_policy = state.fault_policy;
        system.sleep = state.sleep;
        system.op_limit_policy = state.op_limit_policy;
        system.op_limit_warnings =
            essiun_core::op_limits::OpLimitRecorder::from_state(state.op_limit_warnings);
        system.boundary_dirty = true;
        Ok(system)
    }

    /// Fork architectural state at the current tick.
    pub fn fork(&self) -> Result<Self, essiun_core::state::StateError> {
        Self::from_state(self.to_state()?)
    }
}

impl essiun_core::state::SaveState for Stm32l476System {
    fn save_state_with(
        &self,
        codec: essiun_core::state::StateCodec,
    ) -> Result<Vec<u8>, essiun_core::state::StateError> {
        essiun_core::state::encode_state_with(
            essiun_core::state::StateMeta {
                id: "essiun-stm32l476",
                variant: &[],
                schema_version: crate::state::STM32L476_STATE_SCHEMA_VERSION,
                firmware_fingerprint: Some(essiun_core::state::firmware_fingerprint(
                    &self.bus.flash,
                )),
            },
            &self.to_state()?,
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), essiun_core::state::StateError> {
        let (header, state) = essiun_core::state::decode_state::<crate::state::Stm32l476State>(
            bytes,
            "essiun-stm32l476",
            crate::state::STM32L476_STATE_SCHEMA_VERSION,
        )?;
        if !header.variant.is_empty()
            || header.firmware_fingerprint
                != Some(essiun_core::state::firmware_fingerprint(&state.bus.flash))
        {
            return Err(essiun_core::state::StateError::InvalidState(
                "STM32L476 firmware fingerprint".into(),
            ));
        }
        let mut restored = Self::from_state(state)?;
        restored.debug = std::mem::take(&mut self.debug);
        restored.debug.clear_skip();
        *self = restored;
        Ok(())
    }
}
