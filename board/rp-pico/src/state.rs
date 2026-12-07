//! Pico board state. Circuit devices have mutable runtime state, so attached circuits are rejected.

use essiun_core::board_io::GpioDrive;
use essiun_core::state::{SaveState, StateError, decode_state, encode_state};
use essiun_rp2040::state::Rp2040StateV1;
use essiun_rp2040::system::Rp2040System;

use crate::PicoSystem;

const SCHEMA_VERSION: u32 = 2;
const BOARD_ID: &str = "rp-pico";

#[derive(serde::Serialize, serde::Deserialize)]
struct PicoStateV1 {
    soc: Rp2040StateV1,
    bootsel_pressed: bool,
    usb_attached: bool,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl SaveState for PicoSystem {
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        let Self {
            firmware_fingerprint,
            system,
            bootsel_pressed,
            usb_attached,
            circuit,
            host_drive,
            host_adc,
            button_labels,
        } = self;
        if circuit.is_some() {
            return Err(StateError::Unsupported(
                "an external circuit is attached".into(),
            ));
        }
        // Button labels describe circuit devices; without a circuit they have no meaning.
        debug_assert!(button_labels.is_empty());
        encode_state(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &essiun_core::state::variant_bytes(&system.variant())?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &PicoStateV1 {
                soc: system.to_state(),
                bootsel_pressed: *bootsel_pressed,
                usb_attached: *usb_attached,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        if self.circuit.is_some() {
            return Err(StateError::Unsupported(
                "an external circuit is attached".into(),
            ));
        }
        let (header, state): (_, PicoStateV1) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let PicoStateV1 {
            soc,
            bootsel_pressed,
            usb_attached,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let system = Rp2040System::from_state(soc)?;
        if system.bootsel() != bootsel_pressed {
            return Err(StateError::InvalidState(
                "Pico BOOTSEL input differs from SoC".into(),
            ));
        }
        *self = Self {
            firmware_fingerprint: header.firmware_fingerprint,
            system,
            bootsel_pressed,
            usb_attached,
            circuit: None,
            host_drive: GpioDrive {
                drive: host_drive_mask,
                level: host_drive_level,
            },
            host_adc,
            button_labels: Vec::new(),
        };
        Ok(())
    }
}

impl PicoSystem {
    /// Make an independent copy, retaining software breakpoints, their next ID,
    /// and the skip-once resume hint. A saved state file excludes these host values.
    pub fn fork(&self) -> Result<Self, StateError> {
        let bytes = self.save_state()?;
        let mut fork = Self::new();
        fork.restore_state(&bytes)?;
        fork.system = self.system.fork();
        Ok(fork)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use essiun_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 2);
        let bytes = PicoSystem::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "14279cd89b70755dde75b522fd5ae550b7203a8e41948d79a18f45046fa9c3f0",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = PicoSystem::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = essiun_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            essiun_core::state::variant_bytes(&source.system.variant()).unwrap()
        );
        let mut restored = PicoSystem::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
