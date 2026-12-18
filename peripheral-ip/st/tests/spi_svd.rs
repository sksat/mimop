#[path = "spi_common/svd.rs"]
mod svd;
use essiun_st_ip::spi::{Spi, SpiV1Capabilities as Caps};
#[test]
fn masks_and_resets() {
    svd::check("F411", 5, |_| Spi::new());
    svd::check("F446", 4, |index| {
        Spi::with_instance(if index == 4 {
            Caps::F446_SPI4
        } else {
            Caps::I2S
        })
    });
    svd::check("F103", 2, |_| Spi::f103());
}
