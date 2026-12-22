//! XIAO RP2040 board state. Circuit devices have mutable runtime state, so attached circuits are rejected.

use essiun_core::board_io::GpioDrive;
use essiun_core::state::{SaveState, StateCodec, StateError, decode_state, encode_state_with};
use essiun_rp2040::bootrom::BootMode;
use essiun_rp2040::state::Rp2040State;
use essiun_rp2040::system::Rp2040System;

use crate::XiaoRp2040System;

const SCHEMA_VERSION: u32 = 3;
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
        // Button labels describe circuit devices; without a circuit they have no meaning.
        debug_assert!(button_labels.is_empty());
        encode_state_with(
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
mod format_tests {
    use super::*;
    use essiun_core::state::{firmware_fingerprint, state_payload_bytes};
    use essiun_rp2040::bootrom::BootRom;

    #[test]
    fn fork_preserves_rom_flash_boot_mode() {
        let mut image = vec![0; 16 * 1024];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
        let rom = BootRom::new(image).unwrap();
        let source = XiaoRp2040System::with_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();

        let fork = source.fork().unwrap();
        assert_eq!(fork.system.boot_mode(), &BootMode::RomFlash(rom));
        assert_eq!(fork.save_state().unwrap(), source.save_state().unwrap());
    }

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 3);
        let bytes = XiaoRp2040System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "5a4e28ee3bc41f695945a412e18fb812e4a1a5d98ab28fcecbd6ee4aa2b29746",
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
        assert_eq!(SCHEMA_VERSION, 3);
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
            hash, "d468cc16b23c6c1d4295e48dcc4cabd46e00cdd744ec4f4b1c4d7680b4a706b1",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
        );
    }
}
