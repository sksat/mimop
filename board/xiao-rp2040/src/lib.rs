//! xiao-rp2040 board profile.
pub use mimop_core::time::Tick;
pub use mimop_rp2040 as rp2040;
pub use rp2040::board::DEFAULT_VARIANT;
use rp2040::{Board, Wiring};
pub struct XiaoRp2040Wiring;
pub type XiaoRp2040System = Board<XiaoRp2040Wiring>;
use mimop_core::board::{BoardMeta, PinFunction, PinMapping};
pub use rp2040::board::ComponentError as XiaoRp2040ComponentError;
pub struct XiaoRp2040Meta;

impl BoardMeta for XiaoRp2040Meta {
    const NAME: &'static str = "Seeeduino XIAO RP2040";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    // XIAO RP2040 14-pin header mapping (from Seeed Studio wiki/schematic).
    // Physical pins 1-14: D0-D10 (GPIO), then 3V3, GND, 5V.
    const PIN_MAP: &'static [PinMapping] = &[
        PinMapping {
            physical_pin: 1,
            function: PinFunction::GpioAdc(26, 0),
        }, // D0/A0
        PinMapping {
            physical_pin: 2,
            function: PinFunction::GpioAdc(27, 1),
        }, // D1/A1
        PinMapping {
            physical_pin: 3,
            function: PinFunction::GpioAdc(28, 2),
        }, // D2/A2
        PinMapping {
            physical_pin: 4,
            function: PinFunction::GpioAdc(29, 3),
        }, // D3/A3
        PinMapping {
            physical_pin: 5,
            function: PinFunction::Gpio(6),
        }, // D4/SDA
        PinMapping {
            physical_pin: 6,
            function: PinFunction::Gpio(7),
        }, // D5/SCL
        PinMapping {
            physical_pin: 7,
            function: PinFunction::Gpio(0),
        }, // D6/TX
        PinMapping {
            physical_pin: 8,
            function: PinFunction::Gpio(1),
        }, // D7/RX
        PinMapping {
            physical_pin: 9,
            function: PinFunction::Gpio(2),
        }, // D8/SCK
        PinMapping {
            physical_pin: 10,
            function: PinFunction::Gpio(4),
        }, // D9/MISO
        PinMapping {
            physical_pin: 11,
            function: PinFunction::Gpio(3),
        }, // D10/MOSI
        PinMapping {
            physical_pin: 12,
            function: PinFunction::Power3v3,
        },
        PinMapping {
            physical_pin: 13,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 14,
            function: PinFunction::Vbus,
        }, // 5V (USB VBUS)
    ];
}
impl Wiring for XiaoRp2040Wiring {
    const ID: &'static str = "xiao-rp2040";
    fn pin_by_name(name: &str) -> Option<u8> {
        if let Some(pin) = mimop_core::board_io::default_pin_by_name(name) {
            return (pin < 30).then_some(pin);
        }
        let n = name.trim().to_ascii_lowercase();
        let index = n
            .strip_prefix('d')
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|i| *i < 11)
            .or_else(|| {
                n.strip_prefix('a')
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|i| *i < 4)
            })?;
        match XiaoRp2040Meta::PIN_MAP[index].function {
            PinFunction::Gpio(pin) | PinFunction::GpioAdc(pin, _) => Some(pin),
            _ => None,
        }
    }
    const PIXEL: Option<(u8, u8)> = Some((11, 12));
    const RGB: Option<[u8; 3]> = Some([17, 16, 25]);
}

#[cfg(test)]
mod state;
#[cfg(test)]
include!("lib_tests.rs");
