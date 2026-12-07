//! XIAO RP2040 board state. Circuit devices have mutable runtime state, so attached circuits are rejected.

use essiun_core::board_io::GpioDrive;
use essiun_core::state::{SaveState, StateError, decode_state, encode_state};
use essiun_rp2040::bootrom::BootMode;
use essiun_rp2040::state::Rp2040State;
use essiun_rp2040::system::Rp2040System;

use crate::XiaoRp2040System;

const SCHEMA_VERSION: u32 = 2;
const BOARD_ID: &str = "xiao-rp2040";

#[derive(serde::Serialize, serde::Deserialize)]
struct XiaoRp2040State {
    soc: Rp2040State,
    bootsel_pressed: bool,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl SaveState for XiaoRp2040System {
    fn save_state(&self) -> Result<Vec<u8>, StateError> {
        if self.system.mmio_policy() == essiun_core::board::MmioPolicy::Lenient {
            return Err(StateError::Unsupported(
                "lenient MMIO state is not saved yet".into(),
            ));
        }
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
        // Button labels describe circuit devices; without a circuit they have no meaning.
        debug_assert!(button_labels.is_empty());
        encode_state(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &essiun_core::state::variant_bytes(&system.variant())?,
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
        let mut fork = Self::new();
        fork.restore_state(&bytes)?;
        fork.system = self.system.fork()?;
        Ok(fork)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use essiun_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 2);
        let bytes = XiaoRp2040System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "c08d5fea02e0ad78ff83e6028bc33e37123b39c10034a6dc94915c913bcd365a",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = XiaoRp2040System::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = essiun_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            essiun_core::state::variant_bytes(&source.system.variant()).unwrap()
        );
        let mut restored = XiaoRp2040System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
    #[test]
    fn exercised_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 2);
        let mut board = XiaoRp2040System::new();
        let base = 0x2000_0100;
        board
            .system
            .bus
            .sram_mut()
            .load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
        board.system.core0.cpu.pc = base;
        board.system.run_until(essiun_core::time::Tick(100));
        let bytes = board.save_state().unwrap();
        let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "1ae437e343fd92a8f629a0c48534dcc7944c8cadb1fd87ffd981e0f71a2a4d1e",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
        );
    }
}
