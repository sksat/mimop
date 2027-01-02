//! What differs between the flash chips: identity, status registers, write protection,
//! SFDP and typical durations.
//!
//! Values come from the W25Q16JV, GD25Q16C, P25Q16H and MX25R6435F data sheets.

use super::SpiNor;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Maker {
    Winbond,
    GigaDevice,
    Puya,
    Macronix,
}

/// A device and its size, as [`SpiNor::chip`] takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FlashChip {
    pub bytes: usize,
    pub jedec: [u8; 3],
}
impl FlashChip {
    /// A W25Q device of this size with the QE bit fixed at one (order code IQ).
    pub const fn winbond(bytes: usize) -> Self {
        Self {
            bytes,
            jedec: [0xef, 0x40, bytes.trailing_zeros() as u8],
        }
    }
}

pub(super) const SECTOR: usize = 4096;
pub(super) const BLOCK: usize = 65536;

impl SpiNor {
    /// An erased device that leaves the factory.
    pub fn chip(chip: FlashChip) -> Self {
        let mut flash = Self {
            jedec_id: chip.jedec,
            capacity: chip.bytes,
            ..Self::default()
        };
        if flash.maker() != Maker::Winbond {
            flash.sr = [0; 3];
            flash.stored = [0; 3];
        }
        flash
    }

    pub(super) fn maker(&self) -> Maker {
        match self.jedec_id[0] {
            0xc8 => Maker::GigaDevice,
            0x85 => Maker::Puya,
            0xc2 => Maker::Macronix,
            _ => Maker::Winbond,
        }
    }

    /// The ID that 90h and ABh return.
    pub(super) fn device_id(&self) -> u8 {
        match self.maker() {
            Maker::Macronix => 0x17,
            _ => self.jedec_id[2].wrapping_sub(1),
        }
    }

    pub(super) fn unique_id_bytes(&self) -> usize {
        match self.maker() {
            Maker::Winbond | Maker::Macronix => 8,
            Maker::GigaDevice | Maker::Puya => 16,
        }
    }
    pub(super) fn unique_id_byte(&self, index: usize) -> u8 {
        let id = self.unique_id[index % 8];
        if index < 8 { id } else { !id }
    }

    /// The bytes that a page program wraps in. DP selects 512 bytes on a P25Q16H.
    pub(super) fn page(&self) -> usize {
        if self.maker() == Maker::Puya && self.sr[2] & 0x80 != 0 {
            512
        } else {
            256
        }
    }

    /// Opcodes that only some of the chips know.
    pub(super) fn knows(&self, command: u8) -> bool {
        use Maker::*;
        let maker = self.maker();
        match command {
            0x31 | 0x15 => maker != GigaDevice,
            0x11 | 0x36 | 0x39 | 0x3d | 0x7e | 0x98 => maker == Winbond,
            0x81 | 0xb0 | 0x30 => maker == Puya,
            0xe7 | 0xa3 => maker == GigaDevice,
            0x77 => !matches!(maker, GigaDevice | Macronix),
            0x50 | 0x75 | 0x7a | 0x42 | 0x44 | 0x48 | 0x92 | 0x94 => maker != Macronix,
            _ => true,
        }
    }

    /// Typical time of an operation in microseconds.
    pub(super) fn duration(&self, command: u8) -> u64 {
        let megabytes = (self.capacity >> 20) as u64;
        match (self.maker(), command) {
            (Maker::Winbond, 0x01 | 0x31 | 0x11) => 10_000,
            (Maker::GigaDevice, 0x01) => 5_000,
            (Maker::Puya, 0x01 | 0x31) => 8_000,
            (Maker::GigaDevice, 0x02 | 0x42) => 600,
            (Maker::GigaDevice, 0x52) => 150_000,
            (Maker::GigaDevice, 0xd8) => 250_000,
            (Maker::GigaDevice, 0xc7 | 0x60) => 3_500_000 * megabytes,
            (Maker::Puya, 0x02 | 0x42) => 2_000,
            (Maker::Puya, 0x81 | 0x20 | 0x44 | 0x52 | 0xd8 | 0xc7 | 0x60) => 8_000,
            (_, 0x02 | 0x42) => 400,
            (_, 0x20 | 0x44) => 45_000,
            (_, 0x52) => 120_000,
            (_, 0xd8) => 150_000,
            (_, 0xc7 | 0x60) => 2_500_000 * megabytes,
            _ => 0,
        }
    }
    pub(super) fn suspend_latency(&self) -> u64 {
        if self.maker() == Maker::Puya { 30 } else { 20 }
    }

