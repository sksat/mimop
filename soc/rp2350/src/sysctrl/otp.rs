//! OTP controller and four data presentations, datasheet §13. OTP rows survive
//! every reset; control registers reset on chip reset. Blank guarded rows have
//! valid ECC and present zero. SBPI programming is not implemented.
use mimop_rp_common::write_kind::WriteKind;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Otp {
    regs: Vec<u32>,
    rows: BTreeMap<u16, u32>,
}
impl Default for Otp {
    fn default() -> Self {
        let mut regs = vec![0; 256];
        regs[0x128 / 4] = 1;
        regs[0x134 / 4] = 0x0fff_0000;
        Self {
            regs,
            rows: BTreeMap::new(),
        }
    }
}
impl Otp {
    // §13.6.1–2. Undo polarity repair before checking the shortened Hamming code.
    pub(crate) fn ecc(&self, row: u16) -> Option<u16> {
        let raw = self.rows.get(&row).copied().unwrap_or(0);
        let code = if raw & 0xc00000 == 0xc00000 {
            !raw
        } else {
            raw
        } & 0x3fffff;
        let columns = [0xad5b, 0x366d, 0xc78e, 0x07f0, 0xf800];
        let syndrome = |word: u32| {
            columns
                .iter()
                .enumerate()
                .fold((word >> 16) & 31, |s, (i, m)| {
                    s ^ (((word & m).count_ones() & 1) << i)
                })
        };
        let error = syndrome(code);
        if error == 0 {
            return Some(code as u16);
        }
        if code.count_ones() & 1 == 0 {
            return None;
        }
        if error.is_power_of_two() {
            return Some(code as u16);
        }
        (0..16)
            .find(|i| syndrome(1 << i) == error)
            .map(|i| (code ^ (1 << i)) as u16)
    }
    fn redundant_byte(&self, row: u16) -> u8 {
        let x = self.rows.get(&row).copied().unwrap_or(0);
        let (a, b, c) = (x, x >> 8, x >> 16);
        ((a & b) | (b & c) | (a & c)) as u8
    }
    fn key_matches(&self, key: u16) -> bool {
        (1..=6).contains(&key)
            && self.redundant_byte(0xf78 + key) & 1 != 0
            && (0..8).all(|n| {
                let word = self.regs[0x138 / 4 + usize::from(n / 2)];
                self.ecc(0xf40 + key * 8 + n) == Some((word >> (16 * (n % 2))) as u16)
            })
    }
    pub(crate) fn key_denied(&self, address: u32, e28: bool) -> bool {
        let row = ((address & 0x3fff) / if address & 0x4000 != 0 { 4 } else { 2 }) as u16;
        if row >= 4096 {
            return false;
        }
        if (0xf48..0xf78).contains(&row) && self.redundant_byte(0xf78 + (row - 0xf40) / 8) & 1 != 0
        {
            return true;
        }
        let page = if row >= 0xf80 && !e28 {
            (row - 0xf80) / 2
        } else {
            row / 64
        };
        let lock = self.redundant_byte(0xf80 + 2 * page) as u16;
        lock & 0x40 != 0
            && lock & 0x3f != 0
            && !self.key_matches(lock & 7)
            && !self.key_matches((lock >> 3) & 7)
    }
    pub fn reset_control(&mut self) {
        self.regs = Self::default().regs;
    }
    pub fn preload_row(&mut self, row: u16, value: u32) {
        if value == 0 {
            self.rows.remove(&row);
        } else {
            self.rows.insert(row, value);
        }
    }
    /// Word-granular so narrower bus reads can extract their lanes: the ECC
    /// apertures hold two 16-bit rows per word, the RAW ones one 24-bit row
    /// (datasheet §13).
    pub fn read_data(&self, address: u32) -> u32 {
        debug_assert_eq!(address & 3, 0);
        let raw = address & 0x4000 != 0;
        let row = ((address & 0x3fff) / if raw { 4 } else { 2 }) as u16;
        let value = *self.rows.get(&row).unwrap_or(&0);
        if raw {
            value & 0x00ff_ffff
        } else {
            let next = *self.rows.get(&(row + 1)).unwrap_or(&0);
            (value & 0xffff) | ((next & 0xffff) << 16)
        }
    }
    pub fn read(&self, off: u32) -> u32 {
        if (0x138..=0x144).contains(&off) {
            return 0;
        }
        self.regs[(off / 4) as usize]
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) -> bool {
        if off == 0x100 && value & 0x6000_0000 == 0x6000_0000 {
            return true;
        }
        let i = (off / 4) as usize;
        match off {
            0x100 => {
                self.regs[i] = value & !0x4000_0000;
                if value & 0x4000_0000 != 0 {
                    self.regs[0x124 / 4] |= 0x10;
                    if value & 0x1000_0000 != 0 && value & 0x2000_0000 == 0 {
                        self.regs[0x124 / 4] |= 1;
                    }
                }
            }
            0x124 => self.regs[i] &= !(value & 0x111),
            0..=0xfc => self.regs[i] |= value & 0xf,
            _ => self.regs[i] = kind.apply(self.regs[i], value),
        }
        false
    }
}
impl mimop::state::RestoreState for Otp {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blank_guarded_and_sbpi_done_w1c() {
        let mut o = Otp::default();
        assert_eq!(o.read_data(0x4013_c120), 0);
        assert_eq!(o.read(0x128), 1);
        o.write(0x100, 0x4000_0000, WriteKind::Normal);
        assert_eq!(o.read(0x124) & 0x10, 0x10);
        o.write(0x124, 0x10, WriteKind::Normal);
        assert_eq!(o.read(0x124) & 0x10, 0);
        o.preload_row(72, 0x1234_5678);
        assert_eq!(o.read_data(0x4013_c120), 0x345678);
        o.reset_control();
        assert_eq!(o.read_data(0x4013_c120), 0x345678);
        assert_eq!(o.read(0x124), 0);
    }

    #[test]
    fn data_apertures_use_their_own_row_width() {
        let mut o = Otp::default();
        o.preload_row(0, 0x1234_5678);
        o.preload_row(1, 0x12ab_cdef);
        o.preload_row(2, 0x3456_789a);
        o.preload_row(3, 0x9876_5432);
        for base in [0x4013_0000, 0x4013_8000] {
            assert_eq!(o.read_data(base), 0xcdef_5678);
            assert_eq!(o.read_data(base + 4), 0x5432_789a);
        }
        for base in [0x4013_4000, 0x4013_c000] {
            assert_eq!(o.read_data(base), 0x0034_5678);
            assert_eq!(o.read_data(base + 4), 0x00ab_cdef);
            assert_eq!(o.read_data(base + 8), 0x0056_789a);
        }
    }

    #[test]
    fn software_lock_fields_are_four_bits() {
        let mut o = Otp::default();
        o.write(0, u32::MAX, WriteKind::Normal);
        assert_eq!(o.read(0), 0xf);
    }

    #[test]
    fn programming_instruction_is_not_accepted() {
        let mut o = Otp::default();
        assert!(o.write(0x100, 0x6000_0000, WriteKind::Normal));
        assert_eq!(o.read(0x124) & 0x10, 0);
        assert!(!o.write(0x100, 0x4000_0000, WriteKind::Normal));
        assert_eq!(o.read(0x124) & 0x10, 0x10);
    }
}
