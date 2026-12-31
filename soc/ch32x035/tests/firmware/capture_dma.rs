#![no_std]
#![no_main]

use ch32_hal::{
    bind_interrupts, i2c, peripherals,
    spi::Spi,
    time::Hertz,
    timer::{
        low_level::{InputTISelection, Timer},
        Channel,
    },
};
use panic_halt as _;

bind_interrupts!(struct Irqs {
    I2C1_EV => i2c::EventInterruptHandler<peripherals::I2C1>;
    I2C1_ER => i2c::ErrorInterruptHandler<peripherals::I2C1>;
});

#[embassy_executor::main(entry = "qingke_rt::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = ch32_hal::init(Default::default());
    let timer = Timer::new(p.TIM1);
    timer.set_input_ti_selection(Channel::Ch1, InputTISelection::Normal);
    timer.enable_channel(Channel::Ch1, true);
    timer.start();
    let mut spi = Spi::new(
        p.SPI1,
        p.PA5,
        p.PA7,
        p.PA6,
        p.DMA1_CH3,
        p.DMA1_CH2,
        Default::default(),
    );
    let mut data = [11u8, 22, 33, 44];
    spi.transfer_in_place(&mut data).await.unwrap();
    unsafe { core::ptr::write_volatile(0x20003000 as *mut u32, u32::from_le_bytes(data)) }
    let mut words = [0x89abu16, 0xfedc];
    spi.transfer_in_place(&mut words).await.unwrap();
    unsafe { core::ptr::write_volatile(0x2000300c as *mut [u16; 2], words) }
    let mut bus = i2c::I2c::new(
        p.I2C1,
        p.PA10,
        p.PA11,
        Irqs,
        p.DMA1_CH6,
        p.DMA1_CH7,
        Hertz::khz(100),
        Default::default(),
    );
    bus.write(0x50, &[3, 11, 22, 33, 44]).await.unwrap();
    let mut read = [0; 4];
    bus.write_read(0x50, &[3], &mut read).await.unwrap();
    unsafe { core::ptr::write_volatile(0x20003004 as *mut u32, u32::from_le_bytes(read)) }
    loop {
        let captured = timer.get_capture_value(Channel::Ch1);
        unsafe { core::ptr::write_volatile(0x20003008 as *mut u32, captured) }
    }
}