    /// How long the device answers nothing after 99h, in microseconds.
    pub(super) fn reset_time(&self, erasing: bool) -> u64 {
        match self.maker() {
            Maker::GigaDevice | Maker::Puya if erasing => 12_000,
            _ => 30,
        }
    }

    /// Bits of status register 2 that show a suspended operation.
    pub(super) fn suspend_bits(&self, operation: u8) -> u8 {
        if self.maker() == Maker::Puya && operation == 0x02 {
            0x04
        } else {
            0x80
        }
    }

    /// One-time programmable bits of status register 2 that lock the security registers.
    fn security_lock_bits(&self) -> u8 {
        if self.maker() == Maker::GigaDevice {
            0x04
        } else {
            0x38
        }
    }

    /// A status register write. `bytes` are the one or two bytes of the command.
    pub(super) fn write_status(&mut self, command: u8, bytes: &[u8], volatile: bool) {
        if self.sr[1] & 1 != 0 && self.maker() != Maker::Macronix {
            return; // Locked until the next power cycle.
        }
        let mut new = self.sr;
        let second = |old: u8, value: u8, otp: u8| match self.maker() {
            Maker::Macronix => value,
            Maker::Winbond => value & 0x41 | 2 | old & otp | if volatile { 0 } else { value & otp },
            _ => value & 0x43 | old & otp | if volatile { 0 } else { value & otp },
        };
        let otp = self.security_lock_bits();
        match (command, bytes) {
            (0x01, [first, rest @ ..]) => {
                new[0] = first & !3;
                match (rest.first(), self.maker()) {
                    (Some(&value), _) => new[1] = second(new[1], value, otp),
                    (None, Maker::GigaDevice) => new[1] &= !0x42,
                    (None, Maker::Puya) => new[1] &= !0x43,
                    _ => {}
                }
            }
            (0x31, &[value, ..]) if self.maker() == Maker::Puya => new[2] = value & 0x80,
            (0x31, &[value, ..]) => new[1] = second(new[1], value, otp),
            (0x11, &[value, ..]) => new[2] = value & 0xe4,
            _ => return,
        }
        self.sr = new;
        if !volatile {
            self.stored = new;
        }
    }

    /// The offset and length of a security register in the 2 KiB that hold them all.
    pub(super) fn security_register(&self, address: u32) -> Option<Range<usize>> {
        let (number, first, size) = match self.maker() {
            Maker::Macronix => return None,
            Maker::GigaDevice => (address >> 8, 0, 256),
            Maker::Puya if address & 0x0e00 == 0 => (address >> 12, 1, 512),
            Maker::Winbond if address & 0x0f00 == 0 => (address >> 12, 1, 256),
            _ => return None,
        };
        (first..4).contains(&number).then(|| {
            let start = number as usize * 512;
            start..start + size
        })
    }
    pub(super) fn security_locked(&self, register: &Range<usize>) -> bool {
        let bits = if self.maker() == Maker::GigaDevice {
            0x04
        } else {
            4 << (register.start / 512)
        };
        self.sr[1] & bits != 0
    }

    /// The sector or block that an individual block lock covers.
    pub(super) fn lock_region(&self, address: usize) -> Range<usize> {
        let size = if address < BLOCK || address >= self.capacity.saturating_sub(BLOCK) {
            SECTOR
        } else {
            BLOCK
        };
        let start = address / size * size;
        start..start + size
    }
    pub(super) fn region_locked(&self, address: usize) -> bool {
        !self
            .unlocked
            .contains(&(self.lock_region(address).start as u32))
    }

