#[cfg(test)]
mod format_tests {
    use super::*;
    use mimop_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn rom_flash_fork_preserves_selected_stepping() {
        use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
        use mimop_rp2350::bootrom::{BootMode, BootRom, ROM_SIZE};
        use mimop_rp2350::errata::{ChipVariant, ErrataConfig};
        let variant =
            ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn60).unwrap();
        let mut board = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
        let mut image = vec![0; ROM_SIZE];
        image[..4].copy_from_slice(&0xf000_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0xa1u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x02\x02");
        board
            .system
            .set_boot_mode(BootMode::RomFlash(BootRom::new(image).unwrap()))
            .unwrap();
        assert_eq!(
            board.fork().unwrap().save_state().unwrap(),
            board.save_state().unwrap()
        );
    }

    #[test]
    fn usb_cable_survives_fork() {
        use mimop_core::board_io::BoardInput;
        let mut board = Pico2System::new();
        assert!(!board.usb().unwrap().cable_plugged());
        board.usb().unwrap().set_cable(true);
        assert!(board.fork().unwrap().usb().unwrap().cable_plugged());
    }

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 16);
        let bytes = Pico2System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "62c7bd3f9bfd0c93b870d95c21607dd808a15b6cdac9ce82b342fb2d6e0f5ee4",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = Pico2System::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = mimop_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            mimop_core::state::variant_bytes(&source.system.variant()).unwrap()
        );
        let mut restored = Pico2System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
}
