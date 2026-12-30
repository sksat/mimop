#![no_std]
#![no_main]
use panic_halt as _;
use stm32f4xx_hal::{flash::*, pac::Peripherals};

#[cortex_m_rt::entry]
fn main() -> ! {
    let dp = Peripherals::take().unwrap();
    let mut flash = dp.FLASH;
    {
        let mut writer = flash.unlocked();
        writer.erase(3).unwrap();
        writer
            .program(0xc000, 0xcafebabefaceb00cu64.to_le_bytes().iter())
            .unwrap();
    }
    loop {
        cortex_m::asm::wfi();
    }
}
