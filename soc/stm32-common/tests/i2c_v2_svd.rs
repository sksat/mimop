mod i2c_support;
use mimop_stm32_common::ip::i2c_v2::I2cV2;
#[test]
fn v2_masks() {
    let mut c = I2cV2::default();
    let mut check = |part, names: &[&str]| {
        i2c_support::check(part, names, |offset| {
            (c.read(offset, Default::default()), c.writable_mask(offset))
        })
    };
    check("G071", &["I2C1", "I2C2"]);
    check("L476", &["I2C1", "I2C2", "I2C3"]);
    // F446 FMPI2C1 can reuse the engine with WUPEN masked after reviewing
    // the SVD's read-only ISR.TXE/TXIS and TXDR against RM0390.
    check("F446", &["FMPI2C"]);
}
