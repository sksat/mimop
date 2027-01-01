//! RP2040 architectural state; the payload schema version is tracked separately.

use mimop::board::{FaultPolicy, LockupReport};
use mimop::time::Tick;
use mimop_rp_common::errata::{ChipVariant, ErrataSet};

use crate::bus::ArbitratedBus;
use crate::core::Core;
use crate::core_debug::{CoreDebugRegs, Rp2040FpbUnit};
use crate::dma::DmaController;
use crate::sio::GpioState;
use crate::system::{BootParams, Peripherals, RomSend, StepEffects};

/// Version of the RP2040 payload schema.
pub const RP2040_STATE_SCHEMA_VERSION: u32 = 29;

/// Architectural fields retained across an RP2040 restore.
/// Debugger clients must reapply host software breakpoints. Debug halt is
/// kept: the watchdog's PAUSE_DBG and the cores' run state already reflect it,
/// so dropping it alone would leave a restored system internally inconsistent.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Rp2040State {
    pub(crate) boot_rom_sha256: Option<[u8; 32]>,
    pub(crate) image_loaded: bool,
    pub(crate) core0: Core,
    pub(crate) core1: Core,
    pub(crate) lenient_mmio: Option<mimop::lenient_mmio::LenientMmioState>,
    pub(crate) bus: ArbitratedBus,
    pub(crate) periph: Peripherals,
    pub(crate) dma: DmaController,
    pub(crate) current_tick: Tick,
    pub(crate) resolved_gpio: GpioState,
    pub(crate) external_gpio_input: crate::system::Drive,
    pub(crate) board_gpio_input: crate::system::Drive,
    pub(crate) circuit_gpio_input: u32,
    pub(crate) effects: StepEffects,
    pub(crate) halted: bool,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) lockup_report: Option<LockupReport>,
    pub(crate) halt_reason: Option<String>,
    pub(crate) boot_protocol: mimop_rp_common::multicore::Core1BootProtocol,
    pub(crate) rom_send: Option<RomSend>,
    pub(crate) pending_exception_entry: [bool; 2],
    pub(crate) debug_halted: [bool; 2],
    pub(crate) core_debug: [CoreDebugRegs; 2],
    pub(crate) fpb: Rp2040FpbUnit,
    pub(crate) boot_params: Option<BootParams>,
    pub(crate) errata: ErrataSet,
    #[serde(deserialize_with = "crate::errata::deserialize_variant")]
    pub(crate) variant: ChipVariant,
}

impl Rp2040State {
    pub fn boot_rom_sha256(&self) -> Option<[u8; 32]> {
        self.boot_rom_sha256
    }
}

impl crate::system::Rp2040System {
    pub fn state_boot_rom_sha256(
        bytes: &[u8],
    ) -> Result<Option<[u8; 32]>, mimop::state::StateError> {
        let (_, state) = mimop::state::decode_state::<crate::state::Rp2040State>(
            bytes,
            "mimop-rp2040",
            RP2040_STATE_SCHEMA_VERSION,
        )?;
        Ok(state.boot_rom_sha256)
    }
}

#[cfg(test)]
mod tests {
    use mimop::board::MmioPolicy;
    use mimop::state::SaveState;
    use mimop::state::StateError;

    #[test]
    fn state_boot_requirement_peek() {
        use crate::bootrom::BootMode;
        let mut system = crate::system::Rp2040System::new();
        let direct = system.save_state().unwrap();
        assert_eq!(
            crate::system::Rp2040System::state_boot_rom_sha256(&direct).unwrap(),
            None
        );
        let rom = synthetic_rom(0);
        system
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        let flash = system.save_state().unwrap();
        assert_eq!(
            crate::system::Rp2040System::state_boot_rom_sha256(&flash).unwrap(),
            Some(rom.sha256())
        );
    }

