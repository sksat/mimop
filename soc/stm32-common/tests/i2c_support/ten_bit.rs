// RM0008 §26.3.3 and RM0383 §18.3.3. Both HALs mask the write header
// with 0xf0, sending zero. Retry the transaction with the documented EV9.
pub fn transfer() -> ! {
    let dp = hal::pac::Peripherals::take().unwrap();
    let mut rcc = dp.RCC.constrain();
    let b = dp.GPIOB.split(&mut rcc);
    let mode = || hal::i2c::Mode::standard(100.kHz());
    let mut master = hal::i2c::I2c::new(dp.I2C1, (b.pb6, b.pb7), mode(), &mut rcc);
    let _slave = hal::i2c::I2c::new(dp.I2C2, (b.pb10, sda!(b)), mode(), &mut rcc);
    let write = |addr: usize, value: u32| unsafe { (addr as *mut u32).write_volatile(value) };
    let wait = |mask| {
        while unsafe { (0x4000_5414 as *const u32).read_volatile() } & mask == 0 {}
    };
    write(0x4000_5800, 0);
    write(0x4000_5808, 0xc2ab);
    write(0x4000_5800, 0x481);
    if master.write(0x2abu16, &[0x42]).is_err() {
        write(0x4000_5400, 0);
        write(0x4000_5400, 0x101);
        wait(1);
        write(0x4000_5410, 0xf4);
        wait(8);
        write(0x4000_5410, 0xab);
        wait(2);
        unsafe { (0x4000_5418 as *const u32).read_volatile() };
        wait(128);
        write(0x4000_5410, 0x35);
        wait(4);
        write(0x4000_5400, 0x201);
    }
    loop {
        cortex_m::asm::nop()
    }
}
