//! Version 1 Arduino UNO board state.
use crate::ArduinoUnoSystem;
use essiun_atmega328p::{state::Atmega328pStateV1, system::Atmega328pSystem};
use essiun_core::{
    board_io::GpioDrive,
    state::{SaveState, StateError, decode_state, encode_state},
};

const BOARD_ID: &str = "arduino-uno";
const SCHEMA_VERSION: u32 = 2;

#[derive(serde::Serialize, serde::Deserialize)]
struct ArduinoUnoStateV1 {
    soc: Atmega328pStateV1,
    mmio_policy: essiun_core::board::MmioPolicy,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 6],
}

impl SaveState for ArduinoUnoSystem {
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        let Self {
            firmware_fingerprint,
            mmio_policy,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &[],
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &ArduinoUnoStateV1 {
                soc: system.to_state()?,
                mmio_policy: *mmio_policy,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, ArduinoUnoStateV1) =
            decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let system = Atmega328pSystem::from_state(state.soc)?;
        *self = Self {
            firmware_fingerprint: header.firmware_fingerprint,
            mmio_policy: state.mmio_policy,
            system,
            host_drive: GpioDrive {
                drive: state.host_drive_mask,
                level: state.host_drive_level,
            },
            host_adc: state.host_adc,
        };
        Ok(())
    }
}

impl ArduinoUnoSystem {
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut fork = Self::new();
        fork.restore_state(&self.save_state()?)?;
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
        let bytes = ArduinoUnoSystem::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "1e7c2b5de54f2630212a33549fb7c7dca4af25f0a9231ee4e0b701b92af45d92",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = ArduinoUnoSystem::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = essiun_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        let mut restored = ArduinoUnoSystem::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use essiun_core::board::{BoardSystem, MmioPolicy};

    #[test]
    fn board_policy_round_trips() {
        let mut source = ArduinoUnoSystem::new();
        source.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        let bytes = source.save_state().unwrap();
        let mut restored = ArduinoUnoSystem::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.mmio_policy(), Some(MmioPolicy::Lenient));
        assert_eq!(restored.save_state().unwrap(), bytes);
    }
}
