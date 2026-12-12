// Upstream: embassy/examples/stm32f1/src/bin/adc.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: c7bb6e0978d46e230606d4766be11a825d8c1317eb3a18b789f4da35d6165bda
// License: MIT OR Apache-2.0
// Port change: Put PB1 in analog mode and clear EXTTRIG before each PB1 read.
// Otherwise the driver's unchanged CR2 write retriggers ADON before SQ1 changes (RM0008 §11.12.3).
#![no_std]
#![no_main]

use defmt::*;
use embassy_executor::Spawner;
use embassy_stm32::adc::{Adc, SampleTime};
use embassy_stm32::peripherals::ADC1;
use embassy_stm32::{adc, bind_interrupts};
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    ADC1_2 => adc::InterruptHandler<ADC1>;
});

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());
    info!("Hello World!");

    let mut adc = Adc::new(p.ADC1);
    let mut pin = p.PB1;

    embassy_stm32::gpio::Flex::new(pin.reborrow()).set_as_analog();
    let mut vrefint = adc.enable_vref();
    let vrefint_sample = adc.read(&mut vrefint, SampleTime::CYCLES13_5).await;
    let convert_to_millivolts = |sample| {
        // From http://www.st.com/resource/en/datasheet/CD00161566.pdf
        // 5.3.4 Embedded reference voltage
        const VREFINT_MV: u32 = 1200; // mV

        (u32::from(sample) * VREFINT_MV / u32::from(vrefint_sample)) as u16
    };

    loop {
        embassy_stm32::pac::ADC1.cr2().modify(|w| w.set_exttrig(false));
        let v = adc.read(&mut pin, SampleTime::CYCLES13_5).await;
        info!("--> {} - {} mV", v, convert_to_millivolts(v));
        Timer::after_millis(100).await;
    }
}
