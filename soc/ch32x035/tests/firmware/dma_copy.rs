#![no_std]
#![no_main]

use ch32_hal::dma::{Priority, Transfer, TransferOptions};
use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let p = ch32_hal::init(Default::default());
    let mut src = [0x98765432u32, 0x12345678, 0xdeadbeef, 0x87654321];
    let mut dst = [0u32; 4];
    let mut options = TransferOptions::default();
    options.memory_to_memory = true;
    options.peripheral_increment = true;
    options.priority = Priority::VeryHigh;
    unsafe {
        Transfer::new_read(p.DMA1_CH1, (), src.as_mut_ptr(), &mut dst, options).blocking_wait();
        core::ptr::write_volatile(0x20003000 as *mut [u32; 4], dst);
    }
    loop {
        core::hint::spin_loop();
    }
}
