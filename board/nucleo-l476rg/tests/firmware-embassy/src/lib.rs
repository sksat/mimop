#![no_std]

pub fn init() -> embassy_stm32::Peripherals {
    let config = embassy_stm32::Config::default();
    #[cfg(feature = "pll80")]
    let config = {
        use embassy_stm32::rcc::*;
        let mut config = config;
        config.rcc.sys = Sysclk::PLL1_R;
        config.rcc.pll = Some(Pll {
            source: PllSource::MSI,
            prediv: PllPreDiv::DIV1,
            mul: PllMul::MUL40,
            divp: None,
            divq: None,
            divr: Some(PllRDiv::DIV2),
        });
        config
    };
    embassy_stm32::init(config)
}
