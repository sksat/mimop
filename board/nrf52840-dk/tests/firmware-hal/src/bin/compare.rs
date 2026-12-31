#![no_std]
#![no_main]
use nrf52840_hal::{
    comp::{Comp, CompResult},
    gpio::{p0::Parts, Level},
    lpcomp::{LpComp, Transition},
    pac::Peripherals,
};
use panic_halt as _;
#[cortex_m_rt::entry]
fn main() -> ! {
    let p = Peripherals::take().unwrap();
    let pins = Parts::new(p.P0);
    let input = pins.p0_02.into_floating_input();
    if p.POWER.resetreas.read().lpcomp().bit_is_set() {
        let cmp = Comp::new(p.COMP, &input);
        cmp.hysteresis_threshold_up(31);
        cmp.enable();
        assert_eq!(cmp.read(), CompResult::Above);
        let _led = pins.p0_13.into_push_pull_output(Level::Low);
        loop {
            cortex_m::asm::wfi();
        }
    }
    let lp = LpComp::new(p.LPCOMP, &input);
    lp.analog_detect(Transition::Up);
    lp.enable();
    p.POWER.systemoff.write(|w| w.systemoff().enter());
    loop {
        cortex_m::asm::nop();
    }
}
