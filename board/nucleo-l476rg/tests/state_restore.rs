use essiun_core::{
    board::{BoardControl, BoardSystem},
    board_io::{BoardInput, BoardSignals},
    state::{SaveState, StateError},
    time::Tick,
};
use essiun_nucleo_l476rg::NucleoL476rgSystem;
use essiun_testkit::firmware::build_l476_asm;
use proptest::prelude::*;

#[test]
fn host_inputs_and_failed_restore() {
    let mut board = NucleoL476rgSystem::new();
    board.drive_gpio(2, Some(true)).unwrap();
    board.set_button("B1", true).unwrap();
    board
        .set_mmio_policy(essiun_core::board::MmioPolicy::Lenient)
        .unwrap();
    board
        .soc_mut()
        .cpu_write32(0x4000_4c00, 0x1234_5678)
        .unwrap();
    board.set_firmware_fingerprint(Some([7; 32]));
    let bytes = board.save_state().unwrap();
    let mut restored = NucleoL476rgSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.external_gpio_drive(), board.external_gpio_drive());
    assert_eq!(
        restored.mmio_policy(),
        Some(essiun_core::board::MmioPolicy::Lenient)
    );
    assert_eq!(
        restored.soc_mut().cpu_read32(0x4000_4c00).unwrap(),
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
    fn hello_continues_after_restore(split in 0u64..2_000) {
        let Some(elf) = build_l476_asm(env!("CARGO_MANIFEST_DIR"), "hello") else { return Ok(()); };
        let mut original = NucleoL476rgSystem::new();
        original.load_elf(&elf).unwrap();
        original.run_until(Tick(split));
        let bytes = original.save_state().unwrap();
        let mut restored = NucleoL476rgSystem::new();
        restored.restore_state(&bytes).unwrap();
        prop_assert_eq!(restored.save_state().unwrap(), bytes);
        original.run_until(Tick(60_000));
        restored.run_until(Tick(60_000));
        prop_assert!(original.snapshot() == restored.snapshot());
        prop_assert_eq!(original.drain_uart_tx(0), restored.drain_uart_tx(0));
    }
}

#[test]
fn peripherals_continue_across_restore() {
    for (name, split, end) in [
        ("irq", 35, 800),
        ("dma", 1000, 10_000),
        ("stop2", 500, 7_000),
    ] {
        let Some(elf) = build_l476_asm(env!("CARGO_MANIFEST_DIR"), name) else {
            return;
        };
        let mut reference = NucleoL476rgSystem::new();
        reference.load_elf(&elf).unwrap();
        reference.run_until(Tick(split));
        if name == "dma" {
            reference.push_uart_rx_paced(0, b'O');
            reference.push_uart_rx_paced(0, b'K');
        }
        let saved = reference.save_state().unwrap();
        let mut resumed = NucleoL476rgSystem::new();
        resumed.restore_state(&saved).unwrap();
        assert_eq!(resumed.save_state().unwrap(), saved, "{name}");
        if name == "stop2" {
            for b in [&mut reference, &mut resumed] {
                assert!(b.soc().power_state().stopped());
                b.set_button("B1", true).unwrap();
            }
        }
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

#[test]
fn analog_inputs_and_inflight_adc_survive_restore() {
    use essiun_stm32l476::memory_map::*;
    let Some(elf) = build_l476_asm(env!("CARGO_MANIFEST_DIR"), "hello") else {
        return;
    };
    let mut b = NucleoL476rgSystem::new();
    b.load_elf(&elf).unwrap();
    for ch in [0, 17, 18, 19, 255] {
        assert!(b.set_adc_voltage(ch, 1.).is_err());
    }
    assert_eq!(b.input_capabilities().adc_channels, 0x1_fffe);
    b.set_adc_voltage(1, 1.65).unwrap();
    b.set_adc_voltage(16, 3.9).unwrap();
    b.reset().unwrap();
    assert_eq!(b.host_adc_millivolts(16), Some(3300));
    b.run_until(Tick(100));
    for (a, v) in [
        (RCC_BASE + 0x4c, 8197),
        (RCC_BASE + 12, 1),
        (RCC_BASE + 16, 17 << 8 | 1 << 24),
        (RCC_BASE, 0x04000063),
        (RCC_BASE + 0x88, 1 << 28),
        (ADC_COMMON_BASE + 8, 7 << 18),
        (ADC1_BASE + 48, 1 | 16 << 6 | 1 << 12),
        (ADC1_BASE + 12, 1 << 12),
        (ADC1_BASE + 8, 1 << 28),
    ] {
        b.soc_mut().cpu_write32(a, v).unwrap();
    }
    // PLLSAI1R / 16 gives 32/17 HCLK ticks per ADC cycle. The last
    // two ranks share their fractional remainder across the restore.
    for (end, cmd) in [
        (132, 0),
        (180, 0),
        (399, 1 << 31),
        (407, 1),
        (436, 5),
        (439, 0),
        (464, 0),
    ] {
        if cmd != 0 {
            b.soc_mut()
                .cpu_write32(ADC1_BASE + 8, 1 << 28 | cmd)
                .unwrap();
        }
        b.run_until(Tick(end - 2));
        let mut copy = b.fork().unwrap();
        b.run_until(Tick(end));
        copy.run_until(Tick(end));
        assert!(b.save_state().unwrap() == copy.save_state().unwrap());
        b = copy;
    }
    assert_eq!(b.host_adc_millivolts(1), Some(1650));
    assert_eq!(b.soc_mut().cpu_read32(ADC1_BASE + 64), Ok(2048));
}
