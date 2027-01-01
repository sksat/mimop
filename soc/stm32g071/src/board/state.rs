use super::{Board, Wiring};
use crate::{state::Stm32g071State, system::Stm32g071System};
use mimop::components::bus_wiring::PinWiring;
use mimop::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};

#[derive(serde::Serialize, serde::Deserialize)]
struct NucleoG071rbState {
    components: Vec<(crate::board::BusComponentSpec, u8)>,
    soc: Stm32g071State,
    upper_drive: GpioDrive,
    host_drive_mask: u64,
    host_drive_level: u64,
    button_pressed: bool,
    next_rx_start: u64,
    host_adc: [Option<u32>; 19],
}

impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        encode_state_with(
            mimop::state::StateMeta {
                id: W::ID,
                variant: &[],
                schema_version: W::SCHEMA_VERSION,
                firmware_fingerprint: self.firmware_fingerprint,
            },
            &NucleoG071rbState {
                soc: self.system.to_state()?,
                components: self.components.clone(),
                upper_drive: self.upper_drive,
                host_drive_mask: self.host_drive.drive,
                host_drive_level: self.host_drive.level,
                button_pressed: self.button_pressed,
                next_rx_start: self.next_rx_start,
                host_adc: self.host_adc,
            },
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, NucleoG071rbState) =
            decode_state(bytes, W::ID, W::SCHEMA_VERSION)?;
        if state.upper_drive.drive & !super::UPPER != 0
            || state.upper_drive.level & !state.upper_drive.drive != 0
        {
            return Err(StateError::InvalidState("Invalid upper GPIO drive".into()));
        }

        if state.host_adc.iter().flatten().any(|&mv| mv > 3300) {
            return Err(StateError::InvalidState("Nucleo ADC host input".into()));
        }
        let system = Stm32g071System::from_state(state.soc)?;
        let restored = Self {
            wiring: std::marker::PhantomData,
            components: state.components,
            system,
            upper_drive: state.upper_drive,
            host_drive: GpioDrive {
                drive: state.host_drive_mask,
                level: state.host_drive_level,
            },
            button_pressed: state.button_pressed,
            next_rx_start: state.next_rx_start,
            host_adc: state.host_adc,
            firmware_fingerprint: header.firmware_fingerprint,
        };
        restored
            .validate_wired()
            .map_err(StateError::InvalidState)?;
        *self = restored;
        Ok(())
    }
}

impl<W: Wiring> Board<W> {
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut copy = Self::new();
        copy.restore_state(&self.save_state()?)?;
        Ok(copy)
    }
}
