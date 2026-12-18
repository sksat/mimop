use essiun_core::{
    board::{BoardControl, BoardSystem},
    board_io::{BoardInput, BoardSignals},
    state::{SaveState, StateError},
    time::Tick,
};
use essiun_nucleo_g071rb::NucleoG071rbSystem;
use essiun_testkit::firmware::build_m0plus_asm;
use proptest::prelude::*;

#[test]
fn host_inputs_and_failed_restore() {
    let mut board = NucleoG071rbSystem::new();
    board.drive_gpio(2, Some(true)).unwrap();
    board.set_button("B1", true).unwrap();
    board.set_adc_voltage(4, 1.234).unwrap();
    board
        .set_mmio_policy(essiun_core::board::MmioPolicy::Lenient)
        .unwrap();
    board
        .soc_mut()
        .cpu_write32(0x4000_4800, 0x1234_5678)
        .unwrap();
    BoardControl::push_uart_rx_paced(&mut board, 0, b'A');
    board.set_firmware_fingerprint(Some([7; 32]));
    let bytes = board.save_state().unwrap();
    let mut restored = NucleoG071rbSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.external_gpio_drive(), board.external_gpio_drive());
    assert_eq!(restored.host_adc_millivolts(4), Some(1234));
    assert_eq!(
        restored.mmio_policy(),
        Some(essiun_core::board::MmioPolicy::Lenient)
    );
    assert_eq!(
        restored.soc_mut().cpu_read32(0x4000_4800).unwrap(),
        0x1234_5678
    );
    assert_eq!(restored.firmware_fingerprint(), Some([7; 32]));
    assert_eq!(restored.fork().unwrap().save_state().unwrap(), bytes);
    let before = restored.save_state().unwrap();
    let mut corrupt = bytes.clone();
    let end = corrupt.len() - 1;
    corrupt[end] ^= 1;
    assert!(matches!(
        restored.restore_state(&corrupt),
        Err(StateError::ChecksumMismatch)
    ));
    assert_eq!(restored.save_state().unwrap(), before);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4))]
    #[test]
    fn hello_continues_after_restore(split in 0u64..50_000) {
        let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "hello") else { return Ok(()); };
        let mut original = NucleoG071rbSystem::new();
        original.load_elf(&elf).unwrap();
        original.run_until(Tick(split));
        let bytes = original.save_state().unwrap();
        let mut restored = NucleoG071rbSystem::new();
        restored.restore_state(&bytes).unwrap();
        prop_assert_eq!(restored.save_state().unwrap(), bytes);
        original.run_until(Tick(60_000));
        restored.run_until(Tick(60_000));
        prop_assert!(original.snapshot() == restored.snapshot());
        prop_assert_eq!(original.drain_uart_tx(0), restored.drain_uart_tx(0));
    }
}

#[test]
fn stage_two_peripherals_continue_across_restore() {
    for (name, split, end) in [("tim", 35, 800), ("dma", 1000, 10_000), ("adc", 200, 7_000)] {
        let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), name) else {
            return;
        };
        let mut reference = NucleoG071rbSystem::new();
        if name == "adc" {
            reference.set_adc_voltage(0, 1.65).unwrap();
        }
        reference.load_elf(&elf).unwrap();
        reference.run_until(Tick(split));
        if name == "dma" {
            reference.push_uart_rx_paced(0, b'O');
            reference.push_uart_rx_paced(0, b'K');
        }
        let saved = reference.save_state().unwrap();
        let mut resumed = NucleoG071rbSystem::new();
        resumed.restore_state(&saved).unwrap();
        assert_eq!(resumed.save_state().unwrap(), saved, "{name}");
        for tick in split + 1..=end {
            reference.run_until(Tick(tick));
            resumed.run_until(Tick(tick));
            assert_eq!(
                reference.gpio_pad_levels(),
                resumed.gpio_pad_levels(),
                "{name} pad at {tick}"
            );
            assert_eq!(
                reference.drain_uart_tx(0),
                resumed.drain_uart_tx(0),
                "{name} UART at {tick}"
            );
        }
        assert!(reference.snapshot() == resumed.snapshot(), "{name} state");
    }
}
