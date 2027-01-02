//! Alternate port functions (ATmega328P datasheet section 14.3).

use crate::system::Atmega328pSystem;
use mimop::board_io::PinFunction;

/// Functions of PB0-PB7, PC0-PC6 and PD0-PD7, without the GPIO function.
/// The pin change interrupts are left out: every pin has one.
/// Pads 23 and 24, ADC6 and ADC7, have no port.
const PORTS: u8 = 23;
static FUNCTIONS: [&[&str]; 25] = [
    &["ICP1", "CLKO"],
    &["OC1A"],
    &["OC1B", "SS"],
    &["OC2A", "MOSI"],
    &["MISO"],
    &["SCK"],
    &["XTAL1 / TOSC1"],
    &["XTAL2 / TOSC2"],
    &["ADC0"],
    &["ADC1"],
    &["ADC2"],
    &["ADC3"],
    &["ADC4", "SDA"],
    &["ADC5", "SCL"],
    &["RESET"],
    &["RXD"],
    &["TXD"],
    &["INT0"],
    &["INT1", "OC2B"],
    &["XCK", "T0"],
    &["OC0B", "T1"],
    &["OC0A", "AIN0"],
    &["AIN1"],
    &["ADC6"],
    &["ADC7"],
];

pub(crate) fn functions(pin: u8) -> Vec<PinFunction> {
    let Some(names) = FUNCTIONS.get(usize::from(pin)) else {
        return Vec::new();
    };
    (pin < PORTS)
        .then_some(&"GPIO")
        .into_iter()
        .chain(names.iter())
        .map(|name| PinFunction::new(name.split(" / ")))
        .collect()
}

/// There is no multiplexer: a function takes the pin while its peripheral is
/// enabled. Functions that leave the port logic connected are selected in
/// addition to GPIO.
pub(crate) fn selected(system: &Atmega328pSystem, pin: u8) -> u32 {
    let Some(names) = FUNCTIONS.get(usize::from(pin)) else {
        return 0;
    };
    if pin >= PORTS {
        return active(system, names[0]).into();
    }
    let mut mask = 0;
    let mut gpio = true;
    for (index, name) in names.iter().enumerate() {
        if active(system, name) {
            mask |= 2 << index;
            gpio &= shares_port(name);
        }
    }
    mask | u32::from(gpio)
}

fn shares_port(name: &str) -> bool {
    name.starts_with("ADC")
        || name.starts_with("AIN")
        || name.starts_with("INT")
        || matches!(name, "T0" | "T1")
}

fn active(system: &Atmega328pSystem, name: &str) -> bool {
    let fuses = system.flash_controller.fuses;
    let clock = fuses.low & 15;
    let compare = |pins: (u8, u8), channel: u8| pins.0 & channel != 0;
    match name {
        "OC0A" => compare(system.timer0.pins(), 1),
        "OC0B" => compare(system.timer0.pins(), 2),
        "OC1A" => compare(system.timer1.pins(), 1),
        "OC1B" => compare(system.timer1.pins(), 2),
        "OC2A" => compare(system.timer2.pins(), 1),
        "OC2B" => compare(system.timer2.pins(), 2),
        "T0" => system.timer0.tccrb & 6 == 6,
        "T1" => system.timer1.tccrb & 6 == 6,
        "MOSI" | "MISO" | "SCK" => system.spi.is_enabled(),
        // A master leaves SS to the port.
        "SS" => system.spi.is_enabled() && !system.spi.is_master(),
        "SDA" | "SCL" => system.twi.enabled(),
        "RXD" => system.usart0.receiver_enabled(),
        "TXD" => system.usart0.transmitter_enabled(),
        "XCK" => system.usart0.uses_clock(),
        "INT0" => system.extint.enabled(0),
        "INT1" => system.extint.enabled(1),
        "AIN0" => system.ac.uses_input(0),
        // The ADC multiplexer can replace AIN1.
        "AIN1" => {
            let multiplexed = system.adc.acme() && system.adc.converting_channel().is_none();
            system.ac.uses_input(1) && !multiplexed
        }
        // CKOUT and RSTDISBL are active low. CKSEL 2 and 3 are the internal
        // oscillators, and 0 is an external clock on XTAL1.
        "CLKO" => fuses.low & 0x40 == 0,
        "RESET" => fuses.high & 0x80 != 0,
        "XTAL1 / TOSC1" => !matches!(clock, 2 | 3) || system.timer2.asynchronous(),
        "XTAL2 / TOSC2" => !matches!(clock, 0 | 2 | 3) || system.timer2.asynchronous(),
        _ => name
            .strip_prefix("ADC")
            .is_some_and(|channel| system.adc.converting_channel() == channel.parse().ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(system: &Atmega328pSystem, pin: u8) -> Vec<String> {
        let mask = selected(system, pin);
        functions(pin)
            .iter()
            .enumerate()
            .filter(|(index, _)| mask >> index & 1 != 0)
            .map(|(_, function)| function.signals.join("/"))
            .collect()
    }

    #[test]
    fn reset_state_leaves_the_ports_to_gpio() {
        let system = Atmega328pSystem::new();
        for pin in 0..23 {
            let expected = match pin {
                6 => "XTAL1/TOSC1",
                7 => "XTAL2/TOSC2",
                14 => "RESET",
                _ => "GPIO",
            };
            assert_eq!(names(&system, pin), [expected], "pin {pin}");
        }
        assert_eq!(selected(&system, 25), 0);
        assert!(functions(25).is_empty());
    }

    #[test]
    fn analog_only_pads_have_no_gpio_function() {
        let mut system = Atmega328pSystem::new();
        assert_eq!(functions(23).len(), 1);
        assert_eq!(selected(&system, 24), 0);
        system.adc.io_write(0x7C, 7);
        system.adc.io_write(0x7A, 1 << 7);
        assert_eq!(names(&system, 24), ["ADC7"]);
        assert_eq!(selected(&system, 23), 0);
    }

    #[test]
    fn enabled_peripherals_take_their_pins() {
        let mut system = Atmega328pSystem::new();
        system.usart0.io_write(0xc1, 0x18); // UCSR0B: RXEN0, TXEN0
        system.twi.io_write(0xbc, 0x04); // TWCR: TWEN
        system.spi.io_write(0x4c, 0x50); // SPCR: SPE, MSTR
        system.timer0.tccra = 0x23; // COM0B1, fast PWM
        system.extint.io_write(0x3d, 0x01); // EIMSK: INT0
        system.adc.io_write(0x7c, 0x42); // ADMUX: ADC2
        system.adc.io_write(0x7a, 0x80); // ADCSRA: ADEN
        system.ac.io_write(0x50, 0x08); // ACSR: ACIE
        for (pin, expected) in [
            (15, &["RXD"][..]),
            (16, &["TXD"]),
            (12, &["SDA"]),
            (3, &["MOSI"]),
            // An SPI master leaves SS to the port.
            (2, &["GPIO"]),
            (20, &["OC0B"]),
            (17, &["GPIO", "INT0"]),
            (10, &["GPIO", "ADC2"]),
            (21, &["GPIO", "AIN0"]),
            (22, &["GPIO", "AIN1"]),
        ] {
            assert_eq!(names(&system, pin), expected, "pin {pin}");
        }
        assert_eq!(names(&system, 9), ["GPIO"]);
    }
}
