use super::{BoardProfile, PinFunction, PinMapping};
use crate::system::Rp2040System;

/// Raspberry Pi Pico board profile.
///
/// Fixed wiring:
/// - LED on GP25 (active high)
/// - VBUS sense on GP24 (high when USB connected)
/// - 2MB QSPI flash
/// - 40-pin header
pub struct PicoProfile;

const LED_GPIO: u8 = 25;
const VBUS_SENSE_GPIO: u8 = 24;

impl BoardProfile for PicoProfile {
    const NAME: &'static str = "Raspberry Pi Pico";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    // Pico 40-pin header mapping (from official Pico datasheet).
    // Physical pins 1-40, left side odd (1,3,...,39), right side even (2,4,...,40).
    const PIN_MAP: &'static [PinMapping] = &[
        PinMapping {
            physical_pin: 1,
            function: PinFunction::Gpio(0),
        },
        PinMapping {
            physical_pin: 2,
            function: PinFunction::Gpio(1),
        },
        PinMapping {
            physical_pin: 3,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 4,
            function: PinFunction::Gpio(2),
        },
        PinMapping {
            physical_pin: 5,
            function: PinFunction::Gpio(3),
        },
        PinMapping {
            physical_pin: 6,
            function: PinFunction::Gpio(4),
        },
        PinMapping {
            physical_pin: 7,
            function: PinFunction::Gpio(5),
        },
        PinMapping {
            physical_pin: 8,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 9,
            function: PinFunction::Gpio(6),
        },
        PinMapping {
            physical_pin: 10,
            function: PinFunction::Gpio(7),
        },
        PinMapping {
            physical_pin: 11,
            function: PinFunction::Gpio(8),
        },
        PinMapping {
            physical_pin: 12,
            function: PinFunction::Gpio(9),
        },
        PinMapping {
            physical_pin: 13,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 14,
            function: PinFunction::Gpio(10),
        },
        PinMapping {
            physical_pin: 15,
            function: PinFunction::Gpio(11),
        },
        PinMapping {
            physical_pin: 16,
            function: PinFunction::Gpio(12),
        },
        PinMapping {
            physical_pin: 17,
            function: PinFunction::Gpio(13),
        },
        PinMapping {
            physical_pin: 18,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 19,
            function: PinFunction::Gpio(14),
        },
        PinMapping {
            physical_pin: 20,
            function: PinFunction::Gpio(15),
        },
        PinMapping {
            physical_pin: 21,
            function: PinFunction::Gpio(16),
        },
        PinMapping {
            physical_pin: 22,
            function: PinFunction::Gpio(17),
        },
        PinMapping {
            physical_pin: 23,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 24,
            function: PinFunction::Gpio(18),
        },
        PinMapping {
            physical_pin: 25,
            function: PinFunction::Gpio(19),
        },
        PinMapping {
            physical_pin: 26,
            function: PinFunction::Gpio(20),
        },
        PinMapping {
            physical_pin: 27,
            function: PinFunction::Gpio(21),
        },
        PinMapping {
            physical_pin: 28,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 29,
            function: PinFunction::Gpio(22),
        },
        PinMapping {
            physical_pin: 30,
            function: PinFunction::Run,
        },
        PinMapping {
            physical_pin: 31,
            function: PinFunction::GpioAdc(26, 0),
        },
        PinMapping {
            physical_pin: 32,
            function: PinFunction::GpioAdc(27, 1),
        },
        PinMapping {
            physical_pin: 33,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 34,
            function: PinFunction::GpioAdc(28, 2),
        },
        PinMapping {
            physical_pin: 35,
            function: PinFunction::AdcVref,
        },
        PinMapping {
            physical_pin: 36,
            function: PinFunction::Power3v3,
        },
        PinMapping {
            physical_pin: 37,
            function: PinFunction::Power3v3En,
        },
        PinMapping {
            physical_pin: 38,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 39,
            function: PinFunction::PowerVsys,
        },
        PinMapping {
            physical_pin: 40,
            function: PinFunction::Vbus,
        },
    ];

    fn led_on(system: &Rp2040System) -> bool {
        system.resolved_gpio.is_output_high(LED_GPIO)
    }

    fn apply_usb_attached(system: &mut Rp2040System, attached: bool) {
        let current = system.board_gpio_input;
        let mask = 1u32 << VBUS_SENSE_GPIO;
        let new_value = if attached {
            current | mask
        } else {
            current & !mask
        };
        system.set_board_gpio_input(new_value);
    }
}
