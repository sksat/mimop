//! Pad levels of the GPIO v2 port (RM0383 §8.3) against a model of one pin.
use mimop_stm32_common::ip::gpio::{GpioPort, GpioPortCapabilities, GpioPortInstance, reg};
use proptest::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Bonded(u16);
impl GpioPortInstance for Bonded {
    fn capabilities(self) -> GpioPortCapabilities {
        GpioPortCapabilities {
            moder: 0,
            ospeedr: 0,
            pupdr: 0,
            pads: self.0,
            brr: false,
        }
    }
}

/// Mode, output type, output data, pull, external driver, stored and derived
/// alternate-function output of one pin.
type Pin = (
    u32,
    bool,
    bool,
    u32,
    Option<bool>,
    Option<bool>,
    Option<bool>,
);

fn expected(bonded: bool, pin: Pin) -> bool {
    let (mode, open_drain, odr, pull, external, stored, derived) = pin;
    if mode == 3 || !bonded {
        return false;
    }
    let output = match mode {
        1 => Some(odr),
        2 => derived.or(stored),
        _ => None,
    };
    match output {
        Some(false) => false,
        Some(true) if !open_drain => true,
        _ => external.unwrap_or(pull == 1),
    }
}

proptest! {
    #[test]
    fn levels_follow_each_pin(pads: u16, pins in prop::array::uniform16((
        0..4u32, any::<bool>(), any::<bool>(), 0..4u32, any::<Option<bool>>(), any::<Option<bool>>(), any::<Option<bool>>(),
    ))) {
        let mut port = GpioPort::new(Bonded(pads));
        let field = |f: fn(&Pin) -> u32, width: usize| {
            pins.iter().enumerate().fold(0, |v, (n, pin)| v | f(pin) << (n * width))
        };
        port.write(reg::MODER, field(|p| p.0, 2), u32::MAX);
        port.write(reg::OTYPER, field(|p| p.1.into(), 1), u32::MAX);
        port.write(reg::ODR, field(|p| p.2.into(), 1), u32::MAX);
        port.write(reg::PUPDR, field(|p| p.3, 2), u32::MAX);
        for (n, pin) in pins.iter().enumerate() {
            port.set_external(n, pin.4);
            port.set_af_output(n, pin.5);
        }
        let levels = port.pad_levels_with(|n| pins[n].6);
        let stored = port.pad_levels();
        for (n, &pin) in pins.iter().enumerate() {
            let bonded = pads & 1 << n != 0;
            prop_assert_eq!(levels & 1 << n != 0, expected(bonded, pin), "pin {}", n);
            let alone = (pin.0, pin.1, pin.2, pin.3, pin.4, pin.5, None);
            prop_assert_eq!(stored & 1 << n != 0, expected(bonded, alone), "pin {}", n);
        }
    }
}
