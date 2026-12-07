//! RP2040 architectural state; the payload schema version is tracked separately.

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
pub const RP2040_STATE_SCHEMA_VERSION: u32 = 2;

/// Architectural fields retained across an RP2040 restore.
/// Debugger clients must reapply host software breakpoints. Debug halt is
/// kept: the watchdog's PAUSE_DBG and the cores' run state already reflect it,
/// so dropping it alone would leave a restored system internally inconsistent.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Rp2040State {
    // The ROM image lives in `bus`; reconstruct BootRom from it on restore.
    pub(crate) rom_flash_boot: bool,
    pub(crate) image_loaded: bool,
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

    #[test]
    fn rom_flash_round_trip_and_continuation() {
        use crate::bootrom::{BootMode, BootRom, ROM_SIZE};
        let mut image = vec![0; ROM_SIZE];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
        image[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
        let mut original = crate::system::Rp2040System::new();
        original
            .set_boot_mode(BootMode::RomFlash(BootRom::new(image).unwrap()))
            .unwrap();
        original.set_bootsel(true);
        original
            .load_flash_bytes(0x1000_0100, &[0x12, 0x34])
            .unwrap();
        original.run_until(essiun_core::time::Tick(100));
        assert!(!original.is_halted());
        let bytes = original.save_state().unwrap();
        let mut restored = crate::system::Rp2040System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.save_state().unwrap(), bytes);
        assert!(matches!(restored.boot_mode(), BootMode::RomFlash(_)));
        assert!(restored.set_boot_mode(BootMode::DirectElf).is_err());
        original.run_until(essiun_core::time::Tick(200));
        restored.run_until(essiun_core::time::Tick(200));
        assert_eq!(
            restored.save_state().unwrap(),
            original.save_state().unwrap()
        );
    }

    #[test]
    fn rejects_inconsistent_rom_flash_state() {
        use crate::bootrom::{BootMode, BootRom, ROM_SIZE};
        let mut image = vec![0; ROM_SIZE];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
        let mut system = crate::system::Rp2040System::new();
        system
            .set_boot_mode(BootMode::RomFlash(BootRom::new(image).unwrap()))
            .unwrap();
        let mut state = system.to_state();
        state.periph.rom_flash = false;
        assert!(matches!(
            crate::system::Rp2040System::from_state(state),
            Err(StateError::InvalidState(_))
        ));
        let mut state = system.to_state();
        state.bus.rom_mut().load(0x10, &[0]);
        assert!(matches!(
            crate::system::Rp2040System::from_state(state),
            Err(StateError::InvalidState(_))
        ));
    }
}
