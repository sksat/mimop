#![no_std]
#![no_main]
use nrf52840_hal::{
    ecb::Ecb,
    gpio::{p0::Parts, Level},
    pac::Peripherals,
};
use panic_halt as _;
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let mut e = Ecb::init(p.ECB);
    // NIST SP 800-38A F.1.1.
    let k = 0x2b7e151628aed2a6abf7158809cf4f3cu128.to_be_bytes();
    for (x, y) in [
        (
            0x6bc1bee22e409f96e93d7e117393172au128,
            0x3ad77bb40d7a3660a89ecaf32466ef97u128,
        ),
        (
            0xae2d8a571e03ac9c9eb76fac45af8e51,
            0xf5d3d58503b9699de785895a96fdbaaf,
        ),
    ] {
        assert_eq!(
            e.encrypt_block(x.to_be_bytes(), k).unwrap(),
            y.to_be_bytes()
        );
    }
    let _led = Parts::new(p.P0).p0_13.into_push_pull_output(Level::Low);
    loop {
        cortex_m::asm::wfi()
    }
}
