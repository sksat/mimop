//! RP2040 clock selection (§2.15 CLOCKS).

use crate::bus::WriteKind;
use crate::pll::Pll;
use crate::timer::SYS_CLK_HZ;
use crate::xosc::{XOSC_HZ, Xosc};
use std::collections::HashMap;

const CLK_USB_CTRL: u32 = 0x54;
const CLK_USB_DIV: u32 = 0x58;
const USB_DIV_INT: u32 = 3 << 8;

// WAKE_EN1 and SLEEP_EN1 occupy the high word. Where a block has a system clock and
// a function clock, its constant covers both and either one pauses its work.
pub(crate) mod gate {
    pub const ADC: u64 = 3 << 1;
    pub const DMA: u64 = 1 << 5;
    pub const PIO0: u64 = 1 << 12;
    pub const PIO1: u64 = 1 << 13;
    pub const PWM: u64 = 1 << 17;
    /// The counter and its alarm run from clk_rtc alone.
    pub const RTC: u64 = 1 << 21;
    pub const WATCHDOG: u64 = 1 << 44;
    pub const BUSFABRIC: u64 = 1 << 4;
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
    /// Blocks whose absence can also stop an instruction fetch or a quiet bus access.
    pub const INFRA: u64 = BUSFABRIC
        | 1 << 0
        | 1 << 3
        | 1 << 8
        | 1 << 10
        | 1 << 11
        | 1 << 14
        | 1 << 15
        | 1 << 16
        | 1 << 18
        | 1 << 19
        | 1 << 20
        | 1 << 23
        | 1 << 28
        | 1 << 29
        | 1 << 30
        | 1 << 31
        | 1 << 32
        | 1 << 33
        | 1 << 34
        | 1 << 35
        | 1 << 36
        | 1 << 45
        | 1 << 46;
    /// The PSM stages before the processors, in chain order, as clock gates.
    pub const STAGES: [u8; 15] = [20, 46, 0, 18, 4, 19, 28, 29, 30, 31, 32, 33, 45, 10, 23];
    #[cold]
    pub fn infra(address: u32) -> u64 {
        let bit = match address >> 28 {
            0 => 19,
            1 => 45,
            2 => match mimop_rp_common::busctrl::sram_bank::<false>(address) {
                Some(b) => 28 + b,
                None => return BUSFABRIC,
            },
            // The processors reach SIO without the fabric (§2.1).
            13 => return 1 << 23,
            14 => return 0,
            _ => match address & !0x3fff {
                0x40000000 => 35,
                0x40004000 => 34,
                0x40008000 => 0,
                0x4000c000 => 18,
                0x40010000 => 16,
                0x40014000 => 8,
                0x40018000 => 8,
                0x4001c000 => 11,
                0x40020000 => 11,
                0x40024000 => 46,
                0x40028000 => 14,
                0x4002c000 => 15,
                0x40030000 => 3,
                0x40060000 => 20,
                0x40064000 => 10,
                0x4006c000 => 36,
                0x50400000 => 45,
                _ => return BUSFABRIC,
            },
        };
        1 << bit | BUSFABRIC
    }
    /// The system clock behind a peripheral's registers.
    #[cold]
    pub fn endpoint(address: u32) -> u64 {
        let bit = match address & !0x3fff {
            0x4003_4000 => 39,
            0x4003_8000 => 41,
            0x4003_c000 => 25,
            0x4004_0000 => 27,
            0x4004_4000 => 6,
            0x4004_8000 => 7,
            0x4004_c000 => 2,
            0x4005_0000 => 17,
            0x4005_4000 => 37,
            0x4005_8000 => 44,
            0x4005_c000 => 22,
            0x5000_0000 => 5,
            0x5010_0000 | 0x5011_0000 => 42,
            0x5020_0000 => 12,
            0x5030_0000 => 13,
            _ => return 0,
        };
        1 << bit
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Measurement {
    end: u64,
    duration: u64,
    hz: u64,
    integrated: u128,
    died: bool,
}

impl Measurement {
    fn result(&self) -> u32 {
        (self.integrated * 32 / (u128::from(self.duration) * 1000)) as u32 & 0x3fff_ffff
    }
}

fn nominal_hz() -> u64 {
    SYS_CLK_HZ
}

/// Frequency of the ring oscillator after a reset (§2.17.1).
pub(crate) const ROSC_HZ: u64 = Rosc::RESET_HZ;

pub type Rosc = mimop_rp_common::rosc::Rosc<{ SYS_CLK_HZ }, false>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Clocks {
    pub(crate) resus: mimop_rp_common::clock_gates::Resus,
    /// The clocks interrupt is asserted.
    pub(crate) irq: bool,
    /// `rosc_clksrc` and `rosc_clksrc_ph`, a copy from the oscillator.
    #[serde(skip)]
    pub(crate) rosc: [u64; 2],
    /// Frequency of clk_sys, a copy from `SysClock`.
    #[serde(skip, default = "nominal_hz")]
    pub(crate) sys_hz: u64,
    count: Option<Measurement>,
    pub(crate) gpin: [u32; 2],
    pub(crate) asleep: bool,
    pub(crate) off: u64,
    /// INFRA blocks without a clock or held in reset by the PSM.
    #[serde(skip)]
    pub(crate) blocked: u64,
    #[serde(skip)]
    pub(crate) bus_until: u64,
    #[serde(with = "mimop::state::sorted_u32_map")]
    registers: HashMap<u32, u32>,
}

impl Default for Clocks {
    fn default() -> Self {
        Self {
            resus: Default::default(),
            irq: false,
            rosc: [ROSC_HZ; 2],
            sys_hz: SYS_CLK_HZ,
            count: None,
            gpin: [0; 2],
            asleep: false,
            off: 0,
            blocked: 0,
            bus_until: 0,
            registers: HashMap::new(),
        }
    }
}

impl Clocks {
    pub(crate) fn select(&mut self, asleep: bool) {
        self.asleep = asleep;
        self.off =
            0x7fff_ffff_ffff & !(u64::from(self.read(0xb0)) | u64::from(self.read(0xb4)) << 32);
    }
    pub fn new() -> Self {
        Self::default()
    }
    pub fn contains(addr: u32) -> bool {
        (0x4000_8000..0x4000_9000).contains(&addr)
    }
    pub(crate) fn read_at(&self, off: u32, now: u64) -> u32 {
        match (off, &self.count) {
            (0x98, Some(m)) if m.died => 0x10010010,
            (0x98, Some(m)) if now < m.end => 1 << 8,
            (0x98, Some(m)) if m.result() >> 5 < self.read(0x84) => 0x110010,
            (0x98, Some(m)) if m.result() >> 5 > self.read(0x88) => 0x1010010,
            (0x98, Some(_)) => 0x11,
            (0x9c, Some(m)) if !m.died && now >= m.end => m.result(),
            (0x98, None) if self.read(0x94) != 0 => 1 << 12,
            _ => self.read(off),
        }
    }

    pub(crate) fn update_count(&mut self, now: u64, hz: Option<u64>) {
        let Some(m) = &mut self.count else {
            return self.start_count(now, hz);
        };
        if now >= m.end || m.died {
            return;
        }
        let Some(hz) = hz.filter(|&v| v != 0) else {
            m.died = true;
            return;
        };
        // Replace only the unelapsed part of the interval, excluding mux delay.
        let remaining = u128::from((m.end - now).min(m.duration));
        m.integrated = m.integrated - remaining * u128::from(m.hz) + remaining * u128::from(hz);
        m.hz = hz;
    }

    pub(crate) fn start_count(&mut self, now: u64, hz: Option<u64>) {
        let reference = u64::from(self.read(0x80)) * 1000;
        let delay = (SYS_CLK_HZ * u64::from(self.read(0x8c))).div_ceil(reference.max(1));
        let duration = (SYS_CLK_HZ << self.read(0x90)).div_ceil(1_024_000);
        self.count = hz
            .filter(|&hz| hz != 0 && reference != 0)
            .map(|hz| Measurement {
                end: now.saturating_add(delay + duration),
                duration,
                hz,
                integrated: u128::from(hz) * u128::from(duration),
                died: false,
            });
    }

    pub(crate) fn source_hz(
        &self,
        src: u32,
        sys: &Pll,
        usb: &Pll,
        xosc: &Xosc,
        now: u64,
    ) -> Option<u64> {
        let stable = xosc.stable(now);
        let source = |id| self.source_hz(id, sys, usb, xosc, now);
        let divide = |hz: u64, off| {
            let div = u64::from(self.read(off));
            hz * 256 / if div < 256 { (1 << 24) + div } else { div }
        };
        match src {
            1 => sys.output_hz(stable),
            2 => usb.output_hz(stable),
            3 | 4 => Some(self.rosc[src as usize - 3]).filter(|&hz| hz != 0),
            5 => stable.then_some(XOSC_HZ),
            6 | 7 => Some(u64::from(self.gpin[(src - 6) as usize])).filter(|v| *v != 0),
            8 => {
                let ctrl = self.read(0x30);
                let id = match ctrl & 3 {
                    0 => 4,
                    2 => 5,
                    1 => match ctrl >> 5 & 3 {
                        0 => 2,
                        1 => 6,
                        2 => 7,
                        _ => return None,
                    },
                    _ => return None,
                };
                Some(divide(source(id)?, 0x34))
            }
            9 => {
                let ctrl = self.read(0x3c);
                let id = if ctrl & 1 == 0 || self.read(0x7c) != 0 {
                    8
                } else {
                    *[1, 2, 3, 5, 6, 7].get((ctrl >> 5 & 7) as usize)?
                };
                Some(divide(source(id)?, 0x40))
            }
            10 => self.clk_peri_hz(sys, usb, xosc, now),
            11..=13 => {
                let off = 0x54 + (src - 11) * 12;
                let ctrl = self.read(off);
                if ctrl & 0xc00 != 0x800 {
                    return None;
                }
                let id = *[2, 1, 4, 5, 6, 7].get((ctrl >> 5 & 7) as usize)?;
                Some(divide(source(id)?, off + 4))
            }
            _ => None,
        }
    }
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0x78 => self.registers.get(&offset).copied().unwrap_or(255),
            0x7c | 0xb8 => u32::from(self.resus.latched),
            0xc4 => (self.read(0xb8) | self.read(0xc0)) & self.read(0xbc),
            0x44 if self.resus.latched => 1,
            // §2.15.3.5.1: the fabric and CLOCKS keep their clocks in wake mode.
            0xb0 if !self.asleep => self.read(0xa0) | gate::BUSFABRIC as u32 | 1,
            0xb0 | 0xb4 => self.read(offset - if self.asleep { 8 } else { 16 }),
            0xa0 | 0xa8 => self.registers.get(&offset).copied().unwrap_or(u32::MAX),
            0xa4 | 0xac => self.registers.get(&offset).copied().unwrap_or(0x7fff) & 0x7fff,
            0x88 => self.registers.get(&offset).copied().unwrap_or(0x1ffffff),
            0x8c => self.registers.get(&offset).copied().unwrap_or(1),
            0x90 => self.registers.get(&offset).copied().unwrap_or(8),
            0x34 | 0x40 | 0x64 | 0x70 | CLK_USB_DIV => {
                self.registers.get(&offset).copied().unwrap_or(1 << 8)
            }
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
            0x78 => 0x111ff,
            0xbc | 0xc0 => 1,
            0x7c | 0xb8 | 0xc4 | 0x98 | 0x9c => return,
            0x80 => 0xfffff,
            0x84 | 0x88 => 0x1ffffff,
            0x8c => 7,
            0x90 => 15,
            0x94 => 255,
            0x34 | 0x64 | CLK_USB_DIV => USB_DIV_INT,
            CLK_USB_CTRL => (1 << 20) | (3 << 16) | (3 << 10) | (7 << 5),
            _ => u32::MAX,
        };
        self.registers
            .insert(offset, kind.apply(self.read(offset), value) & mask);
        if offset == 0x78 {
            self.resus.control(self.read(0x78));
        }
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
            0 => Some(self.sys_hz),
            1 => pll_sys.output_hz(xosc.stable(now)),
            2 => pll_usb.output_hz(xosc.stable(now)),
            3 => Some(self.rosc[1]).filter(|&hz| hz != 0),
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
// RP2040 §2.15.4, Tables 207 and 245–247.
#[test]
fn gpin_measurement_survives_restore() {
    let mut sys = crate::system::Rp2040System::new();
    sys.set_gpin_hz(1, 12_500_500);
    let c = &mut sys.periph.clocks;
    for (off, v) in [(0x80, 12000), (0x88, 12000), (0x8c, 0), (0x94, 7)] {
        c.write(off, v, WriteKind::Normal);
    }
    c.start_count(0, Some(12_500_500));
    assert_eq!(c.read_at(0x98, 31249), 1 << 8);
    let restored = sys.fork().unwrap();
    let c = &restored.periph.clocks;
    assert_eq!(c.read_at(0x98, 31250), 0x01010010);
    assert_eq!(c.read_at(0x9c, 31250), 12500 * 32 + 16);
}

// RP2040 §2.15.5
#[test]
fn forced_resus() {
    let mut c = Clocks::new();
    for (off, val) in [(0x3c, 1), (0xbc, 1), (0x78, 0x1000)] {
        c.write(off, val, WriteKind::Normal);
    }
    assert_eq!((c.read(0x44), c.read(0xc4)), (1, 1));
    c.write(0x78, 1 << 16, WriteKind::Normal);
    assert_eq!((c.read(0x44), c.read(0xc4)), (2, 0));
}

#[test]
fn infrastructure_gates_follow_address_and_bank() {
    // RP2040 §2.15 and RP2350 §8.1, WAKE_EN and SLEEP_EN.
    assert_eq!(gate::infra(0x20000004), 1 << 29 | 1 << 4);
    assert_eq!(gate::infra(0x40030000), 1 << 3 | 1 << 4);
}

#[test]
fn counter_waits_for_gpin_and_reports_loss() {
    // RP2040 §2.15, Table 246 (FC0_STATUS).
    let mut s = crate::system::Rp2040System::new();
    for (off, v) in [(0x80, 12000), (0x94, 6)] {
        s.periph.clocks.write(off, v, WriteKind::Normal);
    }
    assert_eq!(s.periph.clocks.read_at(0x98, 0), 1 << 12);
    s.set_gpin_hz(0, 32768);
    assert_eq!(s.periph.clocks.read_at(0x98, 0), 1 << 8);
    s.set_gpin_hz(0, 0);
    assert_ne!(s.periph.clocks.read_at(0x98, 0) & (1 << 28), 0);
}

#[test]
fn fc0_accumulates_edges_only_after_delay() {
    // RP2040 §2.15.4 and Tables 243–247.
    let mut c = Clocks::new();
    for (off, v) in [(0x80, 12500), (0x94, 6)] {
        c.write(off, v, WriteKind::Normal);
    }
    c.start_count(0, Some(1_000_000));
    c.update_count(5, Some(3_000_000));
    c.update_count(15635, Some(5_000_000));
    assert_eq!(c.read_at(0x98, 31259), 1 << 8);
    assert_eq!(c.read_at(0x9c, 31260), 4000 * 32);
}
