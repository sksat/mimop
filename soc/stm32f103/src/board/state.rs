//! Blue Pill board state.
#[cfg(test)]
use super::BluePillSystem;
use super::{Board, Wiring};
use crate::board::PinWiring;
use crate::{state::Stm32f103State, system::Stm32f103System};
use mimop_core::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};

#[cfg(test)]
const SCHEMA_VERSION: u32 = 14;

#[derive(serde::Serialize, serde::Deserialize)]
struct BluePillState {
    components: Vec<(crate::board::BusComponentSpec, u8)>,
    soc: Stm32f103State,
    host_adc: [Option<u32>; 10],
    host_drive_mask: u64,
    host_drive_level: u64,
    next_rx_start: [u64; 3],
}

impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            wiring: _,
            components,
            firmware_fingerprint,
            system,
            host_adc,
            host_drive,
            next_rx_start,
        } = self;
        encode_state_with(
            mimop_core::state::StateMeta {
                id: W::ID,
                variant: &[],
                schema_version: W::SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &BluePillState {
                components: components.clone(),
                soc: system.to_state()?,
                host_adc: *host_adc,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                next_rx_start: *next_rx_start,
            },
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, BluePillState) = decode_state(bytes, W::ID, W::SCHEMA_VERSION)?;
        if state.host_drive_mask & !crate::board::BONDED != 0
            || state.host_drive_level & !state.host_drive_mask != 0
        {
            return Err(StateError::InvalidState("Blue Pill GPIO drive".into()));
        }
        if state.host_adc.iter().flatten().any(|&mv| mv > 3300) {
            return Err(StateError::InvalidState("Blue Pill ADC host input".into()));
        }
        let system = Stm32f103System::from_state(state.soc)?;
        let restored = Self {
            wiring: std::marker::PhantomData,
            components: state.components,
            firmware_fingerprint: header.firmware_fingerprint,
            system,
            host_adc: state.host_adc,
            host_drive: GpioDrive {
                drive: state.host_drive_mask,
                level: state.host_drive_level,
            },
            next_rx_start: state.next_rx_start,
        };
        restored
            .validate_wired()
            .map_err(StateError::InvalidState)?;
        *self = restored;
        Ok(())
    }
}

impl<W: Wiring> Board<W> {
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
    use mimop_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 14);
        let bytes = BluePillSystem::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "2c9861c14ec0296dd837c4df2a99328494146799cad4cc61ca1cfcc8aeb7d97a",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = BluePillSystem::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = mimop_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        let mut restored = BluePillSystem::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
