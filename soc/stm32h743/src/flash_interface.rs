//! RM0433 §4. ACR is shared between banks. WRHIGHFREQ is retained for readback.
//! RM0433 Rev 9 §4.9.4 p.202. CR1 resets locked with PSIZE=11.
//! Programming and erase are outside the read-only flash model.
use essiun_st_ip::merge;

/// RM0433 Rev 9 §4.3.8 Table 17 p.160. LATENCY=2 spans two ranges because WRHIGHFREQ is readback-only.
pub fn limit_hz(vos: usize, latency: usize) -> u32 {
    const LIMITS: [&[u32]; 4] = [
        &[70, 140, 210, 225, 240],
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
            // RM0433 Rev 9 §4.4.4 Table 21 p.177. Use zero for ST_RAM_SIZE
            // and reserved fields, including the conflicting bit 5 (§4.9 p.214).
            0x18 => 1,
            0x1c | 0x20 => 0x0006_aad0,
            0x40 | 0x44 => 0x1ff0_0800,
            4..=0x14 | 0x24..=0x3c | 0x50..=0x60 => 0,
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

#[test]
fn inclusive_latency_limits() {
    // Some flash limits exceed the independent VOS clock ceiling.
    for (vos, row) in [
        &[70, 140, 210, 225, 240][..],
        &[70, 140, 210],
        &[55, 110, 165, 225],
        &[45, 90, 135, 180, 225],
    ]
    .iter()
    .enumerate()
    {
        for latency in 0..16 {
            let hz = row[latency.min(row.len() - 1)] * 1_000_000;
            let flash = FlashInterface {
                acr: latency as u32,
            };
            assert_eq!(flash.check(vos, hz), Ok(()), "VOS{vos} WS{latency}");
            assert!(flash.check(vos, hz + 1).is_err(), "VOS{vos} WS{latency}");
        }
    }
}
