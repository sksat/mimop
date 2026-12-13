//! RM0433 §4. ACR is shared between banks. WRHIGHFREQ is retained for readback.
//! 要確認 CR1 reset 0x31, matching the SVD CR2 lock and PSIZE defaults.
//! Programming and erase are outside the read-only flash model.
use essiun_st_ip::merge;

/// 要確認 RM0433 Rev 8 Table 17 AXI limits in MHz, indexed by VOS then latency.
pub fn limit_hz(vos: usize, latency: usize) -> u32 {
    const LIMITS: [&[u32]; 4] = [
        &[70, 140, 185, 225, 240],
        &[70, 140, 210],
        &[55, 110, 165, 225],
        &[45, 90, 135, 180, 225],
    ];
    let row = LIMITS[vos];
    row[latency.min(row.len() - 1)] * 1_000_000
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct FlashInterface {
    acr: u32,
}

impl Default for FlashInterface {
    fn default() -> Self {
        Self { acr: 0x37 }
    }
}

impl FlashInterface {
    pub fn read(&self, offset: u32) -> Option<u32> {
        if offset >= 0x200 {
            return None;
        }
        Some(match offset & 0xff {
            0 => self.acr,
            12 => 0x31,
            4..=0x44 | 0x50..=0x60 => 0,
            _ => return None,
        })
    }

    pub(crate) fn check(&self, vos: usize, hclk: u32) -> Result<(), &'static str> {
        if hclk > limit_hz(vos, (self.acr & 15) as usize) {
            Err("FLASH_ACR latency below HCLK requirement")
        } else {
            Ok(())
        }
    }

    pub(crate) fn write(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        match offset & 0xff {
            0 => self.acr = merge(self.acr, value, lanes, 0x3f),
            4 | 8 => return Err("FLASH_KEYR/OPTKEYR unlock"),
            12 => return Err("FLASH_CR programming/erase"),
            0x18 => return Err("FLASH_OPTCR option programming"),
            _ => return Err("FLASH option, status or CRC register write"),
        }
        Ok(())
    }
}
