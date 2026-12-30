#![no_std]
#![no_main]
use defmt_rtt as _;
use embassy_nrf::{bind_interrupts, peripherals, uarte};
use panic_probe as _;
bind_interrupts!(struct Irqs { UARTE1 => uarte::InterruptHandler<peripherals::UARTE1>; });
#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let p = embassy_nrf::init(Default::default());
    let mut port = uarte::Uarte::new(p.UARTE1, p.P1_12, p.P1_11, Irqs, Default::default());
    let mut buf = [0; 3];
    loop {
        port.read(&mut buf).await.unwrap();
        port.write(&buf).await.unwrap();
    }
}
