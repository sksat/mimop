// Upstream: embassy/examples/stm32l4/src/bin/adc_dma.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: 505801a410ab180b77e3e4b0e14df8ab57408e216573f5cf189655470a38e9fa
// License: MIT OR Apache-2.0
// Changes: none.
#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_stm32::adc::{Adc, AdcChannel, CONTINUOUS, SampleTime};
use embassy_stm32::{Config, bind_interrupts, dma, peripherals};
use {defmt_rtt as _, panic_probe as _};

const DMA_BUF_LEN: usize = 512;

bind_interrupts!(struct Irqs {
    DMA1_CHANNEL1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
});

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    info!("Hello World!");

    let mut config = Config::default();
    {
        use embassy_stm32::rcc::*;
        config.rcc.mux.adcsel = mux::Adcsel::SYS;
    }
    let p = embassy_stm32::init(config);

    let adc = Adc::new(p.ADC1);
    let adc_pin0 = p.PA0.degrade_adc();
    let adc_pin1 = p.PA1.degrade_adc();
    let mut adc_dma_buf = [0u16; DMA_BUF_LEN];
    let mut measurements = [0u16; DMA_BUF_LEN / 2];
    let mut ring_buffered_adc = adc.into_ring_buffered(
        p.DMA1_CH1,
        &mut adc_dma_buf,
        Irqs,
        [(adc_pin0, SampleTime::CYCLES640_5), (adc_pin1, SampleTime::CYCLES640_5)].into_iter(),
        CONTINUOUS,
    );

    info!("starting measurement loop");
    loop {
        match ring_buffered_adc.read(&mut measurements).await {
            Ok(_) => {
                //note: originally there was a print here showing all the samples,
                //but even that takes too much time and would cause adc overruns
                info!("adc1 first 10 samples: {}", measurements[0..10]);
            }
            Err(e) => {
                warn!("Error: {:?}", e);
            }
        }
    }
}
