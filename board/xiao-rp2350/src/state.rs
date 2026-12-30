//! XiaoRp2350System board state.
use crate::XiaoRp2350System;
use mimop_core::board_io::GpioDrive;
use mimop_core::state::{SaveState, StateCodec, StateError, decode_state, encode_state_with};
use mimop_rp2350::state::Rp2350State;
use mimop_rp2350::system::Rp2350System;

const BOARD_ID: &str = "xiao-rp2350";
const SCHEMA_VERSION: u32 = 16;

#[derive(serde::Serialize, serde::Deserialize)]
struct BoardState {
    soc: Rp2350State,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 3],
}

impl XiaoRp2350System {
    pub fn state_boot_rom_sha256(bytes: &[u8]) -> Result<Option<[u8; 32]>, StateError> {
        let (_, state): (_, BoardState) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        Ok(state.soc.boot_rom_sha256())
    }
}

impl SaveState for XiaoRp2350System {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            firmware_fingerprint,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state_with(
            mimop_core::state::StateMeta {
                id: BOARD_ID,
                variant: &mimop_core::state::variant_bytes(&system.variant())?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &BoardState {
                soc: system.to_state()?,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, BoardState) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let BoardState {
            soc,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let rom = match self.system.boot_mode() {
            mimop_rp2350::bootrom::BootMode::RomFlash(rom) => Some(rom),
            mimop_rp2350::bootrom::BootMode::DirectElf => None,
        };
        let system = Rp2350System::from_state_with_rom(soc, rom)?;
        *self = Self {
            firmware_fingerprint: header.firmware_fingerprint,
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
        let mut fork = Self::with_errata(self.system.errata_config())
            .map_err(|e| StateError::InvalidState(e.to_string()))?;
        if let mimop_rp2350::bootrom::BootMode::RomFlash(rom) = self.system.boot_mode() {
            fork.system
                .set_boot_mode(mimop_rp2350::bootrom::BootMode::RomFlash(rom.clone()))
                .map_err(StateError::InvalidState)?;
        }
        fork.restore_state(&bytes)?;
        Ok(fork)
    }
}

#[cfg(test)]
include!("state_tests.rs");
