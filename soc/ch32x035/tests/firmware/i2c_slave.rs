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
                break;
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

    unsafe {
        use core::ptr::{read_volatile, write_volatile};
        let i = 0x40005400 as *mut u32;
        write_volatile(i, 0);
        write_volatile(i.add(2), 0x8234);
        write_volatile(i, 0xc21);
        while read_volatile(i.add(5)) & 2 == 0 {}
        write_volatile(i, 0x1c21);
        read_volatile(i.add(6));
        for n in 0..2 {
            while read_volatile(i.add(5)) & 64 == 0 {}
            write_volatile(
                (0x20003004 as *mut u8).add(n),
                read_volatile(i.add(4)) as u8,
            );
        }
    }
    loop {
        core::hint::spin_loop()
    }
}
