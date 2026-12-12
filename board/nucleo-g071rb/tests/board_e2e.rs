use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_nucleo_g071rb::NucleoG071rbSystem;
use essiun_testkit::firmware::build_m0plus_asm;
use proptest::prelude::*;

fn hello() -> Option<Vec<u8>> {
    build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "hello")
}

#[test]
fn hello_uart_and_systick_led() {
    let Some(elf) = hello() else {
        return;
    };
    let mut board = NucleoG071rbSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(100_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.drain_uart_tx(0), b"Hello from G071\r\n");
    let line = essiun_core::board_io::BoardSignals::uart_tx_line_config(&board, 0).unwrap();
    assert_eq!(
        (
            line.bit_ticks_num,
            line.bit_ticks_den,
            line.data_bits,
            line.stop_bits
        ),
        (139, 1, 8, 1)
    );
    assert!(board.gpio_output_state().output_enable & (1 << 5) != 0);
    let mut edges = Vec::new();
    let mut prior = board.led_on();
    for tick in 100_001..150_000 {
        board.run_until(Tick(tick));
        if board.led_on() != prior {
            edges.push(tick);
            prior = board.led_on();
        }
    }
    assert_eq!(edges.len(), 3);
    assert_eq!(edges[1] - edges[0], 16_000);
    assert_eq!(edges[2] - edges[1], 16_000);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3))]
    #[test]
    fn chunking_matches_step_one(chunk in 1u64..20_000) {
        let Some(elf) = hello() else { return Ok(()); };
        let mut batched = NucleoG071rbSystem::new();
        let mut stepped = NucleoG071rbSystem::new();
        batched.load_elf(&elf).unwrap();
        stepped.load_elf(&elf).unwrap();
        let end = 50_000;
        while batched.current_tick().0 < end && !batched.is_halted() {
            let limit = (batched.current_tick().0 + chunk).min(end);
            batched.run_until(Tick(limit));
        }
        while stepped.current_tick().0 < end && !stepped.is_halted() { stepped.step_one(); }
        let a = batched.snapshot();
        let b = stepped.snapshot();
        prop_assert!(a == b, "snapshot diverged at tick {}", a.tick);
        prop_assert_eq!(batched.drain_uart_tx(0), stepped.drain_uart_tx(0));
    }
}
