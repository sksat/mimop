//! STM32L476 architectural state; the payload schema version is tracked separately.
use crate::{bus::Stm32l476Bus, cpu::CpuState, scs::Scs, sleep::SleepState};
use essiun_core::{
    board::FaultPolicy,
    op_limits::{OpLimitPolicy, OpLimitState},
    time::Tick,
};

pub const STM32L476_STATE_SCHEMA_VERSION: u32 = 4;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Stm32l476State {
    pub(crate) cpu: CpuState,
    pub(crate) lenient_mmio: Option<essiun_core::lenient_mmio::LenientMmioState>,
    pub(crate) bus: Stm32l476Bus,
    pub(crate) scs: Scs,
    pub(crate) tick: Tick,
    pub(crate) halt: Option<String>,
    pub(crate) executed: u64,
    pub(crate) lse_present: bool,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) sleep: SleepState,
    pub(crate) op_limit_policy: OpLimitPolicy,
    pub(crate) op_limit_warnings: OpLimitState,
}

impl Stm32l476State {
    pub fn hse_hz(&self) -> Option<u32> {
        self.bus.rcc().hse_hz
    }

    /// A board restore must preserve the physical oscillator configuration.
    pub fn lse_present(&self) -> bool {
        self.lse_present
    }
}

impl essiun_core::state::RestoreState for Stm32l476State {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        self.scs
            .mpu()
            .expect("L476 MPU")
            .validate_restored()
            .map_err(|reason| essiun_core::state::StateError::InvalidState(reason.into()))?;
        self.bus.validate_restored()?;
        let n = self.scs.nvic.snapshot();
        if (self.bus.power == crate::sleep::PowerState::Run) != self.sleep.kind.is_none()
            || self.executed > self.tick.0
            || self.bus.now() != self.tick
            || self.lse_present != self.bus.rcc().lse_present
            || n.priority.iter().any(|p| p & 15 != 0)
            || [n.enabled, n.pending, n.active, n.line]
                .iter()
                .any(|words| {
                    words
                        .iter()
                        .zip(crate::nvic::IMPLEMENTED)
                        .any(|(&w, m)| w & !m != 0)
                })
        {
            return Err(essiun_core::state::StateError::InvalidState(
                "STM32L476 clock or NVIC state".into(),
            ));
        }
        essiun_stm32_mainline::system::validate_monitor(&self.cpu)
    }

    fn rebuild_caches(&mut self) {
        self.bus.rebuild_caches();
    }
}

#[cfg(test)]
mod lenient_state_tests {
    use essiun_core::lenient_mmio::{
        LenientMmioState, LenientMmioWarningState, MmioAccessDirection, MmioPolicy,
    };
    use essiun_core::state::{SaveState, StateError, StateMeta, encode_state};

    #[test]
    fn corrupt_lenient_records_leave_target_unchanged() {
        let mut source = crate::system::Stm32l476System::new(true);
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        let valid = LenientMmioWarningState {
            block_name: "UART4".into(),
            block_base: 0x4000_4c00,
            address: 0x4000_4c00,
            first_address: 0x4000_4c00,
            direction: MmioAccessDirection::Read,
            width: 4,
            first_tick: 1,
            pc: 0x100,
        };
        let mut target = crate::system::Stm32l476System::new(true);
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
                    id: "essiun-stm32l476",
                    variant: &variant,
                    schema_version: super::STM32L476_STATE_SCHEMA_VERSION,
                    firmware_fingerprint: Some(essiun_core::state::firmware_fingerprint(
                        &state.bus.flash,
                    )),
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
        let mut source = crate::system::Stm32l476System::new(true);
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        state.lenient_mmio = Some(LenientMmioState {
            values: [(0x420a_8000, 0x1234_5678)].into(),
            warnings: vec![],
        });
        let variant = Vec::new();
        let bytes = encode_state(
            StateMeta {
                id: "essiun-stm32l476",
                variant: &variant,
                schema_version: super::STM32L476_STATE_SCHEMA_VERSION,
                firmware_fingerprint: Some(essiun_core::state::firmware_fingerprint(
                    &state.bus.flash,
                )),
            },
            &state,
        )
        .unwrap();
        let mut target = crate::system::Stm32l476System::new(true);
        let before = target.save_state().unwrap();
        assert!(matches!(
            target.restore_state(&bytes),
            Err(StateError::InvalidState(_))
        ));
        assert_eq!(target.save_state().unwrap(), before);
    }
}

#[cfg(test)]
mod integrity {
    use crate::system::Stm32l476System;
    use essiun_core::state::{SaveState, StateMeta, encode_state, firmware_fingerprint};
    #[test]
    fn malformed_payload_is_rejected_before_swap() {
        let mut target = Stm32l476System::new(false);
        let before = target.save_state().unwrap();
        for i in 0..4 {
            let mut state = Stm32l476System::new(true).to_state().unwrap();
            let fingerprint = firmware_fingerprint(&state.bus.flash);
            match i {
                0 => state.bus.flash[0] ^= 1,
                1 => state.bus.sram.truncate(96 * 1024),
                2 => state.bus.acr |= 1 << 31,
                _ => state.executed = 1,
            }
            let bytes = encode_state(
                StateMeta {
                    id: "essiun-stm32l476",
                    variant: &[],
                    schema_version: super::STM32L476_STATE_SCHEMA_VERSION,
                    firmware_fingerprint: Some(fingerprint),
                },
                &state,
            )
            .unwrap();
            assert!(target.restore_state(&bytes).is_err());
            assert!(target.save_state().unwrap() == before);
        }
    }
}
