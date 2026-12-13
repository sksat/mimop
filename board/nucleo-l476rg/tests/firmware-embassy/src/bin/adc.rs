#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_stm32::adc::{Adc, AdcChannel, SampleTime};
use embassy_stm32::{bind_interrupts, dma, peripherals};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    DMA1_CHANNEL1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
});

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let mut config = embassy_stm32::Config::default();
    config.rcc.mux.adcsel = embassy_stm32::pac::rcc::vals::Adcsel::SYS;
    let p = embassy_stm32::init(config);
    let mut adc = Adc::new(p.ADC1);
    let mut first = p.PC0.degrade_adc();
    let mut second = p.PC1.degrade_adc();
    let mut data = [0; 2];
    adc.read(
        p.DMA1_CH1,
        Irqs,
        [
            (&mut first, SampleTime::CYCLES47_5),
            (&mut second, SampleTime::CYCLES247_5),
        ]
        .into_iter(),
        &mut data,
    )
    .await;
    defmt::info!("ADC DMA {} {}", data[0], data[1]);
}
