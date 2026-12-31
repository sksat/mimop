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
    unsafe {
        p.CLOCK.tasks_hfclkstart.write(|w| w.bits(1));
        while p.CLOCK.events_hfclkstarted.read().bits() == 0 {}
        u.enable.write(|w| w.bits(1));
        u.usbpullup.write(|w| w.bits(1));
        while u.eventcause.read().bits() & 256 == 0 {}
        u.lowpower.write(|w| w.bits(1));
        u.lowpower.write(|w| w.bits(0));
        while u.eventcause.read().bits() & 1024 == 0 {}
        u.dpdmvalue.write(|w| w.bits(1));
        u.tasks_dpdmdrive.write(|w| w.bits(1));
        while u.eventcause.read().bits() & 512 == 0 {}
    }
    let _led = Parts::new(p.P0).p0_13.into_push_pull_output(Level::Low);
    loop {
        cortex_m::asm::wfi()
    }
}
