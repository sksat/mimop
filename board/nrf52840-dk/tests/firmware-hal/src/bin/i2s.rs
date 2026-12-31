#![no_std]
#![no_main]
use nrf52840_hal::{
    gpio::{p0::Parts, Level},
    i2s::{I2SEvent, Pins, I2S},
    pac::Peripherals,
};
use panic_halt as _;
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let pins = Parts::new(p.P0);
    let audio = I2S::new(
        p.I2S,
        Pins::Controller {
            mck: None,
            sck: pins.p0_03.into_push_pull_output(Level::Low).degrade(),
            lrck: pins.p0_04.into_push_pull_output(Level::Low).degrade(),
            sdin: None,
            sdout: Some(pins.p0_05.into_push_pull_output(Level::Low).degrade()),
        },
    );
    let word = 0x12345678u32;
    audio.set_rx_enabled(false).set_tx_enabled(true);
    audio.set_tx_ptr(&word as *const _ as u32).unwrap();
    unsafe { audio.set_buffersize(1).unwrap() };
    audio.start();
    for _ in 0..2 {
        while !audio.is_event_triggered(I2SEvent::TxPtrUpdated) {}
        audio.reset_event(I2SEvent::TxPtrUpdated)
    }
    audio.stop();
    let _led = pins.p0_13.into_push_pull_output(Level::Low);
    loop {
        cortex_m::asm::wfi()
    }
}
