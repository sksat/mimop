use std::sync::OnceLock;
use std::time::Instant;

use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_rp_pico2::Pico2System;
use essiun_testkit::firmware::{SdkElfs, build_pico_sdk_rp2350};

static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

#[test]
fn sdk_blink_drives_pico2_led() {
    let Some(fw) = FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
    else {
        return;
    };
    let start = Instant::now();
    let mut board = Pico2System::new();
    board.load_elf(&fw.blink).unwrap();
    for i in 0..5 {
        board.run_until(Tick((125_000 + i * 250_000) * 150));
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        assert_eq!(board.led_on(), i % 2 == 0);
    }
    eprintln!(
        "pico2 sdk blink: {:.3}s; UART={:?}",
        start.elapsed().as_secs_f64(),
        board.drain_uart_tx(0)
    );
}
