//! Version 1 Arduino UNO board state.
use crate::ArduinoUnoSystem;
use essiun_atmega328p::{state::Atmega328pStateV1, system::Atmega328pSystem};
use essiun_core::{
    board_io::GpioDrive,
    state::{SaveState, StateError, decode_state, encode_state},
};

const BOARD_ID: &str = "arduino-uno";
const SCHEMA_VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
struct ArduinoUnoStateV1 {
    soc: Atmega328pStateV1,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 6],
}

impl SaveState for ArduinoUnoSystem {
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        let Self {
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state(
            BOARD_ID,
            &[],
            SCHEMA_VERSION,
            &ArduinoUnoStateV1 {
                soc: system.to_state()?,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (_, state): (_, ArduinoUnoStateV1) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let system = Atmega328pSystem::from_state(state.soc)?;
        *self = Self {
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
