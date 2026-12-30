use mimop_core::assert_dsl::MemWidth;
use mimop_core::board::{BoardInput, BoardSystem, UartRxAccept};
use mimop_core::time::Tick;
use mimop_nucleo_g071rb::NucleoG071rbSystem;
use mimop_testkit::firmware::build_m0plus_asm;

#[test]
fn firmware_dma_tx_irq_and_rx_echo() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "dma") else {
        return;
    };
    let mut board = NucleoG071rbSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(1000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.drain_uart_tx(0), b"");
    assert!(matches!(
        board.push_uart_rx_paced(0, b'O'),
        UartRxAccept::Accepted { .. }
    ));
    assert!(matches!(
        board.push_uart_rx_paced(0, b'K'),
        UartRxAccept::Accepted { .. }
    ));
    let mut bytes = Vec::new();
    for tick in 1001..10_000 {
        board.run_until(Tick(tick));
        for byte in board.drain_uart_tx(0) {
            bytes.push((tick, byte));
        }
    }
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.read_memory(0x2000_0010, MemWidth::U32), Some(1));
    assert_eq!(board.read_memory(0x2000_0008, MemWidth::U16), Some(0x4b4f));
    assert_eq!(
        bytes,
        [(2808, b'D'), (4198, b'M'), (5588, b'O'), (6978, b'K')]
    );
}

use mimop_core::board::BoardDebug as _;

use mimop_core::board::BoardSignals as _;
