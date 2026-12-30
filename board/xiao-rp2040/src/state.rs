//! XIAO RP2040 board state. Circuit components have mutable runtime state, so attached circuits are rejected.

use mimop_core::board_io::GpioDrive;
use mimop_core::state::{SaveState, StateCodec, StateError, decode_state, encode_state_with};
use mimop_rp2040::bootrom::BootMode;
use mimop_rp2040::state::Rp2040State;
use mimop_rp2040::system::Rp2040System;

use crate::XiaoRp2040System;

const SCHEMA_VERSION: u32 = 15;
const BOARD_ID: &str = "xiao-rp2040";

#[derive(serde::Serialize, serde::Deserialize)]
struct XiaoRp2040State {
    soc: Rp2040State,
    bootsel_pressed: bool,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl XiaoRp2040System {
    pub fn state_boot_rom_sha256(bytes: &[u8]) -> Result<Option<[u8; 32]>, StateError> {
        let (_, state): (_, XiaoRp2040State) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        Ok(state.soc.boot_rom_sha256())
    }
}

impl SaveState for XiaoRp2040System {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            firmware_fingerprint,
            system,
            bootsel_pressed,
            circuit,
            host_drive,
            host_adc,
            button_labels,
        } = self;
        if circuit.is_some() {
            return Err(StateError::Unsupported(
                "an external circuit is attached".into(),
            ));
        }
        // Button labels describe circuit components; without a circuit they have no meaning.
        debug_assert!(button_labels.is_empty());
        encode_state_with(
            mimop_core::state::StateMeta {
                id: BOARD_ID,
                variant: &mimop_core::state::variant_bytes(&system.variant())?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &XiaoRp2040State {
                soc: system.to_state(),
                bootsel_pressed: *bootsel_pressed,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        if self.circuit.is_some() {
            return Err(StateError::Unsupported(
                "an external circuit is attached".into(),
            ));
        }
        let (header, state): (_, XiaoRp2040State) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let XiaoRp2040State {
            soc,
            bootsel_pressed,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let boot_rom = match self.system.boot_mode() {
            BootMode::RomFlash(rom) => Some(rom),
            BootMode::DirectElf => None,
        };
        let system = Rp2040System::from_state(soc, boot_rom)?;
        if system.bootsel() != bootsel_pressed {
            return Err(StateError::InvalidState(
                "XIAO RP2040 BOOTSEL input differs from SoC".into(),
            ));
        }
        *self = Self {
            firmware_fingerprint: header.firmware_fingerprint,
            system,
            bootsel_pressed,
            circuit: None,
            host_drive: GpioDrive {
                drive: host_drive_mask,
                level: host_drive_level,
            },
            host_adc,
            button_labels: Vec::new(),
        };
        Ok(())
    }
}

impl XiaoRp2040System {
    /// Make an independent copy, retaining software breakpoints, their next ID,
    /// and the skip-once resume hint. A saved state file excludes these host values.
    pub fn fork(&self) -> Result<Self, StateError> {
        let bytes = self.save_state()?;
        let system = self.system.fork()?;
        let mut fork = Self::new();
        fork.system
            .set_boot_mode(self.system.boot_mode().clone())
            .map_err(StateError::InvalidState)?;
        fork.restore_state(&bytes)?;
        fork.system = system;
        Ok(fork)
    }
}

#[cfg(test)]
include!("state_tests.rs");
