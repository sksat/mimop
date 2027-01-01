use mimop::assert_dsl::MemWidth;
use mimop::board::Board;
use mimop::board_io::{BoardInput, BoardSignals};
use mimop::time::Tick;
use mimop_nucleo_g071rb::NucleoG071rb;
use mimop_testkit::firmware::build_m0plus_asm;

#[test]
fn firmware_calibrates_and_reports_oversampled_external_and_vrefint() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "adc") else {
        return;
    };
    let mut board = NucleoG071rb::new();
    assert_eq!(board.input_capabilities().adc_channels, 0x7_8fff);
    board.set_adc_voltage(0, 1.65).unwrap();
    assert_eq!(board.host_adc_millivolts(0), Some(1650));
    board.load_elf(&elf).unwrap();
    let mut bytes = Vec::new();
    for tick in 1..7000 {
        board.run_until(Tick(tick));
        for byte in board.drain_uart_tx(0) {
            bytes.push((tick, byte));
        }
    }
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(bytes, [(2807, 0), (4197, 8), (5587, 0xe0), (6977, 5)]);
}

#[test]
fn firmware_continuous_adc_circular_dma_tracks_changed_voltage() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "adc_dma") else {
        return;
    };
    let mut board = NucleoG071rb::new();
    board.set_adc_voltage(0, 1.65).unwrap();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(2200));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.read_memory(0x2000_0020, MemWidth::U16), Some(2048));
    assert_eq!(board.read_memory(0x2000_0022, MemWidth::U16), Some(2048));
    board.set_adc_voltage(0, 0.825).unwrap();
    board.run_until(Tick(3000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.read_memory(0x2000_0020, MemWidth::U16), Some(1024));
    assert_eq!(board.read_memory(0x2000_0022, MemWidth::U16), Some(1024));
}

use mimop::board::BoardDebug as _;

// RM0444 §§16.4, 18.4. External PA4 stimulus stays latched behind the DAC.
#[test]
fn dac_observation_does_not_replace_host_stimulus() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "dac_pad") else {
        return;
    };
    let mut b = NucleoG071rb::new();
    b.set_adc_voltage(4, 0.25).unwrap();
    b.load_elf(&elf).unwrap();
    assert_eq!(b.analog_output_millivolts(4), None);
    b.run_until(Tick(128));
    assert_eq!(b.analog_output_millivolts(4), Some(1650));
    assert_eq!(b.analog_output_millivolts(5), None);
    assert_eq!(b.host_adc_millivolts(4), Some(250));
}

// RM0444 §15.4. Internal reference selection is independent of ELF loading.
#[test]
fn host_reference_survives_loading_and_reset() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "adc") else {
        return;
    };
    let mut board = NucleoG071rb::new();
    board.set_adc_voltage(251, 1.650).unwrap();
    board.load_elf(&elf).unwrap();
    board.reset().unwrap();
    assert_eq!(board.host_adc_millivolts(251), Some(1650));
    board.run_until(Tick(7100));
    assert_eq!(board.drain_uart_tx(0), [0, 0, 0, 8]);
}
