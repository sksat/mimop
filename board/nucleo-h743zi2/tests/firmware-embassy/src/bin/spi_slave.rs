#![no_std]
#![no_main]

use embassy_stm32::spi::Spi;
use {defmt_rtt as _, panic_probe as _};

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = embassy_stm32::init(Default::default());
    let mut spi = Spi::new_blocking_slave(p.SPI4, p.PE2, p.PE6, p.PE5, p.PE4, Default::default());
    let mut byte = [0x35u8];
    loop {
        spi.blocking_transfer_in_place(&mut byte).unwrap();
    }
}
