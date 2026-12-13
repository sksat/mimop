// Upstream: embassy/examples/stm32l4/src/bin/adc.rs
// Commit: 84444a19eb57d978e3c09fcdc8e60cdd7278eb03 (embassy-stm32-v0.6.0)
// SHA-256: 1a13732eaac2f05ff433f48257110f819d1302832d17e928d89ab084cc20f79e
// License: MIT OR Apache-2.0
// Changes: none.
#![no_std]
#![no_main]

use defmt::*;
use embassy_stm32::Config;
use embassy_stm32::adc::{Adc, AdcConfig, Resolution, SampleTime};
use {defmt_rtt as _, panic_probe as _};

#[cortex_m_rt::entry]
fn main() -> ! {
    info!("Hello World!");

    let mut config = Config::default();
    {
        use embassy_stm32::rcc::*;
        config.rcc.mux.adcsel = mux::Adcsel::SYS;
    }
    let p = embassy_stm32::init(config);

    let mut config = AdcConfig::default();
    config.resolution = Some(Resolution::BITS8);

    let mut adc = Adc::new_with_config(p.ADC1, config);
    //adc.enable_vref();

    let mut channel = p.PC0;

    loop {
        let v = adc.blocking_read(&mut channel, SampleTime::from_bits(0));
        info!("--> {}", v);
    }
}
