use mimop_core::board_io::{BoardInput, BoardSignals};
use mimop_nucleo_h743zi2::NucleoH743zi2Wiring;
use mimop_nucleo_h753zi::NucleoH753ziWiring;
use mimop_stm32h743::adc::Pad;
use mimop_stm32h743::mb1364::{Mb1364, Model};

#[test]
fn bonded_analog_inputs() {
    check::<NucleoH743zi2Wiring>();
    check::<NucleoH753ziWiring>();
}
fn check<M: Model>() {
    let mut b = Mb1364::<M>::new();
    b.soc_mut()
        .bus_mut()
        .load_flash(0, &[0, 0, 1, 32, 9, 0, 0, 8, 0xfe, 0xe7]);
    assert_eq!(b.input_capabilities().adc_channels, 0xffcf_fffc);
    for ch in [0, 1, 20, 21, 32, 255] {
        assert!(b.set_adc_voltage(ch, 1.).is_err());
        assert_eq!(b.host_adc_millivolts(ch), None);
    }
    assert!(b.set_adc_voltage(2, f64::NAN).is_err());
    for (ch, pad, v) in [
        (12, Pad::Pc2C, 1.234),
        (22, Pad::Pf9, 1.5),
        (31, Pad::Pf14, 4.),
    ] {
        b.set_adc_voltage(ch, v).unwrap();
        assert_eq!(b.soc().adc_pad(pad), b.host_adc_millivolts(ch));
    }
    let mut copy = b.fork().unwrap();
    copy.reset().unwrap();
    assert_eq!(copy.host_adc_millivolts(31), Some(3300));
    assert_eq!(copy.soc().adc_pad(Pad::Pc2C), Some(1234));
}
