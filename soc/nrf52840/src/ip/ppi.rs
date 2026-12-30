use super::*;
const CHEN: u32 = 0x500;
const CHENSET: u32 = 0x504;
const CHENCLR: u32 = 0x508;
const CH: u32 = 0x510;
const CHG: u32 = 0x800;
const FORK: u32 = 0x910;
#[derive(Default, Serialize, Deserialize)]
pub struct Ppi {
    enabled: u32,
    channels: [[u32; 2]; 20],
    groups: [u32; 6],
    fork: [u32; 32],
}
impl Ppi {
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        let v = w.unwrap_or(0);
        let reg = match o {
            CHEN => &mut self.enabled,
            CHENSET => {
                self.enabled |= v;
                return Some(self.enabled);
            }
            CHENCLR => {
                self.enabled &= !v;
                return Some(self.enabled);
            }
            _ if let Some(i) = index(o, 0, 12) => {
                if v & 1 != 0 {
                    let mask = self.groups[i / 2];
                    if i % 2 == 0 {
                        self.enabled |= mask
                    } else {
                        self.enabled &= !mask
                    }
                }
                return Some(0);
            }
            _ if let Some(i) = index(o, CH, 40) => &mut self.channels[i / 2][i % 2],
            _ if let Some(i) = index(o, CHG, 6) => &mut self.groups[i],
            _ => &mut self.fork[index(o, FORK, 32)?],
        };
        if w.is_some() {
            *reg = v
        }
        Some(*reg)
    }
    pub fn endpoints(o: u32) -> Option<bool> {
        if index(o, FORK, 32).is_some() {
            Some(true)
        } else {
            index(o, CH, 40).map(|i| i % 2 == 1)
        }
    }
    pub fn route(&self, event: u32, fixed: &[[u32; 2]; 12], tasks: &mut Vec<u32>) {
        for (i, &[eep, tep]) in self.channels.iter().chain(fixed).enumerate() {
            if self.enabled & (1 << i) != 0 && event == eep {
                tasks.extend([tep, self.fork[i]].into_iter().filter(|&t| t != 0))
            }
        }
    }
}
