//! Functions that a pin can carry (nRF52840 PS v1.1 §7.1) and the ones that
//! firmware connected. Pins count from P0.00 through P1.15.
use super::*;
use mimop::board_io::PinFunction;

/// Every pin can carry these: the peripherals select their pins with PSEL
/// registers. An instance number would multiply the list, so it is left out.
const ROUTABLE: [&str; 17] = [
    "GPIOTE", "UART_TXD", "UART_RXD", "UART_RTS", "UART_CTS", "SPI_SCK", "SPI_MOSI", "SPI_MISO",
    "SPI_CSN", "SPI_DCX", "TWI_SCL", "TWI_SDA", "PWM", "QDEC", "I2S", "PDM", "QSPI",
];
const RESET_PIN: u8 = 18;
const NFCPINS: usize = 0x20c / 4;

fn analog_input(pin: u8) -> Option<u8> {
    match pin {
        2..=5 => Some(pin - 2),
        28..=31 => Some(pin - 24),
        _ => None,
    }
}

/// The function that belongs to this pin alone.
fn dedicated(pin: u8) -> Option<&'static str> {
    const ANALOG: [&str; 8] = [
        "AIN0", "AIN1", "AIN2", "AIN3", "AIN4", "AIN5", "AIN6", "AIN7",
    ];
    analog_input(pin)
        .map(|input| ANALOG[usize::from(input)])
        .or(match pin {
            0 => Some("XL1"),
            1 => Some("XL2"),
            7 => Some("TRACECLK"),
            9 => Some("NFC1"),
            10 => Some("NFC2"),
            11 => Some("TRACEDATA2"),
            12 => Some("TRACEDATA1"),
            RESET_PIN => Some("nRESET"),
            32 => Some("TRACEDATA0"),
            41 => Some("TRACEDATA3"),
            _ => None,
        })
}

fn names(pin: u8) -> impl Iterator<Item = &'static str> {
    ["GPIO"]
        .into_iter()
        .chain(dedicated(pin))
        .chain((pin == 32).then_some("SWO"))
        .chain(ROUTABLE)
}

pub(crate) fn functions(pin: u8) -> Vec<PinFunction> {
    names(pin).map(|name| PinFunction::new([name])).collect()
}

impl Bus {
    /// Entries of [`functions`] that enabled peripherals use, or GPIO.
    pub(crate) fn selected_functions(&self, pin: u8) -> u32 {
        match (self.clock.trace >> 16, pin) {
            (1, 32) => return 4,
            (2, 7 | 11 | 12 | 32 | 41) => return 2,
            _ => {}
        }
        let mut connected = Vec::new();
        let mut add = |name: &'static str, at: u32| {
            if at == u32::from(pin) {
                connected.push(name);
            }
        };
        for uart in self.uart.iter().filter(|uart| uart.mode != 0) {
            for (name, at) in ["UART_RTS", "UART_TXD", "UART_CTS", "UART_RXD"]
                .into_iter()
                .zip(uart.pins)
            {
                add(name, at);
            }
        }
        for master in self.master.iter() {
            let [a, b, c] = master.pins;
            match master.mode {
                // SPIS.PSEL puts MISO before MOSI, opposite to SPI and SPIM.
                2 => {
                    add("SPI_SCK", a);
                    add("SPI_MISO", b);
                    add("SPI_MOSI", c);
                    add("SPI_CSN", master.csn);
                }
                1 | 7 => {
                    add("SPI_SCK", a);
                    add("SPI_MOSI", b);
                    add("SPI_MISO", c);
                    let [csn, dcx] = master.control_pins();
                    add("SPI_CSN", csn);
                    add("SPI_DCX", dcx);
                }
                5 | 6 | 9 => {
                    add("TWI_SCL", a);
                    add("TWI_SDA", b);
                }
                _ => {}
            }
        }
        let bit = 1u64 << pin;
        for (name, pins) in [
            ("GPIOTE", self.gpiote.pins()),
            ("PWM", self.pwm.iter().fold(0, |all, pwm| all | pwm.pins())),
            ("QDEC", self.qdec.pins()),
            ("I2S", self.i2s.pins()),
            ("PDM", self.pdm.pins()),
            ("QSPI", self.qspi.pins()),
        ] {
            if pins & bit != 0 {
                connected.push(name);
            }
        }
        let analog = self.adc.inputs() | self.comp.pins();
        let taken = match pin {
            9 | 10 => self.uicr[NFCPINS] & 1 != 0,
            RESET_PIN => self.reset_pin,
            _ => analog_input(pin).is_some_and(|input| analog >> input & 1 != 0),
        };
        if taken {
            connected.extend(dedicated(pin));
        }
        if connected.is_empty() {
            return 1;
        }
        names(pin)
            .enumerate()
            .filter(|(_, name)| connected.contains(name))
            .fold(0, |mask, (index, _)| mask | 1 << index)
    }
}