    /// Whether a program or erase of these bytes is ignored.
    pub(super) fn protects(&self, range: Range<usize>) -> bool {
        if self.maker() == Maker::Winbond && self.sr[2] & 4 != 0 {
            let mut address = range.start;
            while address < range.end {
                if self.region_locked(address) {
                    return true;
                }
                address = self.lock_region(address).end;
            }
            return false;
        }
        let wide = self.capacity > 1 << 24;
        let (level, lower, sectors) = match self.maker() {
            Maker::Macronix => (self.sr[0] >> 2 & 15, self.sr[1] & 8 != 0, false),
            Maker::Winbond if wide => (self.sr[0] >> 2 & 15, self.sr[0] & 0x40 != 0, false),
            _ => (
                self.sr[0] >> 2 & 7,
                self.sr[0] & 0x20 != 0,
                self.sr[0] & 0x40 != 0,
            ),
        };
        let size = match level {
            0 => 0,
            6.. if sectors => self.capacity,
            level if sectors => (SECTOR << (level - 1)).min(8 * SECTOR),
            7 if !wide && self.maker() != Maker::Macronix => self.capacity,
            level if wide || self.maker() == Maker::Macronix => BLOCK << (level - 1),
            level => BLOCK.max(self.capacity / 64) << (level - 1),
        }
        .min(self.capacity);
        let inverted = self.maker() != Maker::Macronix && self.sr[1] & 0x40 != 0;
        let protected = match (lower, inverted) {
            (false, false) => self.capacity - size..self.capacity,
            (true, false) => 0..size,
            (false, true) => 0..self.capacity - size,
            (true, true) => size..self.capacity,
        };
        protected.start.max(range.start) < protected.end.min(range.end)
    }

    /// JESD216 parameters. Winbond publishes its table apart from the data sheet, so the
    /// W25Q table has the basic parameters that follow from the instruction set.
    pub(super) fn sfdp(&self, address: usize) -> u8 {
        let maker = self.maker();
        if maker == Maker::Macronix {
            return 0xff;
        }
        let vendor = match maker {
            Maker::GigaDevice => Some([0, 0x36, 0, 0x27, 0x9e, 0x79, 0xff, 0x64, 0xfc, 0xeb]),
            Maker::Puya => Some([0, 0x36, 0, 0x23, 0x9e, 0xf9, 0x77, 0x64, 0xfc, 0xcb]),
            _ => None,
        };
        match address {
            0..=7 => [
                b'S',
                b'F',
                b'D',
                b'P',
                0,
                1,
                u8::from(vendor.is_some()),
                0xff,
            ][address],
            0x08..=0x0f => [0, 0, 1, 9, 0x30, 0, 0, 0xff][address - 8],
            0x10..=0x17 if vendor.is_some() => {
                [self.jedec_id[0], 0, 1, 3, 0x60, 0, 0, 0xff][address - 0x10]
            }
            0x34..=0x37 => ((self.capacity * 8 - 1) as u32).to_le_bytes()[address - 0x34],
            0x30..=0x53 => {
                let dual_io = if maker == Maker::GigaDevice {
                    0x42
                } else {
                    0x80
                };
                let page_erase = if maker == Maker::Puya {
                    [0x08, 0x81]
                } else {
                    [0, 0xff]
                };
                [
                    0xe5,
                    0x20,
                    if self.capacity > 1 << 24 { 0xf3 } else { 0xf1 },
                    0xff,
                    0,
                    0,
                    0,
                    0,
                    0x44,
                    0xeb,
                    0x08,
                    0x6b,
                    0x08,
                    0x3b,
                    dual_io,
                    0xbb,
                    0xee,
                    0xff,
                    0xff,
                    0xff,
                    0xff,
                    0xff,
                    0,
                    0xff,
                    0xff,
                    0xff,
                    0,
                    0xff,
                    0x0c,
                    0x20,
                    0x0f,
                    0x52,
                    0x10,
                    0xd8,
                    page_erase[0],
                    page_erase[1],
                ][address - 0x30]
            }
            0x60..=0x69 => vendor.map_or(0xff, |table| table[address - 0x60]),
            _ => 0xff,
        }
    }
}
