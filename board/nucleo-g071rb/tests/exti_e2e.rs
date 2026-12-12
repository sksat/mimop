use essiun_core::board::BoardSystem;
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::time::Tick;
use essiun_nucleo_g071rb::NucleoG071rbSystem;
use essiun_testkit::firmware::build_m0plus_asm;

#[test]
fn firmware_b1_falling_irq_reports_pending_sides_and_toggles_led() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "exti") else {
        return;
    };
    let mut board = NucleoG071rbSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(1000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    board.set_button("B1", true).unwrap();
    let mut edges = Vec::new();
    let mut bytes = Vec::new();
    let mut old = board.gpio_pad_levels().unwrap() & (1 << 5) != 0;
    for tick in 1001..7000 {
        board.run_until(Tick(tick));
        for byte in board.drain_uart_tx(0) {
            bytes.push((tick, byte));
        }
        let new = board.gpio_pad_levels().unwrap() & (1 << 5) != 0;
        if old != new {
            edges.push((tick, new));
            old = new;
        }
    }
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(edges, [(1011, true)]);
    assert_eq!(bytes, [(2809, b'1'), (4199, b'0')]);
    board.set_button("B1", false).unwrap();
    board.run_until(Tick(8000));
    assert_eq!(board.drain_uart_tx(0), b"");
    board.set_button("B1", true).unwrap();
    let mut second_edges = Vec::new();
    let mut second_bytes = Vec::new();
    for tick in 8001..13_000 {
        board.run_until(Tick(tick));
        let new = board.gpio_pad_levels().unwrap() & (1 << 5) != 0;
        if old != new {
            second_edges.push((tick, new));
            old = new;
        }
        for byte in board.drain_uart_tx(0) {
            second_bytes.push((tick, byte));
        }
    }
    assert_eq!(second_edges, [(8011, false)]);
    assert_eq!(second_bytes, [(9411, b'1'), (10801, b'0')]);
}
