use mimop_rp_pico::PicoMeta;
use mimop_rp_pico::PicoSystem;
use mimop_rp2040::board::{BoardMeta, PinFunction};
use std::collections::HashSet;

#[test]
fn pico_has_40_pins() {
    assert_eq!(PicoMeta::PIN_MAP.len(), 40);
}

#[test]
fn pico_physical_pins_are_1_through_40() {
    let pins: Vec<u8> = PicoMeta::PIN_MAP.iter().map(|p| p.physical_pin).collect();
    for i in 1..=40u8 {
        assert!(pins.contains(&i), "missing physical pin {i}");
    }
}

#[test]
fn pico_no_duplicate_physical_pins() {
    let mut seen = HashSet::new();
    for mapping in PicoMeta::PIN_MAP {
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
    for mapping in PicoMeta::PIN_MAP {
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
    for mapping in PicoMeta::PIN_MAP {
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
    let has_gp25 = PicoMeta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Gpio(25)));
    assert!(!has_gp25, "GP25 (LED) should not be on the header pin map");
}

#[test]
fn pico_flash_size_2mb() {
    assert_eq!(PicoMeta::FLASH_SIZE, 2 * 1024 * 1024);
}

#[test]
fn pico_name() {
    assert_eq!(PicoMeta::NAME, "Raspberry Pi Pico");
}

#[test]
fn pico_has_ground_pins() {
    let ground_count = PicoMeta::PIN_MAP
        .iter()
        .filter(|p| matches!(p.function, PinFunction::Gnd))
        .count();
    assert_eq!(ground_count, 8);
}

#[test]
fn pico_has_power_pins() {
    let has_3v3 = PicoMeta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Power3v3));
    let has_vsys = PicoMeta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::PowerVsys));
    let has_vbus = PicoMeta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Vbus));
    let has_3v3_en = PicoMeta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Power3v3En));
    assert!(has_3v3, "missing 3.3V power pin");
    assert!(has_3v3_en, "missing 3V3_EN pin");
    assert!(has_vsys, "missing VSYS power pin");
    assert!(has_vbus, "missing VBUS pin");
}

#[test]
fn pico_has_run_pin() {
    let has_run = PicoMeta::PIN_MAP
        .iter()
        .any(|p| matches!(p.function, PinFunction::Run));
    assert!(has_run, "missing RUN pin");
}

#[test]
fn pico_has_adc_pins() {
    let adc_channels: Vec<u8> = PicoMeta::PIN_MAP
        .iter()
        .filter_map(|p| match p.function {
            PinFunction::GpioAdc(_, ch) => Some(ch),
            _ => None,
        })
        .collect();
    assert!(adc_channels.contains(&0));
    assert!(adc_channels.contains(&1));
    assert!(adc_channels.contains(&2));
}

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
    sys.soc_mut().write_io_bank0(0x40014000 + 25 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x010, 1 << 25);
    sys.soc_mut().write_sio(0x020, 1 << 25);
    sys.step_one();
    assert!(sys.led_on(), "LED should be on after GP25 driven high");
}

#[test]
fn pico_led_off_when_gpio25_low() {
    let mut sys = PicoSystem::new();
    sys.soc_mut().write_io_bank0(0x40014000 + 25 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x010, 0);
    sys.soc_mut().write_sio(0x020, 1 << 25);
    sys.step_one();
    assert!(!sys.led_on(), "LED should be off when GP25 is low");
}

#[test]
fn pico_led_off_when_gpio25_not_output() {
    let mut sys = PicoSystem::new();
    sys.soc_mut().write_io_bank0(0x40014000 + 25 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x010, 1 << 25);
    sys.soc_mut().write_sio(0x020, 0);
    sys.step_one();
    assert!(!sys.led_on(), "LED should be off when GP25 OE=0");
}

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
    sys.set_gpio_input(1 << 0);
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
    sys.set_gpio_input(1 << 5);
    let input = sys.soc().resolved_gpio.input();
    assert!(
        input & (1 << 24) != 0,
        "USB attach (GPIO24) should survive external GPIO set"
    );
    assert!(input & (1 << 5) != 0, "external GPIO bit 5 should be set");
}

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

#[test]
fn usb_port_drives_vbus_and_survives_state_restore() {
    use mimop_core::{board_io::BoardInput, state::SaveState};
    let mut board = PicoSystem::new();
    let usb = board.usb().unwrap();
    usb.set_cable(true);
    usb.set_dtr(false);
    usb.send(b"pending");
    assert_ne!(board.soc().resolved_gpio.input() & (1 << 24), 0);
    let state = board.save_state().unwrap();
    let mut restored = PicoSystem::new();
    restored.restore_state(&state).unwrap();
    assert!(restored.usb().unwrap().cable_plugged());
    assert!(state == restored.save_state().unwrap());
    restored.usb().unwrap().set_cable(false);
    assert_eq!(restored.soc().resolved_gpio.input() & (1 << 24), 0);
}
