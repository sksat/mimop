mod i2c_support;
use mimop_stm32_common::ip::i2c::I2c;
#[test]
fn v1_masks() {
    for part in ["F411", "F446", "F103"] {
        let mut c = I2c::new(part == "F446");
        i2c_support::check(
            part,
            &["I2C1", "I2C2", "I2C3"][..if part == "F103" { 2 } else { 3 }],
            |offset| (c.read(offset, Default::default()), c.writable_mask(offset)),
        );
    }
}
