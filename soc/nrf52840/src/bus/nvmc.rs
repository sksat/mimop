use super::*;
const UICR: u32 = 0x10001000;
const PAGE: usize = 4096;
const ERASE_MS: u32 = 85;
#[derive(Serialize, Deserialize)]
pub(super) struct Nvmc {
    config: u32,
    partial_ms: u32,
    pub progress: Vec<u32>,
    pub due: Option<u64>,
}
impl Default for Nvmc {
    fn default() -> Self {
        Self {
            config: 0,
            partial_ms: 10,
            progress: vec![0; 256],
            due: None,
        }
    }
}
impl Nvmc {
    pub fn valid(&self) -> bool {
        self.progress.len() == 256
            && self.progress.iter().all(|&v| v < ERASE_MS)
            && self.config <= 2
            && self.partial_ms <= 127
    }
}
impl Bus {
    pub(super) fn nonvolatile(&mut self, a: u32, w: Option<u32>) -> Option<u32> {
        let n = &mut self.nvmc;
        let idle = n.due.is_none();
        let mut us = 41;
        let mut code = false;
        match a {
            0x4001e400 | 0x4001e408 if w.is_none() => return Some(idle.into()),
            0x4001e504 => return register(&mut n.config, w, 2),
            0x4001e51c => return register(&mut n.partial_ms, w, 127),
            0x10001014..=0x100010fc | 0x10001200..=0x10001210 | 0x10001304 => {
                let word = &mut self.uicr[((a - UICR) / 4) as usize];
                if w.is_none() {
                    return Some(*word);
                }
                if !idle || n.config != 1 {
                    return None;
                }
                *word &= w?;
            }
            0..=0xfffff if idle && n.config == 1 => {
                let i = a as usize;
                let v = w?;
                for (byte, x) in self.flash[i..i + 4].iter_mut().zip(v.to_le_bytes()) {
                    *byte &= x;
                }
                n.progress[i / PAGE] = 0;
                code = true;
            }
            0x4001e508 | 0x4001e510 | 0x4001e518 if idle && n.config == 2 => {
                let addr = w? as usize;
                if addr >= self.flash.len() || !addr.is_multiple_of(PAGE) {
                    return None;
                }
                let partial = a == 0x4001e518;
                let ms = if partial { n.partial_ms } else { ERASE_MS };
                if ms == 0 {
                    return None;
                }
                us = ms * 1000;
                let total = &mut n.progress[addr / PAGE];
                *total += ms;
                if *total >= ERASE_MS {
                    self.flash[addr..addr + PAGE].fill(255);
                    *total = 0;
                    code = true;
                }
            }
            0x4001e50c | 0x4001e514 if idle && n.config == 2 && w == Some(1) => {
                self.uicr.fill(!0);
                us = ERASE_MS * 1000;
                if a == 0x4001e50c {
                    self.flash.fill(255);
                    n.progress.fill(0);
                    us = 173000;
                    code = true;
                }
            }
            _ => return None,
        }
        n.due = Some(self.now.saturating_add(u64::from(us) * 64));
        if code {
            self.irq_dirty |= 1 << 15;
        }
        self.schedule();
        Some(0)
    }
}
