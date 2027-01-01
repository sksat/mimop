//! RP2040 clock selection (§2.15 CLOCKS).

use crate::bus::WriteKind;
use crate::pll::Pll;
use crate::timer::SYS_CLK_HZ;
use crate::xosc::{XOSC_HZ, Xosc};
use std::collections::HashMap;

const CLK_USB_CTRL: u32 = 0x54;
const CLK_USB_DIV: u32 = 0x58;
const USB_DIV_INT: u32 = 3 << 8;

// WAKE_EN1 and SLEEP_EN1 occupy the high word.
pub(crate) mod gate {
    pub const ADC: u64 = 3 << 1;
    pub const DMA: u64 = 1 << 5;
    pub const PIO0: u64 = 1 << 12;
    pub const PIO1: u64 = 1 << 13;
    pub const PWM: u64 = 1 << 17;
    pub const RTC: u64 = 1 << 21;
    pub const TIMER: u64 = 1 << 37;
    pub const UART0: u64 = 3 << 38;
    pub const UART1: u64 = 3 << 40;
    pub const SPI0: u64 = 3 << 24;
    pub const SPI1: u64 = 3 << 26;
    pub const I2C0: u64 = 1 << 6;
    pub const I2C1: u64 = 1 << 7;
    pub const USB: u64 = 3 << 42;
    pub const SERIAL: mimop_rp_common::clock_gates::SerialGates =
        mimop_rp_common::clock_gates::SerialGates {
            spi: [SPI0, SPI1],
            i2c: [I2C0, I2C1],
            usb: USB,
        };
    pub const MODELLED: u64 = ADC
        | DMA
        | PIO0
        | PIO1
        | PWM
        | RTC
        | TIMER
        | UART0
        | UART1
        | SPI0
        | SPI1
        | I2C0
        | I2C1
        | USB;
    pub fn endpoint(address: u32) -> u64 {
        match address & !0x3fff {
            0x4003_c000 => SPI0,
            0x4004_0000 => SPI1,
            0x4004_4000 => I2C0,
            0x4004_8000 => I2C1,
            0x5010_0000 | 0x5011_0000 => USB,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Clocks {
    pub(crate) gpin: [u32; 2],
    pub(crate) asleep: bool,
    pub(crate) off: u64,
    #[serde(with = "mimop::state::sorted_u32_map")]
    registers: HashMap<u32, u32>,
}

impl Clocks {
    pub(crate) fn unsupported_gate(&self, offset: u32) -> bool {
        let disabled = !self.read(offset);
        match offset {
            0xa0 | 0xa8 => disabled & !(gate::MODELLED as u32) != 0,
            0xa4 | 0xac => disabled & 0x7fff & !((gate::MODELLED >> 32) as u32) != 0,
            _ => false,
        }
    }
    pub(crate) fn select(&mut self, asleep: bool) {
        self.asleep = asleep;
        self.off =
            gate::MODELLED & !(u64::from(self.read(0xb0)) | u64::from(self.read(0xb4)) << 32);
    }
    pub fn new() -> Self {
        Self::default()
    }
    pub fn contains(addr: u32) -> bool {
        (0x4000_8000..0x4000_9000).contains(&addr)
    }
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0xb0 | 0xb4 => self.read(offset - if self.asleep { 8 } else { 16 }),
            0xa0 | 0xa8 => self.registers.get(&offset).copied().unwrap_or(u32::MAX),
            0xa4 | 0xac => self.registers.get(&offset).copied().unwrap_or(0x7fff) & 0x7fff,
            0x70 | CLK_USB_DIV => self.registers.get(&offset).copied().unwrap_or(1 << 8),
            0x38 => 1 << (self.read(0x30) & 3),
            0x44 => 1 << (self.read(0x3c) & 1),
            0x08 | 0x14 | 0x20 | 0x2c | 0x50 | 0x5c | 0x68 | 0x74 => 1,
            _ => self.registers.get(&offset).copied().unwrap_or(0),
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        if matches!(
            offset,
            0x08 | 0x14 | 0x20 | 0x2c | 0x38 | 0x44 | 0x50 | 0x5c | 0x68 | 0x74 | 0xb0 | 0xb4
        ) {
            return;
        }
        let mask = match offset {
            CLK_USB_DIV => USB_DIV_INT,
            CLK_USB_CTRL => (1 << 20) | (3 << 16) | (3 << 10) | (7 << 5),
            _ => u32::MAX,
        };
        self.registers
            .insert(offset, kind.apply(self.read(offset), value) & mask);
        if (0xa0..=0xac).contains(&offset) {
            self.select(self.asleep);
        }
    }
    pub(crate) fn usb_48mhz(&self, sys: &Pll, usb: &Pll, stable: bool) -> bool {
        const ENABLE: u32 = 1 << 11;
        const KILL: u32 = 1 << 10;
        let ctrl = self.read(CLK_USB_CTRL);
        if ctrl & (ENABLE | KILL) != ENABLE {
            return false;
        }
        let source = match (ctrl >> 5) & 7 {
            0 => usb.output_hz(stable),
            1 => sys.output_hz(stable),
            i @ (4 | 5) => Some(u64::from(self.gpin[(i - 4) as usize])),
            _ => return false,
        };
        let div = match (self.read(CLK_USB_DIV) >> 8) & 3 {
            0 => 65536,
            n => n,
        };
        source == Some(48_000_000 * u64::from(div))
    }
    pub fn clk_peri_hz(&self, pll_sys: &Pll, pll_usb: &Pll, xosc: &Xosc, now: u64) -> Option<u64> {
        let ctrl = self.read(0x48);
        if ctrl & (1 << 11) == 0 {
            return None;
        }
        match (ctrl >> 5) & 7 {
            0 => Some(SYS_CLK_HZ),
            1 => pll_sys.output_hz(xosc.stable(now)),
            2 => pll_usb.output_hz(xosc.stable(now)),
            i @ (5 | 6) => Some(u64::from(self.gpin[(i - 5) as usize])).filter(|v| *v != 0),
            4 if xosc.stable(now) => Some(XOSC_HZ),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_ref_and_sys_have_glitchless_selected() {
        let mut c = Clocks::new();
        c.write(0x30, 2, WriteKind::Normal);
        c.write(0x3c, 1, WriteKind::Normal);
        c.write(0x48, (1 << 11) | (2 << 5), WriteKind::Normal);
        assert_eq!((c.read(0x38), c.read(0x44), c.read(0x50)), (4, 2, 1));
        assert_eq!(
            c.clk_peri_hz(
                &Pll::new(0x4002_8000),
                &Pll::new(0x4002_c000),
                &Xosc::new(),
                0
            ),
            None
        );
        c.write(0x48, 1 << 11, WriteKind::Normal);
        assert_eq!(
            c.clk_peri_hz(
                &Pll::new(0x4002_8000),
                &Pll::new(0x4002_c000),
                &Xosc::new(),
                0
            ),
            Some(SYS_CLK_HZ)
        );
    }
}

// RP2040 §2.15 WAKE_EN and SLEEP_EN, §2.11.2 clock gates.
#[test]
fn serial_gates_are_modelled() {
    let mut c = Clocks::new();
    for (offset, mask) in [(0xa8, 0x0f00_00c0), (0xac, 0xc00)] {
        c.write(offset, mask, WriteKind::Clr);
        assert!(!c.unsupported_gate(offset));
        assert_eq!(c.off, 0);
    }
    c.select(true);
    assert_eq!(c.off, 0xc00_0f00_00c0);
}

// RP2040 §2.15 Tables 227 and 230.
#[test]
fn gpin_muxes() {
    let mut c = Clocks::new();
    c.gpin = [24_000_000, 48_000_000];
    let pll = Pll::new(0x4002_8000);
    c.write(0x48, 0x800 | (5 << 5), WriteKind::Normal);
    assert_eq!(c.clk_peri_hz(&pll, &pll, &Xosc::new(), 0), Some(24_000_000));
    c.write(0x54, 0x800 | (5 << 5), WriteKind::Normal);
    assert!(c.usb_48mhz(&pll, &pll, false));
}
