use essiun_core::board::BoardSystem;
use essiun_core::board_io::BoardSignals;
use essiun_core::time::Tick;
use essiun_nucleo_g071rb::NucleoG071rbSystem;
use essiun_testkit::firmware::build_m0plus_asm;

#[test]
fn firmware_pwm_and_update_irq_drive_exact_pad_edges() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "tim") else {
        return;
    };
    let mut board = NucleoG071rbSystem::new();
    board.load_elf(&elf).unwrap();
    let mut pwm = Vec::new();
    let mut led = Vec::new();
    let mut prior = board.gpio_pad_levels().unwrap();
    for tick in 1..800 {
        board.run_until(Tick(tick));
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        let pads = board.gpio_pad_levels().unwrap();
        if (pads ^ prior) & (1 << 6) != 0 {
            pwm.push((tick, pads & (1 << 6) != 0));
        }
        if (pads ^ prior) & (1 << 5) != 0 {
            led.push((tick, pads & (1 << 5) != 0));
        }
        prior = pads;
    }
    assert_eq!(
        pwm,
        (0..78)
            .map(|i| (29 + 10 * i, i % 2 == 0))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        led,
        (0..5)
            .map(|i| (175 + 128 * i, i % 2 == 0))
            .collect::<Vec<_>>()
    );
}
