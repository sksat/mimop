//! Pico2System board state.
use crate::Pico2System;
use essiun_core::board_io::GpioDrive;
use essiun_core::state::{SaveState, StateCodec, StateError, decode_state, encode_state_with};
use essiun_rp2350::state::Rp2350State;
use essiun_rp2350::system::Rp2350System;

const BOARD_ID: &str = "rp-pico2";
const SCHEMA_VERSION: u32 = 3;

#[derive(serde::Serialize, serde::Deserialize)]
struct BoardState {
    soc: Rp2350State,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl SaveState for Pico2System {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        self.system.rom_flash_state_unsupported()?;
        let Self {
            firmware_fingerprint,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state_with(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &essiun_core::state::variant_bytes(&system.variant())?,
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
        let system = Rp2350System::from_state(soc)?;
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
        let mut fork = Self::new();
        fork.restore_state(&bytes)?;
        Ok(fork)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use essiun_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 3);
        let bytes = Pico2System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "60de9c9914083de061e1d6a741f3ca8e0c614d848f267674085516463f82b4a0",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = Pico2System::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = essiun_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            essiun_core::state::variant_bytes(&source.system.variant()).unwrap()
        );
        let mut restored = Pico2System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
