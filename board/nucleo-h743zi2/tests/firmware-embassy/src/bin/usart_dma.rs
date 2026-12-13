#![no_std]
#![no_main]
use embassy_stm32::{
    bind_interrupts, dma, peripherals,
    usart::{self, Uart},
};
use {defmt_rtt as _, panic_probe as _};
bind_interrupts!(struct Irqs {
    USART3 => usart::InterruptHandler<peripherals::USART3>;
    DMA1_STREAM0 => dma::InterruptHandler<peripherals::DMA1_CH0>;
    DMA1_STREAM1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
});
#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let p = embassy_stm32::init(Default::default());
    let mut uart = Uart::new(
        p.USART3,
        p.PD9,
        p.PD8,
        p.DMA1_CH0,
        p.DMA1_CH1,
        Irqs,
        Default::default(),
    )
    .unwrap();
    uart.write(b"hello\r\n").await.unwrap();
    defmt::info!("ready");
    let mut buf = [0];
    loop {
        uart.read(&mut buf).await.unwrap();
        uart.write(&buf).await.unwrap();
        defmt::info!("echo {}", buf[0]);
    }
}
