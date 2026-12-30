#[cfg(test)]
mod format_tests {
    use super::*;
    use mimop_core::state::{firmware_fingerprint, state_payload_bytes};

    #[test]
    fn usb_cable_survives_fork() {
        use mimop_core::board_io::BoardInput;
        let mut board = XiaoRp2350System::new();
        assert!(!board.usb().unwrap().cable_plugged());
        board.usb().unwrap().set_cable(true);
        assert!(board.fork().unwrap().usb().unwrap().cable_plugged());
    }

    #[test]
    fn default_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 16);
        let bytes = XiaoRp2350System::new().save_state().unwrap();
        let payload = state_payload_bytes(&bytes).unwrap();
        let hash = firmware_fingerprint(&payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "4581e8f653eb30baf605e37d32b6134e2c70cbecf81e4fc08fec04cee05b1f49",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump SCHEMA_VERSION; then update this hash."
        );
    }
    #[test]
    fn firmware_fingerprint_is_header_provenance() {
        let mut source = XiaoRp2350System::new();
        source.set_firmware_fingerprint(Some([7; 32]));
        let bytes = source.save_state().unwrap();
        let header = mimop_core::state::peek_state_header(&bytes).unwrap();
        assert_eq!(header.firmware_fingerprint, Some([7; 32]));
        assert_eq!(
            header.variant,
            mimop_core::state::variant_bytes(&source.system.variant()).unwrap()
        );
        let mut restored = XiaoRp2350System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
        assert_eq!(source.fork().unwrap().firmware_fingerprint(), Some([7; 32]));
    }
    #[test]
    fn exercised_payload_hash() {
        assert_eq!(SCHEMA_VERSION, 16);
        let mut board = XiaoRp2350System::new();
        let base = 0x2000_0100;
        board
            .system
            .bus
            .sram_mut()
            .load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
        if let mimop_rp2350::system::CpuCore::Arm(cpu) = &mut board.system.core0 {
            cpu.reg.set_pc(base);
            cpu.reg.set_sp_main(0x2008_0000);
        }
        board.system.run_until(mimop_core::time::Tick(100));
        let bytes = board.save_state().unwrap();
        let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, "7023a4571368f2afdf3463ad750d9648054c4daefddbd449d539d18a9982bd9c",
            "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
        );
    }
}
