use mimop_rp2350::system::Rp2350System as System;
const BOARD: &str = "pico2";
fn spinning() -> System {
    System::new()
}
include!("../../rp2040/tests/support/i2c_timed.rs");
