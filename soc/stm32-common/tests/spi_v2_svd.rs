#[path = "spi_common/svd.rs"]
mod svd;
use mimop_stm32_common::ip::spi_v2::{SpiV2, SpiV2Capabilities as Caps};
#[test]
fn masks_and_resets_except_rm_defined_cr2_reset() {
    svd::check("G071", 2, |index| {
        SpiV2::new(if index == 1 { Caps::I2S } else { Caps::BASIC })
    });
    svd::check("L476", 3, |_| SpiV2::new(Caps::BASIC));
}
