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
    pub fn read_data(&self, address: u32) -> u32 {
        let row = ((address & 0x3fff) / 4) as u16;
        *self.rows.get(&row).unwrap_or(&0)
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs[(off / 4) as usize]
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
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
            0..=0xfc => self.regs[i] |= value & 0x3f,
            _ => self.regs[i] = kind.apply(self.regs[i], value),
        }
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
        assert_eq!(o.read_data(0x4013_c120), 0x1234_5678);
        o.reset_control();
        assert_eq!(o.read_data(0x4013_c120), 0x1234_5678);
        assert_eq!(o.read(0x124), 0);
    }
}
