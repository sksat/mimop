// Upstream: embassy/examples/stm32f4/src/bin/ws2812_pwm.rs
// Commit: a7d1e44
// Port change: use the board's default clock instead of the upstream external-HSE
// setup; the Nucleo profile has no external HSE-ready input.
#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_stm32::gpio::OutputType;
use embassy_stm32::time::khz;
use embassy_stm32::timer::Channel;
use embassy_stm32::timer::low_level::CountingMode;
use embassy_stm32::timer::simple_pwm::{PwmPin, SimplePwm};
use embassy_stm32::{bind_interrupts, dma, peripherals};
use embassy_time::{Duration, Ticker, Timer};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    DMA1_STREAM2 => dma::InterruptHandler<peripherals::DMA1_CH2>;
});

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let mut dp = embassy_stm32::init(Default::default());
    let mut ws2812_pwm = SimplePwm::new(
        dp.TIM3, Some(PwmPin::new(dp.PB4, OutputType::PushPull)), None, None, None,
        khz(800), CountingMode::EdgeAlignedUp,
    );
    let max_duty = ws2812_pwm.max_duty_cycle() as u16;
    let n0 = 8 * max_duty / 25;
    let n1 = 2 * n0;
    let turn_off = [
        n0, n0, n0, n0, n0, n0, n0, n0, // Green
        n0, n0, n0, n0, n0, n0, n0, n0, // Red
        n0, n0, n0, n0, n0, n0, n0, n0, // Blue
        0, // keep PWM output low after a transfer
    ];
    let dim_white = [
        n0, n0, n0, n0, n0, n0, n1, n0, // Green
        n0, n0, n0, n0, n0, n0, n1, n0, // Red
        n0, n0, n0, n0, n0, n0, n1, n0, // Blue
        0, // keep PWM output low after a transfer
    ];
    let color_list = &[&turn_off, &dim_white];
    let pwm_channel = Channel::Ch1;
    ws2812_pwm.channel(pwm_channel).set_duty_cycle(0);
    let mut ticker = Ticker::every(Duration::from_millis(500));
    loop {
        for &color in color_list {
            ws2812_pwm.waveform_up(dp.DMA1_CH2.reborrow(), Irqs, pwm_channel, color).await;
            Timer::after_micros(50).await;
            ticker.next().await;
        }
    }
}
