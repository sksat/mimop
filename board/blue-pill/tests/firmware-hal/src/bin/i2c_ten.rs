#![no_main]
#![no_std]

use hal::prelude::*;
use panic_halt as _;
use stm32f1xx_hal as hal;

macro_rules! sda {
    ($b:ident) => {
        $b.pb11
    };
}
include!("../../../../../../soc/stm32-common/tests/i2c_support/ten_bit.rs");

#[cortex_m_rt::entry]
fn main() -> ! {
    transfer()
}
