//! Pico2System board state.
use crate::Pico2System;
use essiun_core::board_io::GpioDrive;
use essiun_core::state::{SaveState, StateError, decode_state, encode_state};
use essiun_rp2350::state::Rp2350StateV1;
use essiun_rp2350::system::Rp2350System;

const BOARD_ID: &str = "rp-pico2";
const SCHEMA_VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
struct BoardStateV1 {
    soc: Rp2350StateV1,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl SaveState for Pico2System {
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        if self.system.mmio_policy() == essiun_core::board::MmioPolicy::Lenient {
            return Err(StateError::Unsupported(
                "lenient MMIO state is not saved yet".into(),
            ));
        }
        let Self {
            firmware_fingerprint,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &essiun_core::state::variant_bytes(&system.variant())?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &BoardStateV1 {
                soc: system.to_state(),
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, BoardStateV1) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let BoardStateV1 {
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
        assert_eq!(SCHEMA_VERSION, 1);
        let bytes = Pico2System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "ad0de1da55590bbf75a643100efcbc936b6a04a6c82e341f914019da53f2936f",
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
