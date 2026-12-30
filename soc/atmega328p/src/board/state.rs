//! Version 2 Arduino UNO board state.
#[cfg(test)]
use super::ArduinoUnoSystem;
use super::{Board, Wiring};
use crate::{state::Atmega328pState, system::Atmega328pSystem};
use mimop_core::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};

#[cfg(test)]
const SCHEMA_VERSION: u32 = 2;

#[derive(serde::Serialize, serde::Deserialize)]
struct ArduinoUnoState {
    soc: Atmega328pState,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 6],
}

impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            wiring: _,
            firmware_fingerprint,
            mmio_policy: _,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state_with(
            mimop_core::state::StateMeta {
                id: W::ID,
                variant: &[],
                schema_version: W::SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &ArduinoUnoState {
                soc: system.to_state()?,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, ArduinoUnoState) = decode_state(bytes, W::ID, W::SCHEMA_VERSION)?;
        let system = Atmega328pSystem::from_state(state.soc)?;
        *self = Self {
            wiring: std::marker::PhantomData,
            firmware_fingerprint: header.firmware_fingerprint,
            mmio_policy: self.mmio_policy,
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

impl<W: Wiring> Board<W> {
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut fork = Self::new();
        fork.mmio_policy = self.mmio_policy;
        fork.restore_state(&self.save_state()?)?;
        Ok(fork)
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use mimop_core::board::{BoardSystem, MmioPolicy};

    #[test]
    fn policy_is_host_setting_outside_state_payload() {
        let strict = ArduinoUnoSystem::new();
        let mut lenient = ArduinoUnoSystem::new();
        lenient.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert_eq!(strict.save_state().unwrap(), lenient.save_state().unwrap());
        let bytes = strict.save_state().unwrap();
        lenient.restore_state(&bytes).unwrap();
        assert_eq!(lenient.mmio_policy(), Some(MmioPolicy::Lenient));
        assert_eq!(
            lenient.fork().unwrap().mmio_policy(),
            Some(MmioPolicy::Lenient)
        );
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use mimop_core::state::{firmware_fingerprint, state_payload_bytes};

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
            hash, "37bd38e9a3f280288c159e7874c23d7125f3a96b1d84d2fe49d76c42452be89e",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = ArduinoUnoSystem::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = mimop_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        let mut restored = ArduinoUnoSystem::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
