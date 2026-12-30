//! RP2040 clock selection (§2.15 CLOCKS).

use crate::bus::WriteKind;
use crate::pll::Pll;
use crate::timer::SYS_CLK_HZ;
use crate::xosc::{XOSC_HZ, Xosc};
use std::collections::HashMap;

const CLK_USB_CTRL: u32 = 0x54;
const CLK_USB_DIV: u32 = 0x58;
const USB_DIV_INT: u32 = 3 << 8;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Clocks {
    pub(crate) gpin: [u32; 2],
    pub(crate) asleep: bool,
    pub(crate) off: u64,
    #[serde(with = "mimop::state::sorted_u32_map")]
    registers: HashMap<u32, u32>,
}

impl Clocks {
    pub(crate) fn select(&mut self, asleep: bool) {
        self.asleep = asleep;
        self.off = (!self.read(0xb0)) as u64 | (((!self.read(0xb4) & 0x7fff) as u64) << 32);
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
            0x08 | 0x14 | 0x20 | 0x2c | 0x38 | 0x44 | 0x50 | 0x5c | 0x68 | 0x74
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
            0 => usb,
            1 => sys,
            _ => return false,
        };
        let div = match (self.read(CLK_USB_DIV) >> 8) & 3 {
            0 => 65536,
            n => n,
        };
        source.output_hz(stable) == Some(48_000_000 * u64::from(div))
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
