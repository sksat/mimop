#![no_std]
#![no_main]
use ch32_hal::spi::SpiSlaveRing;
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut tx = [1u8, 2, 3, 4];
    let rx = unsafe { &mut *(0x20003000 as *mut [u8; 4]) };
    let mut ring = SpiSlaveRing::new(
        p.SPI1,
        p.PA5,
        p.PA7,
        p.PA6,
        p.PA4,
        p.DMA1_CH2,
        p.DMA1_CH3,
        rx,
        &mut tx,
        Default::default(),
    );
    ring.start().unwrap();
    loop {
        core::hint::spin_loop()
    }
}
