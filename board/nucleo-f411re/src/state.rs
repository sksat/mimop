//! Version 1 Nucleo-F411RE board state.
use crate::NucleoF411reSystem;
use essiun_core::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};
use essiun_stm32f411::{state::Stm32f411State, system::Stm32f411System};

const BOARD_ID: &str = "nucleo-f411re";
const SCHEMA_VERSION: u32 = 3;

#[derive(serde::Serialize, serde::Deserialize)]
struct NucleoF411reState {
    soc: Stm32f411State,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 16],
    button_pressed: bool,
    next_rx_start: u64,
}

impl SaveState for NucleoF411reSystem {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            firmware_fingerprint,
            system,
            host_drive,
            host_adc,
            button_pressed,
            next_rx_start,
        } = self;
        encode_state_with(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &[],
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &NucleoF411reState {
                soc: system.to_state()?,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
                button_pressed: *button_pressed,
                next_rx_start: *next_rx_start,
            },
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, NucleoF411reState) =
            decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        if state.host_adc.iter().flatten().any(|mv| *mv > 3300) {
            return Err(StateError::InvalidState("Nucleo ADC host input".into()));
        }
        let system = Stm32f411System::from_state(state.soc)?;
        *self = Self {
            firmware_fingerprint: header.firmware_fingerprint,
            system,
            host_adc: state.host_adc,
            host_drive: GpioDrive {
                drive: state.host_drive_mask,
                level: state.host_drive_level,
            },
            button_pressed: state.button_pressed,
            next_rx_start: state.next_rx_start,
        };
        Ok(())
    }
}

impl NucleoF411reSystem {
    /// Fork the board; host pad edge recording starts disabled in the copy.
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
        assert_eq!(SCHEMA_VERSION, 3);
        let bytes = NucleoF411reSystem::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "7f4c7385ec5096a3518e29e3a97d668b4695baf978d8c87f07f786cc09e032e9",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = NucleoF411reSystem::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = essiun_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        let mut restored = NucleoF411reSystem::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
