use serde::{Deserialize, Serialize};

// DS00001989A §4.3 pp.81–102. Only configuration is retained, without wake events.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Mmd {
    wake: [u16; 3],
    filter: [u16; 8],
    mac: [u16; 3],
    delay: u16,
    thresholds: [u16; 2],
}

impl Default for Mmd {
    fn default() -> Self {
        Self {
            wake: [0; 3],
            filter: [0; 8],
            mac: [0xffff; 3],
            delay: 0x1000,
            thresholds: [0x249, 0x132],
        }
    }
}

impl Mmd {
    pub fn reset(&mut self) {
        // Deterministic power-on values for indeterminate thresholds (§4.3.16–17 pp.99–100).
        self.thresholds = Self::default().thresholds;
    }

    pub fn disabled(&self) -> bool {
        self.wake[0] & 0x8000 != 0
    }

    pub fn valid(&self) -> bool {
        self.wake[0] & !0xfb0f == 0
            && self.wake[1] & !0x87ff == 0
            && self.thresholds.iter().all(|&v| v <= 0x3ff)
    }

    pub fn read(&self, dev: u16, addr: u16) -> u16 {
        match (dev, addr) {
            (3 | 30, 5) => 0x88,
            (3 | 30, 6) => 0x4000,
            (3, 0x8010..=0x8012) => self.wake[usize::from(addr - 0x8010)],
            (3, 0x8021..=0x8028) => self.filter[usize::from(addr - 0x8021)],
            (3, 0x8061..=0x8063) => self.mac[usize::from(addr - 0x8061)],
            (3, 0x8064) => self.delay,
            (30, 8) => 0x8000,
            (30, 11 | 12) => self.thresholds[usize::from(addr - 11)],
            _ => 0,
        }
    }

    pub fn write(&mut self, dev: u16, addr: u16, value: u16) {
        match (dev, addr) {
            (3, 0x8010) => self.wake[0] = value & 0xfb0f,
            (3, 0x8011) => self.wake[1] = value & 0x87ff,
            (3, 0x8012) => self.wake[2] = value,
            (3, 0x8021..=0x8028) => self.filter[usize::from(addr - 0x8021)] = value,
            (3, 0x8061..=0x8063) => self.mac[usize::from(addr - 0x8061)] = value,
            (3, 0x8064) => self.delay = value,
            (30, 11 | 12) => self.thresholds[usize::from(addr - 11)] = value & 0x3ff,
            _ => {}
        }
    }
}
