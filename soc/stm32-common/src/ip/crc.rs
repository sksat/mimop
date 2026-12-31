//! Fixed (F1/F4) and programmable (G0/L4/H7) CRC units.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Crc {
    dr: u32,
    idr: u32,
    cr: u8,
    init: u32,
    pol: u32,
}

impl Default for Crc {
    fn default() -> Self {
        Self {
            dr: !0,
            idr: 0,
            cr: 0,
            init: !0,
            pol: 0x04c11db7,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Fixed,
    L4,
    G0H7,
}
use Version::*;
impl Crc {
    fn bits(&self) -> u32 {
        [32, 16, 8, 7][usize::from(self.cr >> 3 & 3)]
    }
    fn mask(&self) -> u32 {
        u32::MAX >> (32 - self.bits())
    }

    pub fn read(&self, version: Version, off: u32) -> Result<u32, &'static str> {
        Ok(match off {
            0 if self.cr & 128 != 0 => self.dr.reverse_bits() >> (32 - self.bits()),
            0 => self.dr & self.mask(),
            4 => self.idr,
            8 => self.cr.into(),
            16 if version != Fixed => self.init,
            20 if version != Fixed => self.pol,
            _ => return Err("CRC reserved register"),
        })
    }

    pub fn write(
        &mut self,
        version: Version,
        off: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        let merge = |old| super::merge(old, value, lanes, !0);
        match off {
            0 => {
                let width = lanes.count_ones();
                if !matches!(lanes, 255 | 65535 | u32::MAX) || (version == Fixed && width != 32) {
                    return Err("CRC_DR access width or alignment");
                }
                let input = match self.cr >> 5 & 3 {
                    0 => value,
                    1 => value.reverse_bits().swap_bytes(),
                    _ if width == 8 => value.reverse_bits() >> 24,
                    2 | 3 if width == 16 => value.reverse_bits() >> 16,
                    2 => value.reverse_bits().rotate_left(16),
                    3 => value.reverse_bits(),
                    _ => unreachable!(),
                };
                let top = self.bits() - 1;
                for bit in (0..width).rev() {
                    let feedback = (self.dr >> top ^ input >> bit) & 1;
                    self.dr <<= 1;
                    if feedback != 0 {
                        self.dr ^= self.pol;
                    }
                }
                self.dr &= self.mask();
            }
            4 => self.idr = merge(self.idr) & if version == G0H7 { !0 } else { 255 },
            8 => {
                let cr = merge(self.cr.into());
                if cr & !(if version != Fixed { 0xf9 } else { 1 }) != 0 {
                    return Err("CRC_CR reserved bits");
                }
                self.cr = cr as u8 & !1;
                if cr & 1 != 0 {
                    self.dr = self.init & self.mask();
                }
            }
            16 if version != Fixed => {
                self.init = merge(self.init);
                self.dr = self.init & self.mask();
            }
            20 if version != Fixed => {
                let pol = merge(self.pol);
                if pol & 1 == 0 {
                    return Err("CRC_POL even polynomial");
                }
                self.pol = pol;
            }
            _ => return Err("CRC reserved register"),
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_polynomial_word_and_independent_byte() {
        let mut c = Crc::default();
        let all = u32::MAX;
        c.write(Fixed, 4, 0x1234, all).unwrap();
        c.write(Fixed, 0, 0x12345678, all).unwrap();
        assert_eq!(c.read(Fixed, 0), Ok(0xdf8a8a2b));
        c.write(Fixed, 8, 1, all).unwrap();
        assert_eq!(c.read(Fixed, 0), Ok(all));
        assert_eq!(c.read(Fixed, 4), Ok(0x34));
        assert!(c.write(Fixed, 0, 1, 255).is_err());
        assert!(c.read(Fixed, 16).is_err());
    }

    #[test]
    fn init_reloads_dr_before_the_next_byte() {
        let mut c = Crc::default();
        c.write(G0H7, 8, 17, !0).unwrap();
        c.write(G0H7, 20, 0x31, !0).unwrap();
        c.write(G0H7, 16, 0, !0).unwrap();
        c.write(G0H7, 0, 6, 255).unwrap();
        assert_eq!(c.read(G0H7, 0), Ok(0xa6));
    }
    #[test]
    fn crc32_iso_hdlc_mixed_widths_and_crc16_ccitt() {
        let mut c = Crc::default();
        let all = u32::MAX;
        c.write(L4, 8, 0xa1, all).unwrap();
        for (v, lanes) in [
            (0x31323334, all),
            (0x3536, 65535),
            (0x3738, 65535),
            (0x39, 255),
        ] {
            c.write(L4, 0, v, lanes).unwrap();
        }
        assert_eq!(!c.read(L4, 0).unwrap(), 0xcbf43926);
        c.write(L4, 20, 0x1021, all).unwrap();
        c.write(L4, 16, 0xffff, all).unwrap();
        c.write(L4, 8, 9, all).unwrap();
        for b in b"123456789" {
            c.write(L4, 0, (*b).into(), 255).unwrap();
        }
        assert_eq!(c.read(L4, 0), Ok(0x29b1));
    }
}
