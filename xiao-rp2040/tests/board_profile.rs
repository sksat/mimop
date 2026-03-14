use essiun_rp2040::board::{BoardMeta, PinFunction};
use essiun_xiao_rp2040::XiaoRp2040Meta;
use std::collections::HashSet;

// --- Pin mapping contract tests ---

#[test]
fn xiao_has_14_pins() {
    assert_eq!(XiaoRp2040Meta::PIN_MAP.len(), 14);
}

#[test]
fn xiao_physical_pins_are_1_through_14() {
    let pins: Vec<u8> = XiaoRp2040Meta::PIN_MAP
        .iter()
        .map(|p| p.physical_pin)
        .collect();
    for i in 1..=14u8 {
        assert!(pins.contains(&i), "missing physical pin {i}");
    }
}

#[test]
fn xiao_no_duplicate_physical_pins() {
    let mut seen = HashSet::new();
    for mapping in XiaoRp2040Meta::PIN_MAP {
        assert!(
            seen.insert(mapping.physical_pin),
            "duplicate physical pin {}",
            mapping.physical_pin
        );
    }
}

#[test]
fn xiao_no_duplicate_gpio_numbers() {
    let mut seen = HashSet::new();
    for mapping in XiaoRp2040Meta::PIN_MAP {
        let gpio = match mapping.function {
            PinFunction::Gpio(n) | PinFunction::GpioAdc(n, _) => Some(n),
            _ => None,
        };
        if let Some(n) = gpio {
            assert!(seen.insert(n), "duplicate GPIO number {n}");
        }
    }
}

#[test]
fn xiao_gpio_numbers_in_range() {
    for mapping in XiaoRp2040Meta::PIN_MAP {
        match mapping.function {
            PinFunction::Gpio(n) | PinFunction::GpioAdc(n, _) => {
                assert!(n < 30, "GPIO{n} out of range (0-29)");
            }
            _ => {}
        }
    }
}

#[test]
fn xiao_flash_size_2mb() {
    assert_eq!(XiaoRp2040Meta::FLASH_SIZE, 2 * 1024 * 1024);
}

#[test]
fn xiao_name() {
    assert_eq!(XiaoRp2040Meta::NAME, "Seeeduino XIAO RP2040");
}

#[test]
fn xiao_has_4_adc_pins() {
    let adc_channels: Vec<u8> = XiaoRp2040Meta::PIN_MAP
        .iter()
        .filter_map(|p| match p.function {
            PinFunction::GpioAdc(_, ch) => Some(ch),
            _ => None,
        })
        .collect();
    assert!(adc_channels.contains(&0), "missing ADC ch0");
    assert!(adc_channels.contains(&1), "missing ADC ch1");
    assert!(adc_channels.contains(&2), "missing ADC ch2");
    assert!(adc_channels.contains(&3), "missing ADC ch3");
    assert_eq!(adc_channels.len(), 4, "expected exactly 4 ADC pins");
}

#[test]
fn xiao_has_power_pins() {
    let has_3v3 = XiaoRp2040Meta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Power3v3));
    let has_vbus = XiaoRp2040Meta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Vbus));
    assert!(has_3v3, "missing 3.3V power pin");
    assert!(has_vbus, "missing 5V/VBUS pin");
}

#[test]
fn xiao_has_ground_pin() {
    let ground_count = XiaoRp2040Meta::PIN_MAP
        .iter()
        .filter(|p| matches!(p.function, PinFunction::Gnd))
        .count();
    assert_eq!(ground_count, 1, "XIAO should have 1 GND pin on header");
}

// --- Internal GPIOs should NOT be on header ---

#[test]
fn xiao_gp25_not_on_header() {
    // GP25 is the onboard blue LED — NOT on the 14-pin header.
    let has_gp25 = XiaoRp2040Meta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Gpio(25)));
    assert!(!has_gp25, "GP25 (blue LED) should not be on header");
}

#[test]
fn xiao_gp16_not_on_header() {
    // GP16 is the onboard green LED — NOT on the 14-pin header.
    let has_gp16 = XiaoRp2040Meta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Gpio(16)));
    assert!(!has_gp16, "GP16 (green LED) should not be on header");
}

#[test]
fn xiao_gp17_not_on_header() {
    // GP17 is the onboard red LED — NOT on the 14-pin header.
    let has_gp17 = XiaoRp2040Meta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Gpio(17)));
    assert!(!has_gp17, "GP17 (red LED) should not be on header");
}

#[test]
fn xiao_gp11_not_on_header() {
    // GP11 is the NeoPixel power pin — NOT on the 14-pin header.
    let has_gp11 = XiaoRp2040Meta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Gpio(11)));
    assert!(!has_gp11, "GP11 (NeoPixel power) should not be on header");
}

#[test]
fn xiao_gp12_not_on_header() {
    // GP12 is the NeoPixel data pin — NOT on the 14-pin header.
    let has_gp12 = XiaoRp2040Meta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Gpio(12)));
    assert!(!has_gp12, "GP12 (NeoPixel data) should not be on header");
}
