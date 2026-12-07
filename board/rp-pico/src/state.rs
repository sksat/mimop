//! Pico board state. Circuit devices have mutable runtime state, so attached circuits are rejected.

use essiun_core::board_io::GpioDrive;
use essiun_core::state::{SaveState, StateError, decode_state, encode_state};
use essiun_rp2040::state::Rp2040StateV1;
use essiun_rp2040::system::Rp2040System;

use crate::PicoSystem;

const SCHEMA_VERSION: u32 = 1;
const BOARD_ID: &str = "rp-pico";

#[derive(serde::Serialize, serde::Deserialize)]
struct PicoStateV1 {
    soc: Rp2040StateV1,
    bootsel_pressed: bool,
    usb_attached: bool,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl SaveState for PicoSystem {
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        let Self {
            system,
            bootsel_pressed,
            usb_attached,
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
        // Button labels describe circuit devices; without a circuit they have no meaning.
        debug_assert!(button_labels.is_empty());
        encode_state(
            BOARD_ID,
            &[],
            SCHEMA_VERSION,
            &PicoStateV1 {
                soc: system.to_state(),
                bootsel_pressed: *bootsel_pressed,
                usb_attached: *usb_attached,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        if self.circuit.is_some() {
            return Err(StateError::Unsupported(
                "an external circuit is attached".into(),
            ));
        }
        let (_, state): (_, PicoStateV1) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let PicoStateV1 {
            soc,
            bootsel_pressed,
            usb_attached,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let system = Rp2040System::from_state(soc)?;
        *self = Self {
            system,
            bootsel_pressed,
            usb_attached,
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

impl PicoSystem {
    /// Make an independent copy of the complete board state.
    pub fn fork(&self) -> Result<Self, StateError> {
        let bytes = self.save_state()?;
        let mut fork = Self::new();
        fork.restore_state(&bytes)?;
        Ok(fork)
    }
}
