#![no_std]
#![no_main]
use nrf52840_hal::{
    gpio::{p0::Parts, Level},
    pac::Peripherals,
    qdec::{Pins, Qdec, SamplePeriod},
};
use panic_halt as _;
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let pins = Parts::new(p.P0);
    let q = Qdec::new(
        p.QDEC,
        Pins {
            a: pins.p0_02.into_pulldown_input().degrade(),
            b: pins.p0_03.into_pulldown_input().degrade(),
            led: None,
        },
        SamplePeriod::_128us,
    );
    q.enable();
    let mut movement = 0;
    while movement < 4 {
        movement += q.read();
    }
    q.disable();
    let _led = pins.p0_13.into_push_pull_output(Level::Low);
    loop {
        cortex_m::asm::wfi();
    }
}
