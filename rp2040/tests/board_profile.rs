use essiun_rp2040::board::pico::PicoProfile;
use essiun_rp2040::board::{BoardProfile, PicoSystem, PinFunction};
use std::collections::HashSet;

// --- Pin mapping contract tests ---

#[test]
fn pico_has_40_pins() {
    assert_eq!(PicoProfile::PIN_MAP.len(), 40);
}

#[test]
fn pico_physical_pins_are_1_through_40() {
    let pins: Vec<u8> = PicoProfile::PIN_MAP
        .iter()
        .map(|p| p.physical_pin)
        .collect();
    for i in 1..=40u8 {
        assert!(pins.contains(&i), "missing physical pin {i}");
    }
}

#[test]
fn pico_no_duplicate_physical_pins() {
    let mut seen = HashSet::new();
    for mapping in PicoProfile::PIN_MAP {
        assert!(
            seen.insert(mapping.physical_pin),
            "duplicate physical pin {}",
            mapping.physical_pin
        );
    }
}

#[test]
fn pico_no_duplicate_gpio_numbers() {
    let mut seen = HashSet::new();
    for mapping in PicoProfile::PIN_MAP {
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
fn pico_gpio_numbers_in_range() {
    for mapping in PicoProfile::PIN_MAP {
        match mapping.function {
            PinFunction::Gpio(n) | PinFunction::GpioAdc(n, _) => {
                assert!(n < 30, "GPIO{n} out of range (0-29)");
            }
            _ => {}
        }
    }
}

#[test]
fn pico_gp25_not_on_header() {
    // GP25 is the onboard LED — it's NOT on the 40-pin header.
    // LED observation is tested separately via pico_led_on_after_gpio25_high.
    let has_gp25 = PicoProfile::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Gpio(25)));
    assert!(!has_gp25, "GP25 (LED) should not be on the header pin map");
}

#[test]
fn pico_flash_size_2mb() {
    assert_eq!(PicoProfile::FLASH_SIZE, 2 * 1024 * 1024);
}

#[test]
fn pico_name() {
    assert_eq!(PicoProfile::NAME, "Raspberry Pi Pico");
}

#[test]
fn pico_has_ground_pins() {
    let ground_count = PicoProfile::PIN_MAP
        .iter()
        .filter(|p| matches!(p.function, PinFunction::Gnd))
        .count();
    // Pico has 8 ground pins on the header
    assert_eq!(ground_count, 8);
}

#[test]
fn pico_has_power_pins() {
    let has_3v3 = PicoProfile::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Power3v3));
    let has_vsys = PicoProfile::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::PowerVsys));
    let has_vbus = PicoProfile::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Vbus));
    let has_3v3_en = PicoProfile::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Power3v3En));
    assert!(has_3v3, "missing 3.3V power pin");
    assert!(has_3v3_en, "missing 3V3_EN pin");
    assert!(has_vsys, "missing VSYS power pin");
    assert!(has_vbus, "missing VBUS pin");
}

#[test]
fn pico_has_run_pin() {
    let has_run = PicoProfile::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Run));
    assert!(has_run, "missing RUN pin");
}

#[test]
fn pico_has_adc_pins() {
    let adc_channels: Vec<u8> = PicoProfile::PIN_MAP
        .iter()
        .filter_map(|p| match p.function {
            PinFunction::GpioAdc(_, ch) => Some(ch),
            _ => None,
        })
        .collect();
    // Pico exposes ADC channels 0, 1, 2 on header (GP26, GP27, GP28)
    assert!(adc_channels.contains(&0));
    assert!(adc_channels.contains(&1));
    assert!(adc_channels.contains(&2));
}

// --- BoardSystem tests ---

#[test]
fn pico_system_new_works() {
    let _sys = PicoSystem::new();
}

#[test]
fn pico_led_off_initially() {
    let sys = PicoSystem::new();
    assert!(!sys.led_on());
}

