#![no_std]
#![no_main]
use defmt_rtt as _;
use embassy_nrf::{bind_interrupts, gpio::*, peripherals, spim, twim};
use panic_probe as _;
bind_interrupts!(struct Irqs {
SPI2 => spim::InterruptHandler<peripherals::SPI2>;
TWISPI0 => twim::InterruptHandler<peripherals::TWISPI0>;
});
#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let p = embassy_nrf::init(Default::default());
    let mut spi = spim::Spim::new(p.SPI2, Irqs, p.P0_02, p.P0_04, p.P0_03, Default::default());
    let mut id = [0; 4];
    spi.blocking_transfer(&mut id, &[0x9f]).unwrap();
    assert_eq!(id[1..], [0xef, 0x40, 0x15]);
    let mut buf = [0; 8];
    let mut twi = twim::Twim::new(
        p.TWISPI0,
        Irqs,
        p.P0_27,
        p.P0_26,
        Default::default(),
        &mut buf,
    );
    twi.blocking_write(80, &[1, 42]).unwrap();
    let mut value = [0];
    twi.blocking_write_read(80, &[1], &mut value).unwrap();
    assert_eq!(value, [42]);
    let _done = Output::new(p.P0_13, Level::High, OutputDrive::Standard);
    loop {
        cortex_m::asm::wfi()
    }
}
