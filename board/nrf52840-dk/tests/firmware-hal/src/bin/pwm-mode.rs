#![no_std]
#![no_main]

use nrf52840_hal::{
    pac::Peripherals,
    pwm::{CounterMode, Pwm},
};
use panic_halt as _;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let pwm = Pwm::new(p.PWM0);
    pwm.set_max_duty(1000);
    pwm.set_duty_on_common(500);
    pwm.set_counter_mode(CounterMode::UpAndDown);
    loop {
        cortex_m::asm::wfi();
    }
}
