//! ATmega328P self-programming (DS40002061B §27).

pub const NRWW: u32 = 0x3800;
pub fn page(z: u16) -> usize {
    usize::from(z & 0x7f80)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fuses {
    pub low: u8,
    pub high: u8,
    pub extended: u8,
    pub lock: u8,
}
impl Default for Fuses {
    fn default() -> Self {
        Self {
            low: 0xff,
            high: 0xdf,
            extended: 0xfd,
            lock: 0xff,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AvrFlashController {
    pub fuses: Fuses,
    command: u8,
    deadline: u64,
    buffer: [u8; 128],
    loaded: u64,
}
impl Default for AvrFlashController {
    fn default() -> Self {
        Self {
            fuses: Fuses::default(),
            command: 0,
            deadline: u64::MAX,
            buffer: [255; 128],
            loaded: 0,
        }
    }
}
impl AvrFlashController {
    // Table 27-13 uses word addresses.
    pub fn boot_start(&self) -> u32 {
        0x4000 - (0x800 >> ((self.fuses.high >> 1) & 3))
    }
    pub fn clear_buffer(&mut self) {
        self.loaded = 0;
        self.buffer.fill(255);
    }
    pub fn load(&mut self, z: u16, data: u16) -> Result<(), &'static str> {
        let i = usize::from(z & 0x7e);
        let bit = 1u64 << (i / 2);
        if self.loaded & bit != 0 {
            return Err("SPM page buffer word already loaded");
        }
        self.loaded |= bit;
        self.buffer[i..i + 2].copy_from_slice(&data.to_le_bytes());
        Ok(())
    }
    // §27.9.1. Tick denotes the boundary just before the next CPU cycle.
    pub fn arm(&mut self, value: u8, now: u64) {
        self.command = value & if value & 1 != 0 { 0xbf } else { 0x80 };
        self.deadline = if value & 1 != 0 {
            now.saturating_add(4)
        } else {
            u64::MAX
        };
    }
    pub fn csr(&self) -> u8 {
        self.command
    }
    pub fn special_read(&self, now: u64) -> bool {
        matches!(self.command & 0x3f, 9 | 33) && now.saturating_add(1) < self.deadline
    }
    pub fn advance(&mut self, now: u64) {
        if now >= self.deadline {
            self.command &= 0x80;
            self.deadline = u64::MAX;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() {
        let mut c = AvrFlashController::default();
        for (bits, start) in [0x3800, 0x3c00, 0x3e00, 0x3f00].into_iter().enumerate() {
            c.fuses.high = (bits as u8) << 1;
            assert_eq!(c.boot_start(), start);
            assert_eq!(NRWW, 0x3800);
        }
        c.arm(9, 10);
        assert!(c.special_read(12));
        assert!(!c.special_read(13));
        c.advance(13);
        assert_eq!(c.csr(), 9);
        c.advance(14);
        assert_eq!(c.csr(), 0);
    }
    #[test]
    fn buffer_aliases_and_clear() {
        let mut c = AvrFlashController::default();
        c.load(0xfffe, 0x1234).unwrap();
        assert_eq!(page(0xfffe), 0x7f80);
        assert_eq!(&c.buffer[126..], &[0x34, 0x12]);
        assert!(c.load(0x7f, 0).is_err());
        c.clear_buffer();
        assert_eq!(c.buffer, [255; 128]);
        c.load(0x7e, 0).unwrap();
    }
}
