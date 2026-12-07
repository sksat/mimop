//! Version 1 RP2040 architectural state.

use essiun_core::board::{FaultPolicy, LockupReport};
use essiun_core::time::Tick;
use essiun_rp_common::errata::{ChipVariant, ErrataSet};

use crate::bus::ArbitratedBus;
use crate::core::Core;
use crate::core_debug::{CoreDebugRegs, Rp2040FpbUnit};
use crate::dma::DmaController;
use crate::sio::GpioState;
use crate::system::{BootParams, Peripherals, RomSend, StepEffects};

/// Version of the RP2040 payload schema.
pub const RP2040_STATE_SCHEMA_VERSION: u32 = 1;

/// Architectural fields retained across an RP2040 restore.
/// Debugger clients must reapply host software breakpoints. Debug halt is
/// kept: the watchdog's PAUSE_DBG and the cores' run state already reflect it,
/// so dropping it alone would leave a restored system internally inconsistent.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Rp2040StateV1 {
    pub(crate) core0: Core,
    pub(crate) core1: Core,
    pub(crate) bus: ArbitratedBus,
    pub(crate) periph: Peripherals,
    pub(crate) dma: DmaController,
    pub(crate) current_tick: Tick,
    pub(crate) resolved_gpio: GpioState,
    pub(crate) external_gpio_input: u32,
    pub(crate) board_gpio_input: u32,
    pub(crate) circuit_gpio_input: u32,
    pub(crate) effects: StepEffects,
    pub(crate) halted: bool,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) lockup_report: Option<LockupReport>,
    pub(crate) halt_reason: Option<String>,
    pub(crate) boot_protocol: essiun_rp_common::multicore::Core1BootProtocol,
    pub(crate) rom_send: Option<RomSend>,
    pub(crate) pending_exception_entry: [bool; 2],
    pub(crate) debug_halted: [bool; 2],
    pub(crate) core_debug: [CoreDebugRegs; 2],
    pub(crate) fpb: Rp2040FpbUnit,
    pub(crate) boot_params: Option<BootParams>,
    pub(crate) errata: ErrataSet,
    pub(crate) variant: ChipVariant,
}

#[cfg(test)]
mod tests {
    use essiun_core::state::SaveState;
    use essiun_core::state::StateError;

    #[test]
    fn rejects_wrong_io_bank_geometry() {
        let mut state = crate::system::Rp2040System::new().to_state();
        state.periph.io_bank0 = essiun_rp_common::io_bank::IoBank0::new(0x4001_4000, 29);
        assert!(matches!(
            crate::system::Rp2040System::from_state(state),
            Err(StateError::InvalidState(_))
        ));
    }

    #[test]
    fn joined_pio_fifo_round_trips() {
        let mut system = crate::system::Rp2040System::new();
        system.periph.pio0.fifo[0].set_join(true, false);
        let bytes = system.save_state().unwrap();
        let mut restored = crate::system::Rp2040System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.save_state().unwrap(), bytes);
    }
}
