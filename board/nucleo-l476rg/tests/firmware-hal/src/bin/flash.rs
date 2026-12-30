#![no_std]
#![no_main]
use panic_halt as _;
use stm32l4xx_hal::{flash::*, pac::Peripherals};

#[cortex_m_rt::entry]
fn main() -> ! {
    let dp = Peripherals::take().unwrap();
    let mut flash = dp.FLASH.constrain();
    {
        let mut writer = flash
            .keyr
            .unlock_flash(&mut flash.sr, &mut flash.cr)
            .unwrap();
        let page = FlashPage(24);
        writer.erase_page(page).unwrap();
        writer
            .write_native(page.to_address(), &[0xcafebabefaceb00c])
            .unwrap();
    }
    loop {
        cortex_m::asm::wfi();
    }
}
