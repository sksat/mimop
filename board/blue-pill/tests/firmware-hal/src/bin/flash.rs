#![no_std]
#![no_main]
use panic_halt as _;
use stm32f1xx_hal::{flash::*, pac::Peripherals};

#[cortex_m_rt::entry]
fn main() -> ! {
    let dp = Peripherals::take().unwrap();
    let mut flash = dp.FLASH.constrain();
    let mut writer = flash.writer(SectorSize::Sz1K, FlashSize::Sz64K);
    writer.erase(0xc000, 1024).unwrap();
    writer
        .write(0xc000, &0xcafebabefaceb00cu64.to_le_bytes())
        .unwrap();
    loop {
        cortex_m::asm::wfi();
    }
}
