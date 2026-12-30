//! POWMAN register subset, datasheet §6.4. Registers reset on power-on;
//! scratch and boot words persist through the low-power reset domains.
use mimop_rp_common::write_kind::WriteKind;
const RESET: [u32; 60] = [
    0x00000000, 0x00008050, 0x00000000, 0x000000b0, 0x000000b4, 0x000000b0, 0x00000000, 0x000000b1,
    0x000000b0, 0x000000b1, 0x00000203, 0x00000000, 0x00000000, 0x001011f0, 0x0000000f, 0x00000040,
    0x00002011, 0x0000003f, 0x0000003f, 0x00000000, 0x00000020, 0x0000c49c, 0x00002ee0, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x0000003f, 0x0000003f, 0x0000003f, 0x0000003f, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000,
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Powman {
    regs: Vec<u32>,
}
impl Default for Powman {
    fn default() -> Self {
        let mut regs = vec![0; 256];
        regs[..RESET.len()].copy_from_slice(&RESET);
        Self { regs }
    }
}
impl Powman {
    pub(crate) fn rescue(&mut self) {
        self.regs[0x2c / 4] |= 0x20_0010;
    }
    pub fn reset_keep_scratch_boot(&mut self) {
        // Datasheet §7.3.3: watchdog chip resets retain POWMAN scratch and boot words.
        let retained = self.regs[0xb0 / 4..=0xdc / 4].to_vec();
        *self = Self::default();
        self.regs[0xb0 / 4..=0xdc / 4].copy_from_slice(&retained);
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs[(off / 4) as usize]
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        let i = (off / 4) as usize;
        if off == 0 {
            if value & 1 != 0 {
                self.regs[0] = 0;
            }
            return;
        }
        let full_width = (0xb0..=0xdc).contains(&off);
        if !full_width && value >> 16 != 0x5afe {
            self.regs[0] = 1;
            return;
        }
        let data = if full_width { value } else { value & 0xffff };
        if off == 0x2c {
            self.regs[i] &= !(data & 0x10);
        } else {
            self.regs[i] = kind.apply(self.regs[i], data);
        }
    }
}
impl mimop::state::RestoreState for Powman {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn password_and_boot_words() {
        let mut p = Powman::default();
        assert_eq!(p.read(0x04), 0x8050);
        p.write(0x04, 0, WriteKind::Normal);
        assert_eq!(p.read(0x04), 0x8050);
        assert_eq!(p.read(0), 1);
        p.write(0, 1, WriteKind::Normal);
        assert_eq!(p.read(0), 0);
        p.write(0xd0, 0x1234_5678, WriteKind::Normal);
        assert_eq!(p.read(0xd0), 0x1234_5678);
        p.write(0x04, 0x5afe_0050, WriteKind::Normal);
        assert_eq!(p.read(0x04), 0x50);
    }
}
