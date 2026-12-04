//! Thread-mode executor + embassy-time alarms + blocking UART.
//!
//! The main task and a spawned task wake on different periods (10 ms and
//! 7 ms, never coinciding before 70 ms), so the trace pins down that each
//! TIMER alarm wakes the right task at the right virtual time.
#![no_std]
#![no_main]

use core::fmt::Write as _;
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_executor::Spawner;
use embassy_rp::gpio::{Level, Output};
use embassy_rp::uart::{Blocking, Config, Uart};
use embassy_time::{Instant, Timer};
use panic_halt as _;

static TICKS: AtomicU32 = AtomicU32::new(0);

struct Line<'a, 'd>(&'a mut Uart<'d, Blocking>);

impl core::fmt::Write for Line<'_, '_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.blocking_write(s.as_bytes()).map_err(|_| core::fmt::Error)
    }
}

#[embassy_executor::task]
async fn ticker() {
    loop {
        Timer::after_millis(7).await;
        // ARMv6-M has no atomic read-modify-write; this task is the only writer.
        TICKS.store(TICKS.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
    }
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = embassy_rp::init(Default::default());
    let mut led = Output::new(p.PIN_25, Level::Low);
    let mut uart = Uart::new_blocking(p.UART0, p.PIN_0, p.PIN_1, Config::default());
    spawner.spawn(ticker().unwrap());

    uart.blocking_write(b"embassy up\r\n").unwrap();
    for i in 1..=5u32 {
        Timer::after_millis(10).await;
        led.toggle();
        let now_ms = Instant::now().as_millis();
        let ticks = TICKS.load(Ordering::Relaxed);
        let _ = write!(Line(&mut uart), "tick {i} t={now_ms}ms ticker={ticks}\r\n");
    }
    uart.blocking_write(b"done\r\n").unwrap();
    uart.blocking_flush().unwrap();
    loop {
        Timer::after_secs(1).await;
    }
}
