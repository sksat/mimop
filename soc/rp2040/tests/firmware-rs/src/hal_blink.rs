#![no_std]
#![no_main]

use embedded_hal::digital::OutputPin;
use hal::pac;
use panic_halt as _;
use rp2040_hal as hal;

#[hal::entry]
fn main() -> ! {
    let mut pac = unsafe { pac::Peripherals::steal() };

    let sio = hal::Sio::new(pac.SIO);
    let pins = hal::gpio::Pins::new(
        pac.IO_BANK0,
        pac.PADS_BANK0,
        sio.gpio_bank0,
        &mut pac.RESETS,
    );

    let mut led = pins.gpio25.into_push_pull_output();
    led.set_high().unwrap();

    loop {
        cortex_m::asm::nop();
    }
}
