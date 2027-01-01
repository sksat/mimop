#[cfg(test)]
mod format_tests {
    use super::*;
    use mimop::state::{firmware_fingerprint, state_payload_bytes};
    use mimop_rp2040::bootrom::BootRom;

    #[test]
    fn fork_preserves_rom_flash_boot_mode() {
        let mut image = vec![0; 16 * 1024];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
        let rom = BootRom::new(image).unwrap();
        let source = XiaoRp2040::with_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();

        let fork = source.fork().unwrap();
        assert_eq!(fork.soc().boot_mode(), &BootMode::RomFlash(rom));
        assert_eq!(fork.save_state().unwrap(), source.save_state().unwrap());
    }

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 26);
        let bytes = XiaoRp2040::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "23059ed224a396e0321fc1324800a42f670506710973eef66d515fc9cb95a38a",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = XiaoRp2040::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = mimop::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            mimop::state::variant_bytes(&(source.soc().variant(),source.soc().errata())).unwrap()
        );
        let mut restored = XiaoRp2040::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
    #[test]
    fn exercised_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 26);
        let mut board = XiaoRp2040::new();
        let base = 0x2000_0100;
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
        board.soc_mut().core0.cpu.pc = base;
        board.soc_mut().run_until(mimop::time::Tick(100));
        let bytes = board.save_state().unwrap();
        let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "ffa4ce456af7d2d11053efe74ae995f9ae02f169cdcf2ebad60c840732a09460",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
        );
    }
}
