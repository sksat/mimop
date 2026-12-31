#![no_std]
#![no_main]
use ch32_hal::{
    i2c::{I2c, SlaveCommandKind, SlaveConfig},
    time::Hertz,
};
use panic_halt as _;
#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut cfg = SlaveConfig::new(0x37u8);
    cfg.general_call = true;
    cfg.second_address = Some(0x38);
    let mut bus = I2c::new_slave_blocking(
        p.I2C1,
        p.PA10,
        p.PA11,
        Hertz::khz(100),
        Default::default(),
        cfg,
    )
    .unwrap();
    loop {
        let cmd = bus.blocking_listen().unwrap();
        match cmd.kind {
            SlaveCommandKind::Read => {
                bus.blocking_respond_to_read(&[0x12, 0x34]).unwrap();
            }
            _ => {
                let mut buf = [0u8; 4];
                bus.blocking_respond_to_write(&mut buf).unwrap();
                unsafe {
                    core::ptr::write_volatile(0x20003000 as *mut [u8; 4], buf);
                }
            }
        }
    }
}
