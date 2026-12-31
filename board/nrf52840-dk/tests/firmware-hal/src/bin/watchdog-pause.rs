#![no_std]
#![no_main]

use nrf52840_hal::{
    pac::Peripherals,
    wdt::{count, Watchdog},
};
use panic_halt as _;

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let mut w = Watchdog::try_new(p.WDT).ok().unwrap();
    w.set_lfosc_ticks(15);
    w.run_during_sleep(false);
    w.run_during_debug_halt(true);
    let _parts = w.activate::<count::One>();
    loop {
        cortex_m::asm::wfi();
    }
}
