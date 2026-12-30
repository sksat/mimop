//! xiao-rp2350 board profile.
pub use mimop_core::time::Tick;
pub use mimop_rp2350 as rp2350;
pub use rp2350::board::DEFAULT_VARIANT;
use rp2350::{Board, Wiring};
pub struct XiaoRp2350Wiring;
pub type XiaoRp2350 = Board<XiaoRp2350Wiring>;
use mimop_core::board::{BoardMeta, PinFunction, PinMapping};
pub struct XiaoRp2350Meta;

impl BoardMeta for XiaoRp2350Meta {
    const NAME: &'static str = "Seeeduino XIAO RP2350";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    /// XIAO RP2350 14-pin header mapping. Physical pins 1-14: D0-D10 (GPIO),
    /// then 3V3, GND, 5V — the same physical layout as the XIAO RP2040, but
    /// with an RP2350-specific GPIO assignment for D3 (GPIO5, no ADC).
    ///
    /// Onboard-only nets (GP25 user LED, GP22/GP23 WS2812) are deliberately
    /// absent: this map describes what a user can wire to.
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
            function: PinFunction::Gpio(5),
        }, // D3 (digital only — RP2350 ADC is GPIO26-29)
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
impl Wiring for XiaoRp2350Wiring {
    const ID: &'static str = "xiao-rp2350";
    type Adc = [Option<u32>; 3];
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
        match XiaoRp2350Meta::PIN_MAP[index].function {
            PinFunction::Gpio(pin) | PinFunction::GpioAdc(pin, _) => Some(pin),
            _ => None,
        }
    }
    const PIXEL: Option<(u8, u8)> = Some((23, 22));
    const ACTIVE_LOW: bool = true;
}
#[cfg(test)]
use mimop_core::board::{Board as BoardTrait, LedStates};
#[cfg(test)]
use rp2350::system::ArchSel;

#[cfg(test)]
mod state;
#[cfg(test)]
include!("lib_tests.rs");
