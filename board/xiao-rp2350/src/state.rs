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
        if self.system.mmio_policy() == essiun_core::board::MmioPolicy::Lenient {
            return Err(StateError::Unsupported(
                "lenient MMIO state is not saved yet".into(),
            ));
        }
        let Self {
            firmware_fingerprint,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state(
            essiun_core::state::StateMeta {
                id: BOARD_ID,
                variant: &essiun_core::state::variant_bytes(&system.variant())?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &BoardStateV1 {
                soc: system.to_state(),
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, BoardStateV1) = decode_state(bytes, BOARD_ID, SCHEMA_VERSION)?;
        let BoardStateV1 {
            soc,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let system = Rp2350System::from_state(soc)?;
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
        let mut fork = Self::new();
        fork.restore_state(&bytes)?;
        Ok(fork)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use essiun_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 1);
        let bytes = XiaoRp2350System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "2addecfc8c07ed26e7fa382cd6effb056fc52a2615781c35a63b302d7044f7ad",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = XiaoRp2350System::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = essiun_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            essiun_core::state::variant_bytes(&source.system.variant()).unwrap()
        );
        let mut restored = XiaoRp2350System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
    #[test]
    fn exercised_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 1);
        let mut board = XiaoRp2350System::new();
        let base = 0x2000_0100;
        board
            .system
            .bus
            .sram_mut()
            .load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
        if let essiun_rp2350::system::CpuCore::Arm(cpu) = &mut board.system.core0 {
            cpu.reg.set_pc(base);
            cpu.reg.set_sp_main(0x2008_0000);
        }
        board.system.run_until(essiun_core::time::Tick(100));
        let bytes = board.save_state().unwrap();
        let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "77b81506f8f6dcd23580fd991699026e8a8f99bd25925366fa7ab0bb428d757b",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
        );
    }
}
