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
    if p.POWER.resetreas.read().off().bit_is_set() && p.POWER.gpregret.read().bits() == 42 {
        let _led = Parts::new(p.P0).p0_13.into_push_pull_output(Level::Low);
        loop {
            cortex_m::asm::wfi();
        }
    }
    p.P0.pin_cnf[11].write(|w| w.input().connect().pull().pullup().sense().low());
    p.POWER.gpregret.write(|w| unsafe { w.bits(42) });
    p.POWER.systemoff.write(|w| w.systemoff().enter());
    loop {
        cortex_m::asm::nop();
    }
}
