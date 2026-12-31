#![no_std]
#![no_main]
use hal::{
    gpio::{p0::Parts as P0Parts, Level},
    pac::Peripherals,
    saadc::{Saadc, SaadcConfig},
    Rng, Temp,
};
use nrf52840_hal as hal;
use panic_halt as _;

#[cortex_m_rt::entry]
fn main() -> ! {
    let board = Peripherals::take().unwrap();
    let gpios = P0Parts::new(board.P0);
    let saadc_config = SaadcConfig::default();
    let mut saadc = Saadc::new(board.SAADC, saadc_config);
    let mut saadc_pin = gpios.p0_02;
    let sample = saadc.read_channel(&mut saadc_pin).unwrap();
    assert_eq!(sample, 8192);
    let mut temp = Temp::new(board.TEMP);
    let deg_c: f32 = temp.measure().to_num();
    assert_eq!(deg_c, 25.0);
    let mut rng = Rng::new(board.RNG);
    assert_ne!(rng.random_u32(), rng.random_u32());
    let _ready = gpios.p0_13.into_push_pull_output(Level::High);
    loop {
        cortex_m::asm::wfi()
    }
}
