//! STM32F103 architectural state; the payload schema version is tracked separately.
use crate::{bus::Stm32f103Bus, cpu::CpuState, scs::Scs, sleep::SleepState};
use mimop::{
    board::FaultPolicy,
    op_limits::{OpLimitPolicy, OpLimitState},
    time::Tick,
};

pub const STM32F103_STATE_SCHEMA_VERSION: u32 = 17;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Stm32f103State {
    pub(crate) cpu: CpuState,
    pub(crate) lenient_mmio: Option<mimop::lenient_mmio::LenientMmioState>,
    pub(crate) bus: Stm32f103Bus,
    pub(crate) scs: Scs,
    pub(crate) tick: Tick,
    pub(crate) halt: Option<String>,
    pub(crate) executed: u64,
    pub(crate) hse_hz: Option<u32>,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) sleep: SleepState,
    pub(crate) op_limit_policy: OpLimitPolicy,
    pub(crate) op_limit_warnings: OpLimitState,
}

impl mimop::state::RestoreState for Stm32f103State {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        self.bus.validate_restored()?;
        if self.bus.stopped && (self.sleep.kind.is_none() || self.scs.scr() & 4 == 0) {
            return Err(mimop::state::StateError::InvalidState("F103 Stop".into()));
        }
        mimop_cortex_m::v7m::system::validate_nvic(&self.scs)?;
        mimop_cortex_m::v7m::system::validate_monitor(&self.cpu)
    }

    fn rebuild_caches(&mut self) {
        self.bus.rebuild_caches();
    }
}

#[cfg(test)]
mod lenient_state_tests {
    use mimop::lenient_mmio::{
        LenientMmioState, LenientMmioWarningState, MmioAccessDirection, MmioPolicy,
    };
    use mimop::state::{SaveState, StateError, StateMeta, encode_state};

    #[test]
    fn corrupt_lenient_records_leave_target_unchanged() {
        let mut source = crate::system::Stm32f103System::new(None);
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        let valid = LenientMmioWarningState {
            block_name: "CAN1".into(),
            block_base: 0x4000_6400,
            address: 0x4000_6400,
            first_address: 0x4000_6400,
            direction: MmioAccessDirection::Read,
            width: 4,
            first_tick: 1,
            pc: 0x100,
        };
        let mut target = crate::system::Stm32f103System::new(None);
        let before = target.save_state().unwrap();
        for warnings in [
            vec![LenientMmioWarningState {
                block_name: "UNKNOWN".into(),
                ..valid.clone()
            }],
            vec![valid.clone(), valid.clone()],
        ] {
            state.lenient_mmio = Some(LenientMmioState {
                values: Default::default(),
                warnings,
            });
            let variant = Vec::new();
            let bytes = encode_state(
                StateMeta {
                    id: "mimop-stm32f103",
                    variant: &variant,
                    schema_version: super::STM32F103_STATE_SCHEMA_VERSION,
                    firmware_fingerprint: None,
                },
                &state,
            )
            .unwrap();
            assert!(matches!(
                target.restore_state(&bytes),
                Err(StateError::InvalidState(_))
            ));
            assert_eq!(target.save_state().unwrap(), before);
        }
    }

    #[test]
    fn alias_value_key_is_rejected_without_changing_target() {
        let mut source = crate::system::Stm32f103System::new(None);
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        state.lenient_mmio = Some(LenientMmioState {
            values: [(0x420a_8000, 0x1234_5678)].into(),
            warnings: vec![],
        });
        let variant = Vec::new();
        let bytes = encode_state(
            StateMeta {
                id: "mimop-stm32f103",
                variant: &variant,
                schema_version: super::STM32F103_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &state,
        )
        .unwrap();
        let mut target = crate::system::Stm32f103System::new(None);
        let before = target.save_state().unwrap();
        assert!(matches!(
            target.restore_state(&bytes),
            Err(StateError::InvalidState(_))
        ));
        assert_eq!(target.save_state().unwrap(), before);
    }
}
