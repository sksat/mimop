//! STM32F4 architectural state; the payload schema version is tracked separately.
use crate::{
    bus::Stm32f4Bus,
    chip::{F4Chip, Stm32f411},
    cpu::CpuState,
};
use essiun_core::{
    board::FaultPolicy,
    op_limits::{OpLimitPolicy, OpLimitState},
    time::Tick,
};
use essiun_stm32_mainline::{scs::Scs, sleep::SleepState};

pub type Stm32f411State = Stm32f4State<Stm32f411>;

pub const STM32F411_STATE_SCHEMA_VERSION: u32 = 6;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct Stm32f4State<C: F4Chip> {
    pub(crate) cpu: CpuState,
    pub(crate) lenient_mmio: Option<essiun_core::lenient_mmio::LenientMmioState>,
    pub(crate) bus: Stm32f4Bus<C>,
    pub(crate) scs: Scs<C>,
    pub(crate) tick: Tick,
    pub(crate) halt: Option<String>,
    pub(crate) executed: u64,
    pub(crate) hse_hz: Option<u32>,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) sleep: SleepState<C>,
    pub(crate) op_limit_policy: OpLimitPolicy,
    pub(crate) op_limit_warnings: OpLimitState,
}

impl<C: F4Chip> Stm32f4State<C> {
    pub fn hse_hz(&self) -> Option<u32> {
        self.hse_hz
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
        let mut source = crate::system::Stm32f411System::new(None);
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        let valid = LenientMmioWarningState {
            block_name: "RTC".into(),
            block_base: 0x4000_2800,
            address: 0x4000_2800,
            first_address: 0x4000_2800,
            direction: MmioAccessDirection::Read,
            width: 4,
            first_tick: 1,
            pc: 0x100,
        };
        let mut target = crate::system::Stm32f411System::new(None);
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
                    id: "essiun-stm32f411",
                    variant: &variant,
                    schema_version: super::STM32F411_STATE_SCHEMA_VERSION,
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
        let mut source = crate::system::Stm32f411System::new(None);
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        state.lenient_mmio = Some(LenientMmioState {
            values: [(0x420a_8000, 0x1234_5678)].into(),
            warnings: vec![],
        });
        let variant = Vec::new();
        let bytes = encode_state(
            StateMeta {
                id: "essiun-stm32f411",
                variant: &variant,
                schema_version: super::STM32F411_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &state,
        )
        .unwrap();
        let mut target = crate::system::Stm32f411System::new(None);
        let before = target.save_state().unwrap();
        assert!(matches!(
            target.restore_state(&bytes),
            Err(StateError::InvalidState(_))
        ));
        assert_eq!(target.save_state().unwrap(), before);
    }
}
