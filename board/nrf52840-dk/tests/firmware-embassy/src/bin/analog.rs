#![no_std]
#![no_main]
use defmt_rtt as _;
use embassy_nrf::{bind_interrupts, gpio::*, pwm, rng, saadc, temp, wdt};
use panic_probe as _;
bind_interrupts!(struct Irqs {
    SAADC => saadc::InterruptHandler;
    TEMP => temp::InterruptHandler;
});
#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let p = embassy_nrf::init(Default::default());
    let customer = 0x1000_1080 as *mut u32;
    unsafe {
        embassy_nrf::uicr_write(customer, 0x04030201);
        assert_eq!(customer.read_volatile(), 0x04030201);
    }
    if embassy_nrf::pac::POWER.resetreas().read().dog() {
        let _reset = Output::new(p.P0_15, Level::High, OutputDrive::Standard);
        loop {
            cortex_m::asm::wfi()
        }
    }
    let mut random = rng::Rng::new_blocking(p.RNG);
    assert_ne!(random.blocking_next_u32(), 0);
    let mut temp = temp::Temp::new(p.TEMP, Irqs);
    assert_eq!(temp.read().await.to_bits(), 100);
    let mut adc = saadc::Saadc::new(
        p.SAADC,
        Irqs,
        Default::default(),
        [saadc::ChannelConfig::single_ended(p.P0_02)],
    );
    adc.calibrate().await;
    let mut sample = [0];
    adc.sample(&mut sample).await;
    let mut pwm = pwm::SimplePwm::new_1ch(p.PWM0, p.P0_13, &Default::default());
    pwm.set_prescaler(pwm::Prescaler::Div1);
    pwm.set_max_duty(4096);
    pwm.set_duty(0, pwm::DutyCycle::normal(sample[0] as u16));
    let mut cfg = wdt::Config::default();
    cfg.timeout_ticks = 128;
    let (_dog, [mut handle]) = wdt::Watchdog::try_new::<_, 1>(p.WDT, cfg).ok().unwrap();
    handle.pet();
    let _ready = Output::new(p.P0_14, Level::High, OutputDrive::Standard);
    loop {
        cortex_m::asm::wfi()
    }
}
