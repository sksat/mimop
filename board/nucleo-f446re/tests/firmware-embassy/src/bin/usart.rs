// Upstream: embassy/examples/stm32f4/src/bin/usart.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: 01afda81b2d723d2375c033d378a0ef0904d1a8a65a87a197373f2b99506b9f6
// License: MIT OR Apache-2.0
// Changes: USART3 PD9/PD8 -> USART2 PA3/PA2, including IRQ binding: ST-LINK VCP uses USART2, with RX first in Uart::new_blocking.
// Use the board init helper for 180 MHz SYSCLK from the HSI PLL,
// with APB1 /4 and APB2 /2, in place of the default clocks.
#![no_std]
#![no_main]

use cortex_m_rt::entry;
use defmt::*;
use embassy_stm32::usart::{Config, Uart};
use embassy_stm32::{bind_interrupts, peripherals, usart};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    USART2 => usart::InterruptHandler<peripherals::USART2>;
});

#[entry]
fn main() -> ! {
    info!("Hello World!");

    let p = essiun_test_fw_f446_embassy::init();

    let config = Config::default();
    let mut usart = Uart::new_blocking(p.USART2, p.PA3, p.PA2, config).unwrap();

    unwrap!(usart.blocking_write(b"Hello Embassy World!\r\n"));
    info!("wrote Hello, starting echo");

    let mut buf = [0u8; 1];
    loop {
        unwrap!(usart.blocking_read(&mut buf));
        unwrap!(usart.blocking_write(&buf));
    }
}
