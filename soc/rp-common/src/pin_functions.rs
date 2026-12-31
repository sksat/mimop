//! Names of the functions that `IO_BANK0` can connect to each pin
//! (RP2040 datasheet section 1.4.3, RP2350 datasheet section 1.2.3).

use mimop::board_io::PinFunction;

/// Functions of an RP2040 pin, paired with their FUNCSEL values.
pub fn rp2040(pin: u8) -> Vec<(u8, String)> {
    let mut functions = common(pin);
    functions.extend(match pin {
        20 => Some((8, "CLOCK GPIN0".into())),
        22 => Some((8, "CLOCK GPIN1".into())),
        21 => Some((8, "CLOCK GPOUT0".into())),
        23..=25 => Some((8, format!("CLOCK GPOUT{}", pin - 22))),
        _ => None,
    });
    functions.push((9, usb(pin)));
    functions
}

/// Functions of an RP2350 pin, paired with their FUNCSEL values.
pub fn rp2350(pin: u8) -> Vec<(u8, String)> {
    let mut functions = Vec::new();
    if (12..20).contains(&pin) {
        functions.push((0, "HSTX".into()));
    }
    functions.extend(common(pin));
    functions.push((8, "PIO2".into()));
    functions.extend(match pin {
        0 | 8 | 19 | 47 => Some((9, "QMI CS1n".into())),
        1 => Some((9, "TRACECLK".into())),
        2..=5 => Some((9, format!("TRACEDATA{}", pin - 2))),
        12 | 20 => Some((9, "CLOCK GPIN0".into())),
        14 | 22 => Some((9, "CLOCK GPIN1".into())),
        13 | 21 => Some((9, "CLOCK GPOUT0".into())),
        15 | 23 => Some((9, "CLOCK GPOUT1".into())),
        24 | 25 => Some((9, format!("CLOCK GPOUT{}", pin - 22))),
        _ => None,
    });
    functions.push((10, usb(pin)));
    if pin % 4 >= 2 {
        let signal = ["TX", "RX"][usize::from(pin % 2)];
        functions.push((11, format!("UART{} {signal}", uart(pin))));
    }
    functions
}

/// Names without their FUNCSEL values, in the form boards report.
pub fn names(functions: Vec<(u8, String)>) -> Vec<PinFunction> {
    functions
        .into_iter()
        .map(|(_, name)| PinFunction::new([name]))
        .collect()
}

/// Bit mask of the entry selected by `funcsel`; 0 for NULL and reserved values.
pub fn selected(functions: &[(u8, String)], funcsel: u8) -> u32 {
    functions
        .iter()
        .position(|&(value, _)| value == funcsel)
        .map_or(0, |index| 1 << index)
}

fn common(pin: u8) -> Vec<(u8, String)> {
    let signal = usize::from(pin % 4);
    let slice = if pin < 32 {
        pin / 2 % 8
    } else {
        8 + pin / 2 % 4
    };
    vec![
        (
            1,
            format!("SPI{} {}", pin / 8 % 2, ["RX", "CSn", "SCK", "TX"][signal]),
        ),
        (
            2,
            format!("UART{} {}", uart(pin), ["TX", "RX", "CTS", "RTS"][signal]),
        ),
        (
            3,
            format!(
                "I2C{} {}",
                pin / 2 % 2,
                ["SDA", "SCL"][usize::from(pin % 2)]
            ),
        ),
        (
            4,
            format!("PWM{slice} {}", ["A", "B"][usize::from(pin % 2)]),
        ),
        (5, "SIO".into()),
        (6, "PIO0".into()),
        (7, "PIO1".into()),
    ]
}

fn uart(pin: u8) -> u8 {
    (pin + 4) / 8 % 2
}

fn usb(pin: u8) -> String {
    ["USB OVCUR DET", "USB VBUS DET", "USB VBUS EN"][usize::from(pin % 3)].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rewrites a name of the pico-sdk register header as the datasheet spells it.
    fn datasheet_name(sdk: &str) -> Option<String> {
        let last = |s: &str| s.rsplit('_').next().unwrap().to_owned();
        Some(match sdk {
            "XIP_SS_N_1" => "QMI CS1n".into(),
            "CORESIGHT_TRACECLK" => "TRACECLK".into(),
            "USB_MUXING_OVERCURR_DETECT" => "USB OVCUR DET".into(),
            "USB_MUXING_VBUS_DETECT" => "USB VBUS DET".into(),
            "USB_MUXING_VBUS_EN" => "USB VBUS EN".into(),
            // The datasheets leave out these functions.
            s if s == "NULL" || s.starts_with("JTAG_") || s.starts_with("USB_MUXING_") => {
                return None;
            }
            s if s.starts_with("PWM_") => format!("PWM{} {}", last(s), &s[4..5]),
            s if s.starts_with("SIO_") => "SIO".into(),
            s if s.starts_with("PIO") => s[..4].into(),
            s if s.starts_with("HSTX_") => "HSTX".into(),
            s if s.starts_with("CORESIGHT_TRACEDATA_") => format!("TRACEDATA{}", last(s)),
            s if s.starts_with("CLOCKS_") => {
                format!("CLOCK {}{}", s.split('_').nth(1).unwrap(), last(s))
            }
            s => s
                .replace("_SS_N", " CSn")
                .replace("_SCLK", " SCK")
                .replacen('_', " ", 1),
        })
    }

    fn check(header: &str, pins: u8, functions: fn(u8) -> Vec<(u8, String)>) {
        let path = format!(
            "{}/../../third_party/pico-sdk/src/{header}/hardware_regs/include/hardware/regs/io_bank0.h",
            env!("CARGO_MANIFEST_DIR")
        );
        let Ok(text) = std::fs::read_to_string(path) else {
            eprintln!("skipped: the pico-sdk submodule is not checked out");
            return;
        };
        let mut expected = vec![Vec::new(); usize::from(pins)];
        for line in text.lines() {
            let Some((pin, rest)) = line
                .strip_prefix("#define IO_BANK0_GPIO")
                .and_then(|l| l.split_once("_CTRL_FUNCSEL_VALUE_"))
            else {
                continue;
            };
            let (name, value) = rest.split_once(" _u(0x").unwrap();
            if let Some(name) = datasheet_name(name) {
                let value = u8::from_str_radix(value.trim_end_matches(')'), 16).unwrap();
                expected[pin.parse::<usize>().unwrap()].push((value, name));
            }
        }
        for pin in 0..pins {
            assert_eq!(functions(pin), expected[usize::from(pin)], "GPIO{pin}");
        }
    }

    #[test]
    fn names_match_the_sdk_register_headers() {
        check("rp2040", 30, rp2040);
        check("rp2350", 48, rp2350);
    }

    #[test]
    fn selection_ignores_null_and_reserved_values() {
        let functions = rp2040(0);
        assert_eq!(selected(&functions, 5), 1 << 4);
        assert_eq!(selected(&functions, 8), 0);
        assert_eq!(selected(&functions, 9), 1 << 7);
        assert_eq!(selected(&functions, 0x1f), 0);
    }
}
