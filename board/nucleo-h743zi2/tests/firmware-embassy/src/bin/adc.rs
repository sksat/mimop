#![no_std]
#![no_main]

use embassy_stm32::{
    adc::{Adc, AdcChannel, SampleTime},
    bind_interrupts, dma, peripherals, rcc,
    usart::Uart,
};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    DMA1_STREAM0 => dma::InterruptHandler<peripherals::DMA1_CH0>;
});

#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut config = embassy_stm32::Config::default();
    config.rcc.mux.adcsel = rcc::mux::Adcsel::PER;
    let mut p = embassy_stm32::init(config);
    let mut uart = Uart::new_blocking(p.USART3, p.PD9, p.PD8, Default::default()).unwrap();
    let mut adc = Adc::new(p.ADC1);
    let sample = SampleTime::CYCLES810_5;
    let first = adc.blocking_read(&mut p.PC0, sample);
    let mut single = [0];
    let mut a = p.PC0.degrade_adc();
    let mut b = p.PC1.degrade_adc();
    adc.read(
        p.DMA1_CH0.reborrow(),
        Irqs,
        [(&mut b, sample)].into_iter(),
        &mut single,
    )
    .await;
    let mut scan = [0; 4];
    adc.read(
        p.DMA1_CH0,
        Irqs,
        [(&mut a, sample), (&mut b, sample)].into_iter(),
        &mut scan,
    )
    .await;

    let mut internal = Adc::new(p.ADC3);
    let mut temp = internal.enable_temperature();
    let mut reference = internal.enable_vrefint();
    embassy_time::Timer::after_micros(30).await;
    let temperature = internal.blocking_read(&mut temp, sample);
    let vref = internal.blocking_read(&mut reference, sample);
    for value in [first, single[0]]
        .into_iter()
        .chain(scan)
        .chain([temperature, vref])
    {
        uart.blocking_write(&value.to_le_bytes()).unwrap();
    }
    core::future::pending::<()>().await;
}
