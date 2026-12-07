//! Version 1 RP2350 architectural state.

use crate::cpu::rcp::Rcp;
use crate::errata::{ChipVariant, ErrataSet};
use crate::exclusive::GlobalMonitor;
use crate::mpu::Mpu;
use crate::nvic::Nvic;
use crate::scs::Scs;
use crate::system::*;
use crate::{image_def, sysexc::Lockup};
use essiun_core::board::FaultPolicy;
use essiun_core::time::Tick;
use essiun_rp_common::bus::SimpleBus;
use essiun_rp_common::dma::DmaControllerN;
use essiun_rp_common::gpio::GpioState;
use essiun_rp_common::multicore::Core1BootProtocol;

pub const RP2350_STATE_SCHEMA_VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Rp2350StateV1 {
    pub(crate) variant: ChipVariant,
    pub(crate) errata: ErrataSet,
    pub(crate) e19_watchdog_hang: bool,
    pub(crate) core0: CpuCore,
    pub(crate) core1: CpuCore,
    pub(crate) bus: SimpleBus,
    pub(crate) periph: Peripherals,
    pub(crate) dma: DmaControllerN<16>,
    pub(crate) nvic0: Nvic,
    pub(crate) nvic1: Nvic,
    pub(crate) scs0: Scs,
    pub(crate) scs1: Scs,
    pub(crate) mpu0: Mpu,
    pub(crate) mpu1: Mpu,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) lockup: Option<Lockup>,
    pub(crate) core1_running: bool,
    pub(crate) event_register: [bool; 2],
    pub(crate) wfe_sleeping: [bool; 2],
    pub(crate) wfi_sleeping: [bool; 2],
    pub(crate) irq_lines: [u64; 2],
    pub(crate) boot_protocol: Core1BootProtocol,
    pub(crate) boot_target: Option<image_def::BootTarget>,
    pub(crate) rcp: Rcp,
    pub(crate) global_monitor: GlobalMonitor,
    pub(crate) resolved_gpio: GpioState,
    pub(crate) resolved_gpio_hi: GpioState,
    pub(crate) gpio_dirty: bool,
    pub(crate) current_tick: Tick,
    pub(crate) halted: bool,
    pub(crate) halt_reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::state::{SaveState, StateError};

    #[test]
    fn rejects_invalid_geometry() {
        let mut state = Rp2350System::new().to_state();
        state.periph.io_bank0 = essiun_rp_common::io_bank::IoBank0::new(0x4002_8000, 47);
        assert!(matches!(
            Rp2350System::from_state(state),
            Err(StateError::InvalidState(_))
        ));
    }

    #[test]
    fn header_variant_mismatch_is_atomic() {
        let source = Rp2350System::new();
        let other = essiun_rp_common::errata::ChipVariant::new(
            essiun_rp_common::errata::Stepping::Rp2350(
                essiun_rp_common::errata::Rp2350Stepping::A2,
            ),
            essiun_rp_common::errata::Package::Qfn60,
        )
        .unwrap();
        let header_variant = postcard::to_allocvec(&other).unwrap();
        let bytes = essiun_core::state::encode_state(
            essiun_core::state::StateMeta {
                id: "essiun-rp2350",
                variant: &header_variant,
                schema_version: 1,
                firmware_fingerprint: None,
            },
            &source.to_state(),
        )
        .unwrap();
        let mut target = Rp2350System::new();
        let before = target.save_state().unwrap();
        assert!(target.restore_state(&bytes).is_err());
        assert_eq!(target.save_state().unwrap(), before);
    }
}
