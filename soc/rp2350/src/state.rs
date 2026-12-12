//! RP2350 architectural state; the payload schema version is tracked separately.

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

pub const RP2350_STATE_SCHEMA_VERSION: u32 = 2;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Rp2350State {
    pub(crate) boot_rom_sha256: Option<[u8; 32]>,
    pub(crate) image_loaded: bool,
    pub(crate) variant: ChipVariant,
    pub(crate) errata: ErrataSet,
    pub(crate) e19_watchdog_hang: bool,
    pub(crate) core0: CpuCore,
    pub(crate) core1: CpuCore,
    pub(crate) lenient_mmio: Option<essiun_core::lenient_mmio::LenientMmioState>,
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

impl Rp2350State {
    pub fn boot_rom_sha256(&self) -> Option<[u8; 32]> {
        self.boot_rom_sha256
    }
}

impl crate::system::Rp2350System {
    pub fn state_boot_rom_sha256(
        bytes: &[u8],
    ) -> Result<Option<[u8; 32]>, essiun_core::state::StateError> {
        let (_, state) = essiun_core::state::decode_state::<crate::state::Rp2350State>(
            bytes,
            "essiun-rp2350",
            RP2350_STATE_SCHEMA_VERSION,
        )?;
        Ok(state.boot_rom_sha256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::state::{SaveState, StateError};

    #[test]
    fn state_boot_requirement_peek() {
        use crate::bootrom::BootMode;
        let mut system = crate::system::Rp2350System::new();
        let direct = system.save_state().unwrap();
        assert_eq!(
            crate::system::Rp2350System::state_boot_rom_sha256(&direct).unwrap(),
            None
        );
        let rom = {
            let mut bytes = vec![0; crate::bootrom::ROM_SIZE];
            bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
            bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
            crate::bootrom::BootRom::new(bytes).unwrap()
        };
        system
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        let flash = system.save_state().unwrap();
        assert_eq!(
            crate::system::Rp2350System::state_boot_rom_sha256(&flash).unwrap(),
            Some(rom.sha256())
        );
    }

    #[test]
    fn restored_pending_enabled_irq_is_detected() {
        let mut original = Rp2350System::new();
        original.nvic0.set_pending(25);
        original.nvic0.write_reg(0x100, 1 << 25);
        let saved = original.save_state().unwrap();
        let mut restored = Rp2350System::new();
        restored.restore_state(&saved).unwrap();
        assert!(restored.nvic0.any_pending_enabled());
        assert_eq!(restored.save_state().unwrap(), saved);
    }

    #[test]
    fn rom_flash_requires_matching_rom_and_continues() {
        use crate::bootrom::{BootMode, BootRom, ROM_SIZE};
        let mut bytes = vec![0; ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
        bytes[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
        let rom = BootRom::new(&bytes).unwrap();
        let mut original = Rp2350System::new();
        original
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
        original.run_until(Tick(20));
        assert_eq!(original.to_state().unwrap().bus.rom().size(), 0);
        let saved = original.save_state().unwrap();
        assert!(saved.len() < 100_000 + original.bus.xip().size());
        let mut missing = Rp2350System::new();
        assert!(
            missing
                .restore_state(&saved)
                .unwrap_err()
                .to_string()
                .contains("must be supplied")
        );
        bytes[0x200] = 1;
        let mut wrong = Rp2350System::new();
        wrong
            .set_boot_mode(BootMode::RomFlash(BootRom::new(bytes).unwrap()))
            .unwrap();
        assert!(
            wrong
                .restore_state(&saved)
                .unwrap_err()
                .to_string()
                .contains("SHA-256 mismatch")
        );
        let mut restored = Rp2350System::new();
        restored.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
        restored.restore_state(&saved).unwrap();
        assert_eq!(restored.save_state().unwrap(), saved);
        original.run_until(Tick(40));
        restored.run_until(Tick(40));
        assert_eq!(
            restored.save_state().unwrap(),
            original.save_state().unwrap()
        );
        assert_eq!(
            original.fork().unwrap().save_state().unwrap(),
            original.save_state().unwrap()
        );
    }

    #[test]
    fn rejects_inconsistent_boot_components() {
        use crate::bootrom::{BootMode, BootRom, ROM_SIZE};
        let mut direct = Rp2350System::new().to_state().unwrap();
        direct.periph.qmi = Some(crate::qmi::Qmi::with_capacity(4 * 1024 * 1024));
        assert!(matches!(
            Rp2350System::from_state(direct),
            Err(StateError::InvalidState(_))
        ));
        let mut direct_sau = Rp2350System::new().to_state().unwrap();
        direct_sau.scs0.sau = Some(crate::security::Sau::default());
        assert!(matches!(
            Rp2350System::from_state(direct_sau),
            Err(StateError::InvalidState(_))
        ));

        let mut bytes = vec![0; ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
        let rom = BootRom::new(bytes).unwrap();
        let mut sys = Rp2350System::new();
        sys.set_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
        let mut missing_qmi = sys.to_state().unwrap();
        missing_qmi.periph.qmi = None;
        assert!(matches!(
            Rp2350System::from_state_with_rom(missing_qmi, Some(&rom)),
            Err(StateError::InvalidState(_))
        ));
        let mut wrong_flash = sys.to_state().unwrap();
        wrong_flash.periph.qmi.as_mut().unwrap().flash.capacity -= 1;
        assert!(matches!(
            Rp2350System::from_state_with_rom(wrong_flash, Some(&rom)),
            Err(StateError::InvalidState(_))
        ));
    }

    #[test]
    fn rejects_invalid_geometry() {
        let mut state = Rp2350System::new().to_state().unwrap();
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
            &source.to_state().unwrap(),
        )
        .unwrap();
        let mut target = Rp2350System::new();
        let before = target.save_state().unwrap();
        assert!(target.restore_state(&bytes).is_err());
        assert_eq!(target.save_state().unwrap(), before);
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
        let mut source = crate::system::Rp2350System::new();
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        let valid = LenientMmioWarningState {
            block_name: "TBMAN".into(),
            block_base: 0x4016_0000,
            address: 0x4016_0000,
            first_address: 0x4016_0000,
            direction: MmioAccessDirection::Read,
            width: 4,
            first_tick: 1,
            pc: 0x100,
        };
        let mut target = crate::system::Rp2350System::new();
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
            let variant = postcard::to_allocvec(&state.variant).unwrap();
            let bytes = encode_state(
                StateMeta {
                    id: "essiun-rp2350",
                    variant: &variant,
                    schema_version: super::RP2350_STATE_SCHEMA_VERSION,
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
        let mut source = crate::system::Rp2350System::new();
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        state.lenient_mmio = Some(LenientMmioState {
            values: [(0x4016_2000, 0x1234_5678)].into(),
            warnings: vec![],
        });
        let variant = postcard::to_allocvec(&state.variant).unwrap();
        let bytes = encode_state(
            StateMeta {
                id: "essiun-rp2350",
                variant: &variant,
                schema_version: super::RP2350_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &state,
        )
        .unwrap();
        let mut target = crate::system::Rp2350System::new();
        let before = target.save_state().unwrap();
        assert!(matches!(
            target.restore_state(&bytes),
            Err(StateError::InvalidState(_))
        ));
        assert_eq!(target.save_state().unwrap(), before);
    }
}
