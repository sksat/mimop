// Upstream: embassy/examples/stm32g0/src/bin/usart_dma.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: a7e835b0a41276d64a879e3f8685f6354a5129cd448139be2353aaa61e10c918
// License: MIT OR Apache-2.0
// Port change: none (upstream selects stm32g0b1re in Cargo.toml; this crate selects stm32g071rb).
#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_stm32::usart::{Config, Uart};
use embassy_stm32::{bind_interrupts, dma, peripherals, usart};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    USART1 => usart::InterruptHandler<peripherals::USART1>;
    DMA1_CHANNEL2_3 => dma::InterruptHandler<peripherals::DMA1_CH2>, dma::InterruptHandler<peripherals::DMA1_CH3>;
});

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());
    let mut usart = Uart::new(p.USART1, p.PB7, p.PB6, p.DMA1_CH2, p.DMA1_CH3, Irqs, Config::default()).unwrap();

    usart.write(b"Hello Embassy World!\r\n").await.unwrap();
    info!("wrote Hello, starting echo");

    let mut buf = [0; 5];
    loop {
        usart.read(&mut buf[..]).await.unwrap();
        usart.write(&buf[..]).await.unwrap();
    }
}
