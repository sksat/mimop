use essiun_core::board::{BoardControl, BoardSystem, UartRxAccept};
use essiun_core::board_io::BoardSignals;
use essiun_core::time::Tick;
use essiun_nucleo_g071rb::NucleoG071rbSystem;
use essiun_testkit::firmware::build_m0plus_asm;

#[test]
fn firmware_lpuart_vcp_9600_baud_and_echo() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "lpuart") else {
        return;
    };
    let mut board = NucleoG071rbSystem::new();
    board.load_elf(&elf).unwrap();
    let mut initial = Vec::new();
    for tick in 1..100_000 {
        board.run_until(Tick(tick));
        for byte in board.drain_uart_tx(0) {
            initial.push((tick, byte));
        }
    }
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(initial, [(33356, b'L'), (50022, b'P')]);
    let line = board.uart_tx_line_config(0).unwrap();
    assert_eq!(
        (line.bit_ticks_num, line.bit_ticks_den, line.data_bits),
        (426667, 256, 8)
    );
    assert!(matches!(
        board.push_uart_rx_paced(0, b'Z'),
        UartRxAccept::Accepted { .. }
    ));
    let mut echoed = Vec::new();
    for tick in 100_000..150_000 {
        board.run_until(Tick(tick));
        for byte in board.drain_uart_tx(0) {
            echoed.push((tick, byte));
        }
    }
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(echoed, [(133342, b'Z')]);
}
