use crate::NucleoG071rbSystem;
use essiun_core::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};
use essiun_peripheral_ip::bus_wiring::PinWiring;
use essiun_stm32g071::{state::Stm32g071State, system::Stm32g071System};

const BOARD_ID: &str = "nucleo-g071rb";
const SCHEMA_VERSION: u32 = 4;

#[derive(serde::Serialize, serde::Deserialize)]
struct NucleoG071rbState {
    devices: Vec<(crate::BusDeviceSpec, u8)>,
    soc: Stm32g071State,
    host_drive_mask: u64,
    host_drive_level: u64,
    button_pressed: bool,
    next_rx_start: u64,
    host_adc: [Option<u32>; 19],
}

impl SaveState for NucleoG071rbSystem {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        encode_state_with(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &[],
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: self.firmware_fingerprint,
            },
            &NucleoG071rbState {
                soc: self.system.to_state()?,
                devices: self.devices.clone(),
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
            decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        if state.host_adc.iter().flatten().any(|&mv| mv > 3300) {
            return Err(StateError::InvalidState("Nucleo ADC host input".into()));
        }
        let system = Stm32g071System::from_state(state.soc)?;
        let restored = Self {
            devices: state.devices,
            system,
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

impl NucleoG071rbSystem {
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut copy = Self::new();
        copy.restore_state(&self.save_state()?)?;
        Ok(copy)
    }
}
