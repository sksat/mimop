#![no_std]
#![no_main]

use nrf52840_hal::{
    ccm::{Ccm, CcmData, DataRate},
    gpio::{p0::Parts, Level},
    ieee802154::{Packet, Radio},
    pac::Peripherals,
    Clocks, Temp,
};
use panic_halt as _;

fn write(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}
fn read(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wait(address: usize) {
    while read(address) == 0 {}
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let clocks = Clocks::new(p.CLOCK).enable_ext_hfosc();
    assert_eq!(Temp::new(p.TEMP).measure().to_bits(), -9);

    let mut radio = Radio::init(p.RADIO, &clocks);
    let mut packet = Packet::new();
    packet.copy_from_slice(&[0x21, 0, 9, 1]);
    radio.send_no_cca(&mut packet);

    let mut ccm = Ccm::init(p.CCM, p.AAR, DataRate::_1Mbit);
    let mut config = CcmData::new(
        0x99ad1b5226a37e3e058e3b8e27c2c666u128.to_be_bytes(),
        [0x24, 0xab, 0xdc, 0xba, 0xbe, 0xba, 0xaf, 0xde],
    );
    config.set_direction(true);
    let plain = core::hint::black_box([15, 1, 0, 6]);
    let mut encrypted = [0; 8];
    ccm.encrypt_packet(&mut config, &plain, &mut encrypted, &mut [0; 43])
        .unwrap();
    assert_eq!(encrypted, [15, 5, 0, 0x9f, 0xcd, 0xa7, 0xf4, 0x48]);

    write(0x5002a500, 1);
    write(0x5002ba60, 2);
    assert_eq!(read(0x5002ba60), 258);

    write(0x40029500, 1);
    write(0x40029000, 1);
    wait(0x40029100);
    write(0x40029100, 0);
    write(0x40029634, 0x49f);
    wait(0x40029100);
    assert_eq!(read(0x40029638) & 0xffffff, 0x1728c2);

    let mut samples = 0u32;
    write(0x4001d500, 1);
    write(0x4001d560, (&mut samples as *mut u32) as u32);
    write(0x4001d564, 2);
    write(0x4001d000, 1);
    write(0x4001d004, 1);
    wait(0x4001d104);
    assert_eq!(unsafe { core::ptr::read_volatile(&samples) }, 0xffde000c);

    write(0x40005200, 1);
    write(0x40005008, 1);
    wait(0x40005100);
    assert_eq!(read(0x40005410), 3);
    let _led = Parts::new(p.P0).p0_13.into_push_pull_output(Level::Low);
    loop {
        cortex_m::asm::wfi()
    }
}
