use std::sync::OnceLock;
use std::time::Instant;

use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_testkit::firmware::{SdkElfs, build_pico_sdk_rp2350};
use essiun_xiao_rp2350::XiaoRp2350System;

static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

#[test]
fn sdk_hello_serial_uses_xiao_header_uart() {
    let Some(fw) = FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
    else {
        return;
    };
    let start = Instant::now();
    let mut board = XiaoRp2350System::new();
    board.load_elf(&fw.hello_serial).unwrap();
    board.run_until(Tick(1_100_000 * 150));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    let bytes = board.drain_uart_tx(0);
    assert_eq!(bytes, b"Hello, world!\r\n".repeat(2));
    eprintln!(
        "xiao sdk hello_serial: {:.3}s; UART={:?}",
        start.elapsed().as_secs_f64(),
        String::from_utf8_lossy(&bytes)
    );
}
