#![no_std]
#![no_main]
use panic_halt as _;
use stm32h7xx_hal::{pac, prelude::*, serial::config::Config};

// The linker places stack and globals in DTCM. Reserve AXI SRAM for DMA.
const A: u32 = 0x24000000;
const M: u32 = 0x40020800;
fn read(a: u32) -> u32 {
    unsafe { core::ptr::read_volatile(a as *const u32) }
}
fn write(a: u32, v: u32) {
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}
fn enable(a: u32, v: u32) {
    write(a, read(a) | v);
}
fn wait(a: u32, v: u32) {
    while read(a) & v == 0 {}
}
fn stream(i: u32, request: u32, n: u32, p: u32, m: u32, cr: u32, fcr: u32) {
    let s = 0x40020010 + 24 * i;
    write(M + 4 * i, request);
    write(s + 4, n);
    write(s + 8, p);
    write(s + 12, m);
    write(s + 20, fcr);
    write(s, cr | 1);
}
#[cortex_m_rt::entry]
fn main() -> ! {
    let dp = pac::Peripherals::take().unwrap();
    let power = dp.PWR.constrain().freeze();
    let ccdr = dp
        .RCC
        .constrain()
        .sys_ck(64.MHz())
        .freeze(power, &dp.SYSCFG);
    let d = dp.GPIOD.split(ccdr.peripheral.GPIOD);
    let _uart = dp
        .USART3
        .serial(
            (d.pd8.into_alternate(), d.pd9.into_alternate()),
            Config::default().baudrate(115200.bps()),
            ccdr.peripheral.USART3,
            &ccdr.clocks,
        )
        .unwrap();
    let r = 0x58024400;
    enable(r + 0xd8, 33);
    enable(r + 0xd4, 17);
    enable(r + 0xf0, 1 << 13);
    enable(r + 0xe8, 1 << 9);
    write(A, 1);

    // ADC1 circular double buffer. MDMA snapshots the first pair on DMA1 TC.
    let c = 0x52000040;
    for (off, v) in [
        (16, 0x100c0aaa),
        (20, 4),
        (24, A + 4),
        (28, A + 12),
        (48, 0x40020008),
        (52, 0x3d),
        (12, 1),
    ] {
        write(c + off, v);
    }
    let a = 0x40022000;
    let on = 1 << 28 | 3 << 8;
    write(a + 0x308, 1 << 16);
    write(a + 8, on);
    wait(a, 4096);
    write(a + 12, 1 << 31 | 8195);
    write(a + 28, 1 << 10);
    write(a + 48, 10 << 6);
    write(a + 8, on | 1);
    wait(a, 1);
    write(0x40020020, A + 8);
    stream(0, 9, 2, a + 64, A + 4, 0x42d00, 0);
    write(a + 8, on | 5);
    wait(A + 8, 1 << 31);
    write(a + 8, on | 17);
    write(A, 2);

    // Unpack an INCR4 burst into sixteen byte writes.
    for (i, v) in [0x44434241, 0x48474645, 0x4c4b4a49, 0x504f4e4d]
        .into_iter()
        .enumerate()
    {
        write(A + 64 + i as u32 * 4, v);
    }
    enable(0x40004808, 128);
    stream(1, 46, 16, 0x40004828, A + 64, 0x904440, 7);
    let spi = 0x40013400;
    stream(2, 83, 4, spi + 48, A + 16, 0x4400, 7);
    stream(3, 84, 4, spi + 32, A + 64, 0x4440, 7);
    for (off, v) in [
        (8, 0x5000c007),
        (12, 0x4400000),
        (4, 4),
        (0, 0x1001),
        (0, 0x1201),
    ] {
        write(spi + off, v);
    }
    wait(0x40020000, 1 << 21);
    write(A, 3);

    write(M + 256, 3 | 0x30000);
    stream(4, 1, 2, A + 64, A + 20, 1 << 10, 0);
    for (off, v) in [(16, 1), (24, 20), (20, 8), (16, 5)] {
        write(0x40002400 + off, v);
    }
    wait(0x40020004, 32);
    write(0x40002410, 0);
    write(A, 4);

    for i in 0..32 {
        write(
            A + 256 + i * 4,
            (i * 2474 & 65535) | ((i * 2474 + 1237) << 16),
        );
    }
    let blit = 0x52001000;
    for (off, v) in [
        (12, A + 256),
        (28, 2),
        (60, A + 512),
        (64, 1),
        (68, 8 << 16 | 8),
        (0, 0x10001),
    ] {
        write(blit + off, v);
    }
    wait(blit + 4, 2);
    write(A, 5);
    loop {
        cortex_m::asm::wfi();
    }
}
