use super::Board;
#[allow(unused_imports)] // Pico has inherent methods of the same names.
use mimop::board::{Board as _, BoardSignals};
use mimop::time::Tick;

// The expected text is the output printed in RP2040 §2.3.1.6 and RP2350 §3.1.10.
#[test]
fn hello_interp() {
    let Some(elf) = mimop_testkit::firmware::build_sdk_fixture(
        env!("CARGO_MANIFEST_DIR"),
        env!("CARGO_PKG_NAME").trim_start_matches("mimop-"),
        "hello_interp",
    ) else {
        return;
    };
    let mut board = Board::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(100_000_000));
    board.soc_mut().periph.uart0.write(0x30, 0);
    let text = String::from_utf8(board.drain_uart_tx(0)).unwrap();
    let words = |s: &str| -> Vec<Vec<String>> {
        s.lines()
            .map(|l| l.split_whitespace().map(String::from).collect())
            .collect()
    };
    let expected = include_str!("../../../../soc/rp2350/tests/firmware-sdk/hello_interp.txt");
    let (title, results) = text.split_once("\r\n").unwrap();
    assert_eq!(title, "Interpolator example");
    assert_eq!(words(results), words(expected));
}