/// Pins of PSEL registers, without the disconnected ones.
pub(super) fn pin_mask(psel: impl IntoIterator<Item = u32>) -> u64 {
    psel.into_iter()
        .filter(|&pin| pin < 48)
        .fold(0, |mask, pin| mask | 1 << pin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_follows_psel_and_enable() {
        let names = |bus: &Bus, pin| {
            let mask = bus.selected_functions(pin);
            functions(pin)
                .into_iter()
                .enumerate()
                .filter(|(index, _)| mask >> index & 1 != 0)
                .map(|(_, function)| function.signals.join("/"))
                .collect::<Vec<_>>()
        };
        assert!((0..48).all(|pin| functions(pin).len() <= 32));
        let mut bus = Bus::default();
        let write = |bus: &mut Bus, address, value| bus.write32(&(), address, value).unwrap();
        // PS §§6.15.6, 6.19.10.10. Disable returns the selected pads to GPIO.
        for (base, offset, name) in [(PDM, 0x540, "PDM"), (QSPI, 0x524, "QSPI")] {
            write(&mut bus, base + offset, 42);
            assert_eq!(names(&bus, 42), ["GPIO"]);
            write(&mut bus, base + 0x500, 1);
            assert_eq!(names(&bus, 42), [name]);
            write(&mut bus, base + 0x500, 0);
            assert_eq!(names(&bus, 42), ["GPIO"]);
        }
        // UARTE0: TXD on P0.06, RXD on P0.08.
        write(&mut bus, 0x4000_250c, 6);
        write(&mut bus, 0x4000_2514, 8);
        assert_eq!(names(&bus, 6), ["GPIO"]);
        write(&mut bus, 0x4000_2500, 8);
        assert_eq!(names(&bus, 6), ["UART_TXD"]);
        assert_eq!(names(&bus, 8), ["UART_RXD"]);
        // SPIS1 and SPIM2 order their data pins differently.
        for (base, mode) in [(0x4000_4000, 2), (0x4002_3000, 7)] {
            let first = if mode == 2 { 33 } else { 36 };
            for (offset, pin) in [(0x508, first), (0x50c, first + 1), (0x510, first + 2)] {
                write(&mut bus, base + offset, pin);
            }
            write(&mut bus, base + 0x500, mode);
        }
        assert_eq!(names(&bus, 34), ["SPI_MISO"]);
        assert_eq!(names(&bus, 37), ["SPI_MOSI"]);
        // PWM0 channel 0 on P0.13, SAADC channel 0 on AIN1 (P0.03).
        write(&mut bus, 0x4001_c560, 13);
        write(&mut bus, 0x4001_c500, 1);
        assert_eq!(names(&bus, 13), ["PWM"]);
        write(&mut bus, 0x4000_7510, 2);
        write(&mut bus, 0x4000_7500, 1);
        assert_eq!(names(&bus, 3), ["AIN1"]);
        // UICR.NFCPINS keeps the antenna pins until firmware clears it.
        assert_eq!(names(&bus, 9), ["NFC1"]);
        assert_eq!(names(&bus, 18), ["GPIO"]);
    }
}
