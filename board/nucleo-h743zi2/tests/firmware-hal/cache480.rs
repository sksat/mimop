// SPDX-License-Identifier: MPL-2.0
#![no_main]
#![no_std]

use core::fmt::Write;
use cortex_m_rt::entry;
use panic_halt as _;
use stm32h7xx_hal::{pac, prelude::*, rcc::PllConfigStrategy};

#[entry]
fn main() -> ! {
    let mut cp = cortex_m::Peripherals::take().unwrap();
    let dp = pac::Peripherals::take().unwrap();
    cp.SCB.enable_icache();
    cp.SCB.enable_dcache(&mut cp.CPUID);
    let power = dp.PWR.constrain().vos0(&dp.SYSCFG).freeze();
    let ccdr = dp
        .RCC
        .constrain()
        .sys_ck(480.MHz())
        .pll1_strategy(PllConfigStrategy::Iterative)
        .freeze(power, &dp.SYSCFG);
    let mut led = dp
        .GPIOB
        .split(ccdr.peripheral.GPIOB)
        .pb0
        .into_push_pull_output();
    let d = dp.GPIOD.split(ccdr.peripheral.GPIOD);
    let uart = dp
        .USART3
        .serial(
            (d.pd8.into_alternate(), d.pd9.into_alternate()),
            115_200.bps(),
            ccdr.peripheral.USART3,
            &ccdr.clocks,
        )
        .unwrap();
    let (mut tx, _) = uart.split();
    let mut delay = cp.SYST.delay(ccdr.clocks);
    write!(tx, "480 MHz\r\n").unwrap();
    loop {
        led.toggle();
        delay.delay_ms(1_u16);
    }
}
