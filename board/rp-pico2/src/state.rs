//! Pico2System board state.
use crate::Pico2System;
use mimop_core::board_io::GpioDrive;
use mimop_core::state::{SaveState, StateCodec, StateError, decode_state, encode_state_with};
use mimop_rp2350::state::Rp2350State;
use mimop_rp2350::system::Rp2350System;

const BOARD_ID: &str = "rp-pico2";
const SCHEMA_VERSION: u32 = 14;

#[derive(serde::Serialize, serde::Deserialize)]
struct BoardState {
    soc: Rp2350State,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl Pico2System {
    pub fn state_boot_rom_sha256(bytes: &[u8]) -> Result<Option<[u8; 32]>, StateError> {
        let (_, state): (_, BoardState) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        Ok(state.soc.boot_rom_sha256())
    }
}

impl SaveState for Pico2System {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            firmware_fingerprint,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state_with(
            mimop_core::state::StateMeta {
                id: BOARD_ID,
                variant: &mimop_core::state::variant_bytes(&system.variant())?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &BoardState {
                soc: system.to_state()?,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, BoardState) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let BoardState {
            soc,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let rom = match self.system.boot_mode() {
            mimop_rp2350::bootrom::BootMode::RomFlash(rom) => Some(rom),
            mimop_rp2350::bootrom::BootMode::DirectElf => None,
        };
        let system = Rp2350System::from_state_with_rom(soc, rom)?;
        *self = Self {
            firmware_fingerprint: header.firmware_fingerprint,
            system,
            host_drive: GpioDrive {
                drive: host_drive_mask,
                level: host_drive_level,
            },
            host_adc,
        };
        Ok(())
    }
}

impl Pico2System {
    pub fn fork(&self) -> Result<Self, StateError> {
        let bytes = self.save_state()?;
        let mut fork = Self::with_errata(self.system.errata_config())
            .map_err(|e| StateError::InvalidState(e.to_string()))?;
        if let mimop_rp2350::bootrom::BootMode::RomFlash(rom) = self.system.boot_mode() {
            fork.system
                .set_boot_mode(mimop_rp2350::bootrom::BootMode::RomFlash(rom.clone()))
                .map_err(StateError::InvalidState)?;
        }
        fork.restore_state(&bytes)?;
        Ok(fork)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use mimop_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn rom_flash_fork_preserves_selected_stepping() {
        use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
        use mimop_rp2350::bootrom::{BootMode, BootRom, ROM_SIZE};
        use mimop_rp2350::errata::{ChipVariant, ErrataConfig};
        let variant =
            ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn60).unwrap();
        let mut board = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
        let mut image = vec![0; ROM_SIZE];
        image[..4].copy_from_slice(&0xf000_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0xa1u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x02\x02");
        board
            .system
            .set_boot_mode(BootMode::RomFlash(BootRom::new(image).unwrap()))
            .unwrap();
        assert_eq!(
            board.fork().unwrap().save_state().unwrap(),
            board.save_state().unwrap()
        );
    }

    #[test]
    fn usb_cable_survives_fork() {
        use mimop_core::board_io::BoardInput;
        let mut board = Pico2System::new();
        assert!(!board.usb().unwrap().cable_plugged());
        board.usb().unwrap().set_cable(true);
        assert!(board.fork().unwrap().usb().unwrap().cable_plugged());
    }

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 14);
        let bytes = Pico2System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "6bff5ad091a9286702e0171bb31e7625abca2b96bfdce8f1c85b63ffed917d63",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = Pico2System::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = mimop_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            mimop_core::state::variant_bytes(&source.system.variant()).unwrap()
        );
        let mut restored = Pico2System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
