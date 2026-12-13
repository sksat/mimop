#![no_std]
#![no_main]
use embassy_stm32::{Config, rcc::*, time::Hertz};

#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut config = Config::default();
    // Embassy's RM0433 power path selects the LDO unconditionally.
    let r = &mut config.rcc;
    r.voltage_scale = VoltageScale::Scale0;
    r.hse = Some(Hse {
        freq: Hertz(8_000_000),
        mode: HseMode::Bypass,
    });
    r.pll1 = Some(Pll {
        source: PllSource::HSE,
        prediv: PllPreDiv::DIV2,
        mul: PllMul::MUL240,
        fracn: None,
        divp: Some(PllDiv::DIV2),
        divq: None,
        divr: None,
    });
    r.sys = Sysclk::PLL1_P;
    r.ahb_pre = AHBPrescaler::DIV2;
    r.apb1_pre = APBPrescaler::DIV2;
    r.apb2_pre = APBPrescaler::DIV2;
    r.apb3_pre = APBPrescaler::DIV2;
    r.apb4_pre = APBPrescaler::DIV2;
    essiun_test_fw_h743_embassy::blink(config).await
}
