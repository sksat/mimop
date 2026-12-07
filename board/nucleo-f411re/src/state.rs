//! Version 1 Nucleo-F411RE board state.
use crate::NucleoF411reSystem;
use essiun_core::{
    board_io::GpioDrive,
    state::{SaveState, StateError, decode_state, encode_state},
};
use essiun_stm32f411::{state::Stm32f411StateV1, system::Stm32f411System};

const BOARD_ID: &str = "nucleo-f411re";
const SCHEMA_VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
struct NucleoF411reStateV1 {
    soc: Stm32f411StateV1,
    host_drive_mask: u64,
    host_drive_level: u64,
    button_pressed: bool,
    next_rx_start: u64,
}

impl SaveState for NucleoF411reSystem {
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        let Self {
            system,
            host_drive,
            button_pressed,
            next_rx_start,
        } = self;
        encode_state(
            BOARD_ID,
            &[],
            SCHEMA_VERSION,
            &NucleoF411reStateV1 {
                soc: system.to_state()?,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                button_pressed: *button_pressed,
                next_rx_start: *next_rx_start,
            },
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (_, state): (_, NucleoF411reStateV1) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let system = Stm32f411System::from_state(state.soc)?;
        *self = Self {
            system,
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
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut fork = Self::new();
        fork.restore_state(&self.save_state()?)?;
        Ok(fork)
    }
}
