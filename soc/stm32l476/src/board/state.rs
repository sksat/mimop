use super::{Board, Wiring};
use crate::{state::Stm32l476State, system::Stm32l476System};
use mimop::components::bus_wiring::PinWiring;
use mimop::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};

#[derive(serde::Serialize, serde::Deserialize)]
struct NucleoL476rgState {
    components: Vec<(crate::board::BusComponentSpec, u8)>,
    soc: Stm32l476State,
    upper_drive: GpioDrive,
    host_drive_mask: u64,
    host_adc: [Option<u32>; 16],
    host_drive_level: u64,
    button_pressed: bool,
    next_rx_start: u64,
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
            &NucleoL476rgState {
                soc: self.system.to_state()?,
                components: self.components.clone(),
                host_adc: self.host_adc,
                upper_drive: self.upper_drive,
                host_drive_mask: self.host_drive.drive,
                host_drive_level: self.host_drive.level,
                button_pressed: self.button_pressed,
                next_rx_start: self.next_rx_start,
            },
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, NucleoL476rgState) =
            decode_state(bytes, W::ID, W::SCHEMA_VERSION)?;
        if state.upper_drive.drive & !super::UPPER != 0
            || state.upper_drive.level & !state.upper_drive.drive != 0
        {
            return Err(StateError::InvalidState("Invalid upper GPIO drive".into()));
        }

        if !header.variant.is_empty()
            || !state.soc.lse_present()
            || !matches!(state.soc.hse_hz(), None | Some(crate::board::HSE_HZ))
        {
            return Err(StateError::InvalidState(
                "Nucleo-L476RG board configuration".into(),
            ));
        }
        if state.host_adc.iter().flatten().any(|&mv| mv > 3300) {
            return Err(StateError::InvalidState("Nucleo ADC host input".into()));
        }
        if state.host_drive_mask & !crate::board::PADS != 0
            || state.host_drive_level & !state.host_drive_mask != 0
        {
            return Err(StateError::InvalidState("Nucleo GPIO host input".into()));
        }
        let system = Stm32l476System::from_state(state.soc)?;
        let restored = Self {
            wiring: std::marker::PhantomData,
            components: state.components,
            system,
            host_adc: state.host_adc,
            upper_drive: state.upper_drive,
            host_drive: GpioDrive {
                drive: state.host_drive_mask,
                level: state.host_drive_level,
            },
            button_pressed: state.button_pressed,
            next_rx_start: state.next_rx_start,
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
