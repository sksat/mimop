//! The board's firmware entry point and UART observation match the CLI path.

use mimop_core::board::BoardSystem;
use mimop_core::time::Tick;
use mimop_pico::PicoSystem;

#[test]
fn embassy_hello_starts_at_application_table_and_prints() {
    let Some(fw) = mimop_testkit::firmware::build_embassy(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut board = PicoSystem::new();
    let loaded = BoardSystem::load_firmware(&mut board, &fw.hello).unwrap();
    assert_eq!(board.soc().core0.scs.nvic.vtor(), 0x1000_0100);
    assert_eq!(board.soc().core0.cpu.pc, loaded.entry_point);
    assert_eq!(
        board.soc().bus.xip().read32(0x1000_0104).unwrap() & !1,
        loaded.entry_point
    );
    board.run_until(Tick(16_500_000));
    assert_eq!(board.drain_uart_tx(0), b"embassy up\r\n");
}

use mimop_core::board::BoardSignals as _;
