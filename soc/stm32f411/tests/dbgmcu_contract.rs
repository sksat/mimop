use essiun_stm32f411::dbgmcu::Dbgmcu;
use essiun_stm32f411::dbgmcu::reg;
#[test]
fn id_and_masks() {
    let mut d = Dbgmcu::new();
    assert_eq!(d.read(reg::IDCODE), 0x1000_6431);
    d.write(reg::IDCODE, !0, !0);
    assert_eq!(d.read(reg::IDCODE), 0x1000_6431);
    d.write(reg::APB1FZ, !0, !0);
    assert_eq!(d.read(reg::APB1FZ), 0x00e0_1c0f)
}

#[test]
fn cr_trace_and_low_power_bits_read_back() {
    let mut d = Dbgmcu::new();
    d.write(reg::CR, !0, !0);
    assert_eq!(d.read(reg::CR), 0xe7);
}