#[test]
fn pico_led_on_after_gpio25_high() {
    let mut sys = PicoSystem::new();
    // Set GPIO25 to SIO function (func 5) via IO_BANK0
    sys.soc_mut().io_bank0.write(0x40014000 + 25 * 8 + 4, 5);
    // Set GPIO25 output high and output-enable via SIO
    sys.soc_mut().sio.gpio.set_out(1 << 25);
    sys.soc_mut().sio.gpio.set_oe(1 << 25);
    // Step to trigger resolve_gpio
    sys.step_one();
    assert!(sys.led_on(), "LED should be on after GP25 driven high");
}

#[test]
fn pico_led_off_when_gpio25_low() {
    let mut sys = PicoSystem::new();
    sys.soc_mut().io_bank0.write(0x40014000 + 25 * 8 + 4, 5);
    sys.soc_mut().sio.gpio.set_out(0);
    sys.soc_mut().sio.gpio.set_oe(1 << 25);
    sys.step_one();
    assert!(!sys.led_on(), "LED should be off when GP25 is low");
}

#[test]
fn pico_led_off_when_gpio25_not_output() {
    let mut sys = PicoSystem::new();
    sys.soc_mut().io_bank0.write(0x40014000 + 25 * 8 + 4, 5);
    sys.soc_mut().sio.gpio.set_out(1 << 25);
    sys.soc_mut().sio.gpio.set_oe(0); // OE not set
    sys.step_one();
    assert!(!sys.led_on(), "LED should be off when GP25 OE=0");
}

// --- USB attach tests ---

#[test]
fn pico_usb_detached_initially() {
    let sys = PicoSystem::new();
    assert!(!sys.usb_attached());
}

#[test]
fn pico_usb_attach_sets_gpio24_input_high() {
    let mut sys = PicoSystem::new();
    sys.set_usb_attached(true);
    assert!(sys.usb_attached());
    // GPIO24 input should be high (bit 24 of resolved_gpio input)
    let input = sys.soc().resolved_gpio.input();
    assert!(
        input & (1 << 24) != 0,
        "GPIO24 input should be high when USB attached"
    );
}

#[test]
fn pico_usb_detach_clears_gpio24_input() {
    let mut sys = PicoSystem::new();
    sys.set_usb_attached(true);
    sys.set_usb_attached(false);
    assert!(!sys.usb_attached());
    let input = sys.soc().resolved_gpio.input();
    assert!(
        input & (1 << 24) == 0,
        "GPIO24 input should be low when USB detached"
    );
}

#[test]
fn pico_usb_attach_does_not_clobber_external_gpio() {
    let mut sys = PicoSystem::new();
    // Set external GPIO input on bit 0
    sys.set_gpio_input(1 << 0);
    // Attach USB (sets board GPIO bit 24)
    sys.set_usb_attached(true);
    let input = sys.soc().resolved_gpio.input();
    assert!(
        input & (1 << 0) != 0,
        "external GPIO bit 0 should survive USB attach"
    );
    assert!(input & (1 << 24) != 0, "GPIO24 should be set by USB attach");
}

#[test]
fn pico_external_gpio_does_not_clobber_usb_attach() {
    let mut sys = PicoSystem::new();
    sys.set_usb_attached(true);
    // Set external GPIO input (should not affect board GPIO bit 24)
    sys.set_gpio_input(1 << 5);
    let input = sys.soc().resolved_gpio.input();
    assert!(
        input & (1 << 24) != 0,
        "USB attach (GPIO24) should survive external GPIO set"
    );
    assert!(input & (1 << 5) != 0, "external GPIO bit 5 should be set");
}

// --- BOOTSEL tests ---

#[test]
fn pico_bootsel_not_pressed_initially() {
    let sys = PicoSystem::new();
    assert!(!sys.bootsel_pressed());
}

#[test]
fn pico_bootsel_press_and_release() {
    let mut sys = PicoSystem::new();
    sys.set_bootsel(true);
    assert!(sys.bootsel_pressed());
    sys.set_bootsel(false);
    assert!(!sys.bootsel_pressed());
}