    #[test]
    fn rejects_wrong_io_bank_geometry() {
        let mut state = crate::system::Rp2040System::new().to_state();
        state.periph.io_bank0 = mimop_rp_common::io_bank::IoBank0::new(0x4001_4000, 29);
        assert!(matches!(
            crate::system::Rp2040System::from_state(state, None),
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
        let rom = BootRom::new(image).unwrap();
        original
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        original.set_bootsel(true);
        original
            .load_flash_bytes(0x1000_0100, &[0x12, 0x34])
            .unwrap();
        original.run_until(mimop::time::Tick(100));
        assert!(!original.is_halted());
        let bytes = original.save_state().unwrap();
        let mut restored = crate::system::Rp2040System::new();
        restored.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.save_state().unwrap(), bytes);
        assert!(matches!(restored.boot_mode(), BootMode::RomFlash(_)));
        assert!(restored.set_boot_mode(BootMode::DirectElf).is_err());
        original.run_until(mimop::time::Tick(200));
        restored.run_until(mimop::time::Tick(200));
        assert_eq!(
            restored.save_state().unwrap(),
            original.save_state().unwrap()
        );
    }

    fn lenient_rom_flash_state() -> (crate::system::Rp2040System, crate::bootrom::BootRom) {
        use crate::bootrom::BootMode;
        let rom = synthetic_rom(0x5a);
        let mut system = crate::system::Rp2040System::new();
        system
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        system.set_mmio_policy(MmioPolicy::Lenient);
        system.run_until(mimop::time::Tick(10));
        system
            .bus
            .sram_mut()
            .load(0x2000_0000, &0x6008u16.to_le_bytes());
        system.core0.cpu.pc = 0x2000_0000;
        system.core0.cpu.r[0] = 0x1234_5678;
        system.core0.cpu.r[1] = 0x4003_0100;
        system.step_one();
        assert!(!system.is_halted());
        assert_eq!(system.lenient_mmio_warnings().len(), 1);
        (system, rom)
    }

    #[test]
    fn rom_flash_lenient_round_trip_and_continuation() {
        use crate::bootrom::BootMode;
        let (mut original, rom) = lenient_rom_flash_state();
        let bytes = original.save_state().unwrap();
        let warnings = original.lenient_mmio_warnings();
        let mut restored = crate::system::Rp2040System::new();
        restored.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
        assert_eq!(restored.mmio_policy(), MmioPolicy::Strict);
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.mmio_policy(), MmioPolicy::Lenient);
        assert_eq!(restored.save_state().unwrap(), bytes);
        assert_eq!(restored.lenient_mmio_warnings(), warnings);
        let mut fork = restored.fork().unwrap();
        assert_eq!(fork.save_state().unwrap(), bytes);
        fork.core0.cpu.r[1] = 0x4003_0104;
        fork.core0.cpu.pc = 0x2000_0000;
        fork.step_one();
        assert_eq!(fork.lenient_mmio_warnings().len(), 2);
        assert_eq!(restored.lenient_mmio_warnings(), warnings);
        assert_eq!(restored.save_state().unwrap(), bytes);
        original.run_until(mimop::time::Tick(100));
        restored.run_until(mimop::time::Tick(100));
        assert_eq!(
            restored.save_state().unwrap(),
            original.save_state().unwrap()
        );
    }

    #[test]
    fn rom_flash_lenient_restore_without_rom_is_atomic() {
        use crate::bootrom::BootMode;
        let (source, rom) = lenient_rom_flash_state();
        let bytes = source.save_state().unwrap();
        let mut target = crate::system::Rp2040System::new();
        target.set_mmio_policy(MmioPolicy::Lenient);
        target
            .bus
            .sram_mut()
            .load(0x2000_0000, &0x6808u16.to_le_bytes());
        target.core0.cpu.pc = 0x2000_0000;
        target.core0.cpu.r[1] = 0x4006_c100;
        target.step_one();
        let before = target.save_state().unwrap();
        let warnings = target.lenient_mmio_warnings();
        assert_eq!(warnings.len(), 1);
        assert!(target.restore_state(&bytes).is_err());
        assert_eq!(target.save_state().unwrap(), before);
        assert_eq!(target.lenient_mmio_warnings(), warnings);
        let mut wrong = crate::system::Rp2040System::new();
        wrong.set_mmio_policy(MmioPolicy::Lenient);
        wrong
            .set_boot_mode(BootMode::RomFlash(synthetic_rom(0xa5)))
            .unwrap();
        let before = wrong.save_state().unwrap();
        assert!(wrong.restore_state(&bytes).is_err());
        assert_eq!(wrong.save_state().unwrap(), before);
        assert_ne!(rom.sha256_hex(), synthetic_rom(0xa5).sha256_hex());
    }

