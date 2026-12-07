//! XiaoRp2350System board state.
use crate::XiaoRp2350System;
use essiun_core::board_io::GpioDrive;
use essiun_core::state::{SaveState, StateError, decode_state, encode_state};
use essiun_rp2350::state::Rp2350StateV1;
use essiun_rp2350::system::Rp2350System;

const BOARD_ID: &str = "xiao-rp2350";
const SCHEMA_VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
struct BoardStateV1 {
    soc: Rp2350StateV1,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 3],
}

impl SaveState for XiaoRp2350System {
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
            &BoardStateV1 {
                soc: system.to_state(),
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (_, state): (_, BoardStateV1) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let BoardStateV1 {
            soc,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let system = Rp2350System::from_state(soc)?;
        *self = Self {
            system,
            host_drive: GpioDrive {
                drive: host_drive_mask,
                level: host_drive_level,
            },
            host_adc,
        };
        Ok(())
    }
}

impl XiaoRp2350System {
    pub fn fork(&self) -> Result<Self, StateError> {
        let bytes = self.save_state()?;
        let mut fork = Self::new();
        fork.restore_state(&bytes)?;
        Ok(fork)
    }
}
