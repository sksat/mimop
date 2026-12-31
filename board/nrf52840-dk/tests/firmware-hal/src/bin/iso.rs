#![no_std]
#![no_main]
use nrf52840_hal::{
    gpio::{p0::Parts, Level},
    pac::Peripherals,
};
use panic_halt as _;
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let u = p.USBD;
    let data = [42u32; 128];
    unsafe {
        u.enable.write(|w| w.bits(1));
        u.epinen.write(|w| w.bits(256));
        u.isoin.ptr.write(|w| w.bits(data.as_ptr() as u32));
        u.isoin.maxcnt.write(|w| w.bits(512));
        u.tasks_startisoin.write(|w| w.bits(1));
    }
    while u.events_endisoin.read().bits() == 0 {}
    assert_eq!(u.isoin.amount.read().bits(), 512);
    let _led = Parts::new(p.P0).p0_13.into_push_pull_output(Level::Low);
    loop {
        cortex_m::asm::wfi()
    }
}
