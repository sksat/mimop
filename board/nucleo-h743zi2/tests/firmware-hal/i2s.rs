#![no_main]
#![no_std]

use cortex_m_rt::entry;
use panic_halt as _;
use stm32h7xx_hal::pac;

#[entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();
    dp.RCC
        .d2ccip1r
        .modify(|_, w| unsafe { w.spi123sel().bits(4) });
    dp.RCC.apb2enr.modify(|_, w| w.spi1en().set_bit());
    dp.RCC.ahb4enr.modify(|_, w| w.gpioaen().set_bit());
    // PA4, PA5 and PA7 carry WS, CK and SDOUT on AF5.
    dp.GPIOA
        .afrl
        .modify(|r, w| unsafe { w.bits((r.bits() & !0xf0ff0000) | 0x50550000) });
    dp.GPIOA
        .moder
        .modify(|r, w| unsafe { w.bits((r.bits() & !0xcf00) | 0x8a00) });
    let spi = dp.SPI1;
    // Master transmit, Philips stereo, 16-bit slots and PER_CK / 4.
    spi.i2scfgr.write(|w| unsafe { w.bits(5 | (2 << 16)) });
    spi.cr1.write(|w| w.spe().set_bit());
    spi.txdr.write(|w| unsafe { w.bits(0x1234_fffe) });
    spi.cr1
        .modify(|r, w| unsafe { w.bits(r.bits() | (1 << 9)) });
    while spi.sr.read().bits() & 2 == 0 {}
    spi.cr1
        .modify(|r, w| unsafe { w.bits(r.bits() | (1 << 10)) });
    loop {
        cortex_m::asm::wfi();
    }
}
