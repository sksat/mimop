//! RM0433 §6.8. Supply acceptance and voltage scaling are independent
//! polling conditions. Both settle on the initiating write in virtual time.
use essiun_st_ip::merge;

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Pwr {
    cr1: u32,
    cr2: u32,
    cr3: u32,
    cpucr: u32,
    d3cr: u32,
    latched: bool,
    pub(crate) oden: bool,
}

impl Default for Pwr {
    fn default() -> Self {
        Self {
            cr1: 0xf000_c000,
            cr2: 0,
            cr3: 0x46,
            cpucr: 0,
            d3cr: 0x4000,
            latched: false,
            oden: false,
        }
    }
}

impl Pwr {
    // RM0433 §6.8.4. Only POR reopens the supply selection latch.
    pub(crate) fn system_reset(&mut self) {
        *self = Self {
            cr3: self.cr3,
            latched: self.latched,
            ..Self::default()
        };
    }

    /// RM0433 Rev 9 §6.8.6 p.310. VOSRDY settles within the ODEN write.
    /// RM0433 Rev 9 §§6.8.2, 6.8.6 pp.306, 310. ODEN leaves VOS at 11.
    pub fn vos(&self) -> usize {
        if self.oden {
            return 0;
        }
        4 - (self.d3cr >> 14) as usize
    }

    pub(crate) fn backup_writable(&self) -> bool {
        self.cr1 & (1 << 8) != 0
    }

    pub fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0 => self.cr1,
            4 => {
                (self.d3cr & 0xc000)
                    | if self.latched && self.cr3 & 3 == 2 {
                        1 << 13
                    } else {
                        0
                    }
            }
            8 => self.cr2,
            12 => self.cr3,
            16 => self.cpucr,
            24 => self.d3cr,
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        match offset {
            0 => self.cr1 = merge(self.cr1, value, lanes, 0x7c3f1),
            8 => self.cr2 = merge(self.cr2, value, lanes, 0x11),
            12 => {
                let select = !self.latched && lanes & 0xff != 0;
                let mask = 0x0300_0300 | if select { 3 } else { 0 };
                self.cr3 = merge(self.cr3, value, lanes, mask);
                if !select {
                    return Ok(());
                }
                self.cr3 &= !4;
                self.latched = true;
                match self.cr3 & 3 {
                    2 => (),
                    1 => return Err("PWR_CR3.BYPASS external supply"),
                    _ => return Err("PWR_CR3 invalid LDOEN/BYPASS combination"),
                }
            }
            16 => self.cpucr = merge(self.cpucr, value, lanes, 0x807),
            24 if lanes & 0xc000 != 0 => {
                let scale = value & 0xc000;
                if scale == 0 {
                    return Err("PWR_D3CR.VOS reserved scale");
                }
                if self.oden && scale != 0xc000 {
                    return Err("PWR_D3CR.VOS requires VOS1 while SYSCFG_PWRCR.ODEN is set");
                }
                self.d3cr = scale | 0x2000;
            }
            _ => (),
        }
        Ok(())
    }
}
