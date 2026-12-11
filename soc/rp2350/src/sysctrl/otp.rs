//! OTP controller and four data presentations, datasheet §13. OTP rows survive
//! every reset; control registers reset on chip reset. Blank guarded rows have
//! valid ECC and present zero. SBPI programming is not implemented.
use essiun_rp_common::write_kind::WriteKind;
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
impl essiun_core::state::RestoreState for Otp {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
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
