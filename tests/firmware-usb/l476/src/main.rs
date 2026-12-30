#![no_std]
#![no_main]
use embassy_stm32::{Config, bind_interrupts, peripherals, rcc, usb};
use embassy_usb::{
    Builder,
    class::cdc_acm::{CdcAcmClass, State},
};
use panic_halt as _;
bind_interrupts!(struct Irqs{OTG_FS=>usb::InterruptHandler<peripherals::USB_OTG_FS>;});
#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut config = Config::default();
    config.rcc.msi = Some(rcc::MSIRange::RANGE48M);
    config.rcc.mux.clk48sel = embassy_stm32::pac::rcc::vals::Clk48sel::MSI;
    let p = embassy_stm32::init(config);
    let mut out = [0; 256];
    let driver = usb::Driver::new_fs(
        p.USB_OTG_FS,
        Irqs,
        p.PA12,
        p.PA11,
        &mut out,
        Default::default(),
    );
    let mut desc = [0; 256];
    let mut bos = [0; 256];
    let mut ctrl = [0; 64];
    let mut state = State::new();
    let mut builder = Builder::new(
        driver,
        embassy_usb::Config::new(0x16c0, 0x27dd),
        &mut desc,
        &mut bos,
        &mut [],
        &mut ctrl,
    );
    let mut serial = CdcAcmClass::new(&mut builder, &mut state, 64);
    let mut device = builder.build();
    let echo = async {
        loop {
            serial.wait_connection().await;
            let mut b = [0; 64];
            while let Ok(n) = serial.read_packet(&mut b).await {
                if serial.write_packet(&b[..n]).await.is_err() {
                    break;
                }
                if n == 64 && serial.write_packet(&[]).await.is_err() {
                    break;
                }
            }
        }
    };
    embassy_futures::join::join(device.run(), echo).await;
}