    #[test]
    fn rejects_inconsistent_rom_flash_state() {
        use crate::bootrom::{BootMode, BootRom, ROM_SIZE};
        let mut image = vec![0; ROM_SIZE];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
        let mut system = crate::system::Rp2040System::new();
        let rom = BootRom::new(image).unwrap();
        system
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        let mut state = system.to_state();
        state.periph.rom_flash = false;
        assert!(matches!(
            crate::system::Rp2040System::from_state(state, Some(&rom)),
            Err(StateError::InvalidState(_))
        ));
        let mut state = system.to_state();
        state.periph.sio.gpio_hi_in ^= 1;
        assert!(matches!(
            crate::system::Rp2040System::from_state(state, Some(&rom)),
            Err(StateError::InvalidState(_))
        ));
    }

    fn synthetic_rom(fill: u8) -> crate::bootrom::BootRom {
        use crate::bootrom::{BootRom, ROM_SIZE};
        let mut image = vec![fill; ROM_SIZE];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
        BootRom::new(image).unwrap()
    }

    #[test]
    fn rom_flash_payload_omits_rom_image() {
        use crate::bootrom::BootMode;
        let rom = synthetic_rom(0x5a);
        let mut system = crate::system::Rp2040System::new();
        system
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        let payload = postcard::to_allocvec(&system.to_state()).unwrap();
        assert!(
            !payload
                .windows(64)
                .any(|window| window == &rom.bytes()[128..192])
        );
        let mut direct = crate::system::Rp2040System::new().to_state();
        direct.bus.rom_mut().load(0, rom.bytes());
        assert!(
            payload.len() + crate::bootrom::ROM_SIZE / 2
                < postcard::to_allocvec(&direct).unwrap().len()
        );
    }

    #[test]
    fn rom_flash_restore_requires_matching_rom_and_is_atomic() {
        use crate::bootrom::BootMode;
        let rom = synthetic_rom(0x5a);
        let other = synthetic_rom(0xa5);
        let mut source = crate::system::Rp2040System::new();
        source
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        let state = source.save_state().unwrap();
        let mut target = crate::system::Rp2040System::new();
        let before = target.save_state().unwrap();
        let missing = target.restore_state(&state).unwrap_err().to_string();
        assert!(missing.contains(rom.sha256_hex()) && missing.contains("supplied"));
        assert_eq!(target.save_state().unwrap(), before);
        target
            .set_boot_mode(BootMode::RomFlash(other.clone()))
            .unwrap();
        let before = target.save_state().unwrap();
        let mismatch = target.restore_state(&state).unwrap_err().to_string();
        assert!(mismatch.contains(rom.sha256_hex()) && mismatch.contains(other.sha256_hex()));
        assert_eq!(target.save_state().unwrap(), before);
    }

    #[test]
    fn direct_elf_state_ignores_supplied_rom() {
        use crate::bootrom::BootMode;
        let bytes = crate::system::Rp2040System::new().save_state().unwrap();
        let mut target = crate::system::Rp2040System::new();
        target
            .set_boot_mode(BootMode::RomFlash(synthetic_rom(0x5a)))
            .unwrap();
        target.restore_state(&bytes).unwrap();
        assert!(matches!(target.boot_mode(), BootMode::DirectElf));
        assert_eq!(target.save_state().unwrap(), bytes);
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
        let mut source = crate::system::Rp2040System::new();
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state();
        let valid = LenientMmioWarningState {
            block_name: "TBMAN".into(),
            block_base: 0x4006_c000,
            address: 0x4006_c100,
            first_address: 0x4006_c100,
            direction: MmioAccessDirection::Read,
            width: 4,
            first_tick: 1,
            pc: 0x100,
        };
        let mut target = crate::system::Rp2040System::new();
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
            let variant = postcard::to_allocvec(&(state.variant, state.errata)).unwrap();
            let bytes = encode_state(
                StateMeta {
                    id: "mimop-rp2040",
                    variant: &variant,
                    schema_version: super::RP2040_STATE_SCHEMA_VERSION,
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
        let mut source = crate::system::Rp2040System::new();
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state();
        state.lenient_mmio = Some(LenientMmioState {
            values: [(0x4006_e000, 0x1234_5678)].into(),
            warnings: vec![],
        });
        let variant = postcard::to_allocvec(&(state.variant, state.errata)).unwrap();
        let bytes = encode_state(
            StateMeta {
                id: "mimop-rp2040",
                variant: &variant,
                schema_version: super::RP2040_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &state,
        )
        .unwrap();
        let mut target = crate::system::Rp2040System::new();
        let before = target.save_state().unwrap();
        assert!(matches!(
            target.restore_state(&bytes),
            Err(StateError::InvalidState(_))
        ));
        assert_eq!(target.save_state().unwrap(), before);
    }
}
