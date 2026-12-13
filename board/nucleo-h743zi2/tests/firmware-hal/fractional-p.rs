#![no_main]
#![no_std]

use cortex_m_rt::entry;
use panic_halt as _;
use stm32h7xx_hal::{pac, prelude::*, rcc::PllConfigStrategy};

// HAL 0.16 chooses a 958.464 MHz VCO on rev V. The upstream example's
// Q and R targets require dividers above 128, so use just its P output.
#[entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();
    let power = dp.PWR.constrain().freeze();
    dp.RCC
        .constrain()
        .sys_ck(100.MHz())
        .pll2_strategy(PllConfigStrategy::FractionalNotLess)
        .pll2_p_ck(12_288_000.Hz())
        .mco2_from_pll2_p_ck(7.MHz())
        .freeze(power, &dp.SYSCFG);
    loop {
        cortex_m::asm::wfi();
    }
}
