use mimop_core::{board::Board as BoardTrait, board_io::BoardInput, time::Tick};
use mimop_nucleo_h743zi2::NucleoH743zi2 as Board;

#[test]
fn cube_adc() {
    let Some(elf) = mimop_testkit::firmware::build_h743_cube_adc(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    for (pin, volts) in [
        (3, 2.475),
        (7, 0.825),
        (10, 0.825),
        (11, 2.475),
        (25, 2.475),
        (29, 0.825),
    ] {
        b.set_adc_voltage(pin, volts).unwrap();
    }
    // RM0433 §25.4: 810.5 sampling + 8.5 SAR clocks. Synchronous
    // HCLK/2 and the revision V divider give four CPU ticks per clock.
    const CONVERSION: u64 = (1621 + 17) * 2;
    // Two ADC clocks of trigger latency. The CPU store becomes
    // observable one tick after the bus accepts ADSTART.
    const START: u64 = 2 * 4 - 1;
    let mut durations = Vec::new();
    let mut start = None;
    for tick in 1..=2_000_000 {
        assert!(b.step_one(), "{}", b.debug_summary());
        let cr = b.soc().peek(0x4002_2008, 4).unwrap();
        if cr & 4 != 0 {
            start.get_or_insert(tick);
        } else if let Some(t) = start.take() {
            durations.push(tick - t);
            if durations.len() == 7 {
                break;
            }
        }
    }
    b.run_until(Tick(4_000_000));
    assert_eq!(durations.len(), 7, "{durations:?}");
    // Circular DMA and external triggering keep ADSTART set until HAL stops them.
    for (index, count) in [(0, 1), (1, 1), (3, 2), (4, 1), (6, 16)] {
        assert_eq!(
            durations[index],
            START + count * CONVERSION,
            "{durations:?}"
        );
    }
    assert!(!b.is_halted(), "{}", b.debug_summary());
    let warnings = b.op_limit_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("ADC channel missing from PCSEL (at 0x58026008)"),
        "{warnings:?}"
    );
    let out = String::from_utf8(b.drain_uart_tx(0)).unwrap();
    assert_eq!(
        out,
        "poll 16384\ndiff1 49152\ndiff3 57344\ncircular 16384 49152 16384 49152\nonce 16384 49152\nwatch 1\ninjected 49152\ntrigger 16384\nx16 262144\ninternal 12312 24149 12312 24149\n",
        "{}",
        b.debug_summary()
    );
}

use mimop_core::board::BoardSignals as _;
