#![no_std]
#![no_main]
use nrf52840_hal::{
    gpio::{p0::Parts, Level},
    pac::Peripherals,
    saadc::{Resistor, Saadc, SaadcConfig},
};
use panic_halt as _;
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let pins = Parts::new(p.P0);
    let mut a = Saadc::new(
        p.SAADC,
        SaadcConfig {
            resistor: Resistor::VDD1_2,
            ..Default::default()
        },
    );
    let mut pin = pins.p0_02;
    assert_eq!(a.read_channel(&mut pin).unwrap(), 8192);
    let _led = pins.p0_13.into_push_pull_output(Level::Low);
    loop {
        cortex_m::asm::wfi();
    }
}
