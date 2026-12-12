// Upstream: stm32f1xx-hal/examples/pwm.rs
// Tag: v0.11.0
// SHA-256: 3ee1545dba6abff2c01c2fc7f5f0bf6f54dd99dcc679b956ab3762b707b59dbf
// License: MIT OR Apache-2.0
// Port change: Hold TIM2 at 1 kHz and 25/50/75% duty in place of debugger-stepped changes.
//! Testing PWM output for pre-defined pin combination: all pins for default mapping

#![deny(unsafe_code)]
#![allow(clippy::empty_loop)]
#![no_main]
#![no_std]

use panic_halt as _;

use cortex_m_rt::entry;
use stm32f1xx_hal::{
    pac,
    prelude::*,
    timer::{Channel, Tim2NoRemap},
};

#[entry]
fn main() -> ! {
    let p = pac::Peripherals::take().unwrap();

    let mut rcc = p.RCC.constrain();

    let mut afio = p.AFIO.constrain(&mut rcc);

    let mut gpioa = p.GPIOA.split(&mut rcc);

    let c1 = gpioa.pa0.into_alternate_push_pull(&mut gpioa.crl);
    let c2 = gpioa.pa1.into_alternate_push_pull(&mut gpioa.crl);
    let c3 = gpioa.pa2.into_alternate_push_pull(&mut gpioa.crl);
    let pins = (c1, c2, c3);

    let mut pwm = p
        .TIM2
        .pwm_hz::<Tim2NoRemap, _, _>(pins, &mut afio.mapr, 1.kHz(), &mut rcc);

    pwm.enable(Channel::C1);
    pwm.enable(Channel::C2);
    pwm.enable(Channel::C3);

    let max = pwm.get_max_duty();
    pwm.set_duty(Channel::C1, max / 4);
    pwm.set_duty(Channel::C2, max / 2);
    pwm.set_duty(Channel::C3, max / 4 * 3);

    loop {}
}
