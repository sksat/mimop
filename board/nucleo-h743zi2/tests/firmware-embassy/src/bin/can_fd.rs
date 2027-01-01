//! Two boards count up in turn with CAN FD frames of 64 bytes, at 500 kbit/s and 2 Mbit/s.
#![no_std]
#![no_main]
use embassy_stm32::{
    Config, bind_interrupts, can,
    can::frame::{FdFrame, Header},
    gpio::{Input, Pull},
    peripherals::FDCAN1,
    rcc::*,
    time::Hertz,
};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    FDCAN1_IT0 => can::IT0InterruptHandler<FDCAN1>;
    FDCAN1_IT1 => can::IT1InterruptHandler<FDCAN1>;
});

#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut config = Config::default();
    let r = &mut config.rcc;
    r.hse = Some(Hse {
        freq: Hertz(8_000_000),
        mode: HseMode::Bypass,
    });
    r.pll1 = Some(Pll {
        source: PllSource::HSE,
        prediv: PllPreDiv::DIV1,
        mul: PllMul::MUL80,
        fracn: None,
        divp: Some(PllDiv::DIV4),
        divq: Some(PllDiv::DIV8),
        divr: None,
    });
    r.sys = Sysclk::PLL1_P;
    r.apb1_pre = APBPrescaler::DIV2;
    r.apb2_pre = APBPrescaler::DIV2;
    r.apb3_pre = APBPrescaler::DIV2;
    r.apb4_pre = APBPrescaler::DIV2;
    r.mux.fdcansel = mux::Fdcansel::PLL1_Q;
    let p = embassy_stm32::init(config);

    // The board with its user button pressed answers even numbers, the other one odd numbers.
    let odd = Input::new(p.PC13, Pull::None).is_low();
    let mut can = can::CanConfigurator::new(p.FDCAN1, p.PD0, p.PD1, Irqs);
    can.properties().set_extended_filter(
        can::filter::ExtendedFilterSlot::_0,
        can::filter::ExtendedFilter::accept_all_into_fifo1(),
    );
    can.set_bitrate(500_000);
    can.set_fd_data_bitrate(2_000_000, false);
    let mut can = can.into_normal_mode();
    defmt::info!("ready");
    loop {
        let (frame, _) = can.read_fd().await.unwrap().parts();
        let count = frame.data()[0];
        defmt::info!("received {}", count);
        if (count % 2 != 0) != odd || count >= 6 {
            continue;
        }
        let header = Header::new_fd(*frame.id(), 64, false, true);
        can.write_fd(&FdFrame::new(header, &[count + 1; 64]).unwrap())
            .await;
    }
}
