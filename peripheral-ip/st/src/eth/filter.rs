use super::{Eth, checksum, reg::*};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Packet {
    pub data: Vec<u8>,
    pub status: [u32; 4],
    pub used: usize,
    pub ioc: bool,
}

impl Eth {
    fn address(&self, addr: &[u8], source: bool) -> Option<u32> {
        (0..4).find(|i| {
            let hi = self.r[MACA0HR + i * 8];
            if hi >> 31 == 0 || (hi >> 30 & 1 != 0) != source {
                return false;
            }
            let bytes = ((u64::from(hi) << 32) | u64::from(self.r[MACA0LR + i * 8])).to_le_bytes();
            addr.iter()
                .enumerate()
                .all(|(n, b)| hi & (1 << (24 + n)) != 0 || *b == bytes[n])
        })
    }
    // RM0433 §58.5 Tables 537–538 pp.2801–2802 and §58.11.4 p.2960.
    fn filter(&self, b: &[u8]) -> Option<u32> {
        let f = self.r[MACPFR];
        let mut bypass = false;
        if b[12..14] == [0x88, 8] {
            match (f >> 6) & 3 {
                0 => return None,
                1 if b.get(14..16) == Some(&[0, 1]) => return None,
                1 | 2 => bypass = true,
                _ => (),
            }
        }
        if f & 1 != 0 {
            return Some(0);
        }
        let da = &b[..6];
        let multi = b[0] & 1 != 0;
        let mut status = 0;
        let pass = if da == [255; 6] {
            f & 32 == 0
        } else if multi && f & 16 != 0 {
            true
        } else {
            let hash = f & (if multi { 4 } else { 2 }) != 0;
            let key = checksum::crc(da).reverse_bits() >> 26;
            let hit = if hash && self.r[MACHT0R + 4 * (key >> 5)] & (1 << (key & 31)) != 0 {
                status = (key << 19) | (1 << 18);
                true
            } else if (!hash || f & 1024 != 0)
                && let Some(i) = self.address(da, false)
            {
                status = i << 19;
                true
            } else {
                false
            };
            hit ^ (f & 8 != 0)
        };
        if !pass {
            status = 1 << 17;
        }
        let sa = self.address(&b[6..12], true).is_some() ^ (f & 256 != 0);
        if !sa {
            status |= 1 << 16;
        }
        (bypass || f >> 31 != 0 || pass && (sa || f & 512 == 0)).then_some(status)
    }

    pub(super) fn accept(&mut self, mut data: Vec<u8>, fcs: u32) -> Option<Packet> {
        let mac = self.r[MACCR];
        let q = self.r[MTLRXQOMR];
        if mac & 1 == 0 || data.len() < 14 {
            return None;
        }
        let da = self.filter(&data)?;
        let typ = u16::from_be_bytes([data[12], data[13]]);
        let lt = match typ {
            0..1536 => 0,
            0x0806 if data.get(20..22) == Some(&[0, 1]) => 3,
            0x8100 | 0x88a8 if matches!(data.get(16..18), Some([0x81, 0] | [0x88, 0xa8])) => 5,
            0x8100 | 0x88a8 => 4,
            0x8808 => 6,
            0x8809 => 7,
            _ => 1,
        };
        let watchdog = if mac & (1 << 19) != 0 {
            16383
        } else if self.r[MACWTR] & 256 != 0 {
            1024 * (2 + (self.r[MACWTR] & 15) as usize)
        } else if mac & (1 << 16) != 0 {
            10240
        } else {
            2048
        };
        let timeout = data.len() + 4 > watchdog;
        if timeout {
            self.r[MACRXTXSR] |= 256;
            self.signal(512);
        }
        let vtr = self.r[MACVTR];
        let tag_bytes = match lt {
            5 if vtr & (1 << 26) != 0 => 8,
            4 | 5 => 4,
            _ => 0,
        };
        let limit = if mac & 0x10000 != 0 {
            9018 + tag_bytes
        } else if mac & 0x400000 != 0 {
            2000
        } else if mac & 0x800000 != 0 {
            (self.r[MACECR] as usize & 0x3fff).max(1518) + tag_bytes
        } else {
            1518 + tag_bytes
        };
        let mut flags = if timeout { 1 << 22 } else { 0 };
        if self.r[MACECR] & (1 << 16) == 0 && checksum::crc(&data) != fcs {
            flags |= 1 << 24;
            self.count(RX_CRC_ERROR_PACKETS);
        }
        if data.len() + 4 > limit {
            flags |= 1 << 23;
        }
        if flags != 0 {
            if q & 16 == 0 || data.len() < 60 {
                return None;
            }
            flags |= 1 << 15;
        } else if data.len() < 60 {
            if q & 8 == 0 {
                return None;
            }
        } else if data[0] & 1 == 0 {
            self.count(RX_UNICAST_PACKETS_GOOD);
        }
        let mut vlan = 0;
        if tag_bytes > 0 && vtr & (1 << 24) != 0 && data.len() >= 16 {
            vlan = u32::from(u16::from_be_bytes([data[14], data[15]]));
            flags |= 1 << 25;
        }
        if tag_bytes == 8 && vtr >> 31 != 0 && data.len() >= 20 {
            vlan |= u32::from(u16::from_be_bytes([data[18], data[19]])) << 16;
            flags |= 1 << 25;
        }
        let mut ip = 0;
        if matches!(lt, 6 | 7) && data.len() >= 16 {
            ip = u32::from(u16::from_be_bytes([data[14], data[15]])) << 16;
            flags |= 1 << 26;
        } else if mac & (1 << 27) != 0 {
            ip = checksum::offload(&mut data, None);
            // RM0433 §58.11.3 p.2945 DIS_TCP_EF takes precedence over §58.5.6 p.2834.
            if ip & (checksum::HEADER | checksum::PAYLOAD) != 0 && q & 0x50 == 0 {
                return None;
            }
            flags |= 1 << 26;
        }
        if typ < 1536 && mac & 1 << 20 != 0 {
            data.truncate(14 + usize::from(typ));
        } else if typ < 1536 || mac & 1 << 21 == 0 {
            data.extend(fcs.to_le_bytes());
        }
        Some(Packet {
            data,
            status: [vlan, ip, da, flags | (1 << 27) | (lt << 16)],
            used: 0,
            ioc: false,
        })
    }
}
