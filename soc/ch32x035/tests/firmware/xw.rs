#![no_std]
#![no_main]

use panic_halt as _;

#[qingke_rt::entry]
fn main() -> ! {
    let _p = ch32_hal::init(Default::default());
    let mut words = [0u16; 2];
    let byte: u32;
    let half: u32;
    // Reserve scratch space below the current stack frame.
    unsafe {
        core::arch::asm!(
            ".option push",
            ".option arch, +xwchc",
            "addi sp, sp, -16",
            "qk.c.sb a1, 1(a0)",
            "qk.c.sh a1, 2(a0)",
            "qk.c.lbu a2, 1(a0)",
            "qk.c.lhu a3, 2(a0)",
            "qk.c.sbsp a2, 7(sp)",
            "qk.c.shsp a3, 12(sp)",
            "qk.c.lbusp a4, 7(sp)",
            "qk.c.lhusp a5, 12(sp)",
            "addi sp, sp, 16",
            ".option pop",
            in("a0") words.as_mut_ptr(),
            in("a1") 0x89abu32,
            out("a2") _, out("a3") _,
            out("a4") byte, out("a5") half,
        );
        core::ptr::write_volatile(0x20003000 as *mut [u32; 2], [byte, half]);
    }
    loop {
        core::hint::spin_loop()
    }
}
