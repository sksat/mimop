#![no_std]
#![no_main]

#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    essiun_test_fw_h743_embassy::blink(embassy_stm32::Config::default()).await
}
