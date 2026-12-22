use crate::NucleoH743zi2System;
use crate::PinWiring;
use essiun_core::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};
use essiun_stm32h743::{state::Stm32h743State, system::Stm32h743System};

const BOARD_ID: &str = "nucleo-h743zi2";
const SCHEMA_VERSION: u32 = 10;

#[derive(serde::Serialize, serde::Deserialize)]
struct NucleoH743zi2State {
    devices: Vec<(crate::BusDeviceSpec, u8)>,
    soc: Stm32h743State,
    host_drive_mask: u64,
    host_drive_level: u64,
    button_pressed: bool,
    next_rx_start: u64,
}

impl SaveState for NucleoH743zi2System {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        encode_state_with(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &[],
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: self.firmware_fingerprint,
            },
            &NucleoH743zi2State {
                devices: self.devices.clone(),
                soc: self.system.to_state()?,
                host_drive_mask: self.host_drive.drive,
                host_drive_level: self.host_drive.level,
                button_pressed: self.button_pressed,
                next_rx_start: self.next_rx_start,
            },
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, NucleoH743zi2State) =
            decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        if !matches!(state.soc.hse_hz(), None | Some(crate::HSE_HZ)) {
            return Err(StateError::InvalidState("Nucleo HSE frequency".into()));
        }
        let system = Stm32h743System::from_state(state.soc)?;
        if system.bus().ethernet_pads() != Some(crate::RMII) {
            return Err(StateError::InvalidState("Nucleo RMII wiring".into()));
        }
        let restored = Self {
            devices: state.devices,
            system,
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

impl NucleoH743zi2System {
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut copy = Self::new();
        copy.restore_state(&self.save_state()?)?;
        Ok(copy)
    }
}
