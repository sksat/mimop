//! Version 10 Arduino UNO board state.
#[cfg(test)]
use super::ArduinoUno;
use super::{Board, Wiring};
use crate::{state::Atmega328pState, system::Atmega328pSystem};
use mimop::{
    board_io::GpioDrive,
    components::bus_wiring::PinWiring,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};

#[cfg(test)]
const SCHEMA_VERSION: u32 = 10;

#[derive(serde::Serialize, serde::Deserialize)]
struct ArduinoUnoState {
    soc: Atmega328pState,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 10],
}

impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            wiring: _,
            config: _,
            firmware_fingerprint,
            mmio_policy: _,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state_with(
            mimop::state::StateMeta {
                id: mimop::board::Board::state_id(self),
                variant: &system.silicon.header()?,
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
        let (header, state): (_, ArduinoUnoState) = decode_state(
            bytes,
            mimop::board::Board::state_id(self),
            W::SCHEMA_VERSION,
        )?;
        let system = Atmega328pSystem::from_state(state.soc)?;
        if header.variant != system.silicon.header()? {
            return Err(StateError::InvalidState("variant header mismatch".into()));
        }
        *self = Self {
            wiring: std::marker::PhantomData,
            config: self.config.clone(),
            firmware_fingerprint: header.firmware_fingerprint,
            mmio_policy: self.mmio_policy,
            system,
            host_drive: GpioDrive {
                drive: state.host_drive_mask,
                level: state.host_drive_level,
            },
            host_adc: state.host_adc,
        };
        self.validate_wired().map_err(StateError::InvalidState)
    }
}

impl<W: Wiring> Board<W> {
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut fork = Self::new();
        fork.mmio_policy = self.mmio_policy;
        fork.config = self.config.clone();
        fork.restore_state(&self.save_state()?)?;
        Ok(fork)
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use mimop::board::{Board as BoardTrait, MmioPolicy};

    #[test]
    fn policy_is_host_setting_outside_state_payload() {
        let strict = ArduinoUno::new();
        let mut lenient = ArduinoUno::new();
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
    use mimop::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 10);
        let bytes = ArduinoUno::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "d1ecf5d827f03c9a9ae0fac469f2f89a4111be764a2e7967d6385e4c4abef3fb",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = ArduinoUno::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = mimop::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        let mut restored = ArduinoUno::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
