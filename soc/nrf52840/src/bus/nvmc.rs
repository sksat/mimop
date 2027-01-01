use super::*;
const UICR: u32 = 0x10001000;
const PAGE: usize = 4096;
const ERASE_MS: u32 = 85;
#[derive(Serialize, Deserialize)]
enum Erase {
    Page(usize, u32),
    Uicr,
    All,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Nvmc {
    erase: Option<Erase>,
    flash_write: bool,
    queued: Option<(usize, u32)>,
    cache: u32,
    pub(super) tags: Vec<u32>,
    profile: [u32; 2],
    config: u32,
    partial_ms: u32,
    pub progress: Vec<u32>,
    pub due: Option<u64>,
}
impl Default for Nvmc {
    fn default() -> Self {
        Self {
            erase: None,
            flash_write: false,
            queued: None,
            cache: 0,
            tags: Vec::new(),
            profile: [0; 2],
            config: 0,
            partial_ms: 10,
            progress: vec![0; 256],
            due: None,
        }
    }
}
impl Nvmc {
    pub fn valid(&self) -> bool {
        self.cache & !257 == 0
            && (self.tags.is_empty() && self.cache & 256 == 0
                || self.tags.len().is_power_of_two() && self.tags.len() <= 1024)
            && self
                .queued
                .is_none_or(|(a, _)| self.flash_write && a < 1024 * 1024 && a.is_multiple_of(4))
            && (!self.flash_write || (self.due.is_some() && self.erase.is_none()))
            && self.erase.as_ref().is_none_or(|e| {
                self.due.is_some()
                    && match e {
                        Erase::Page(i, ms) => *i < 256 && (1..=127).contains(ms),
                        _ => true,
                    }
            })
            && self.progress.len() == 256
            && self.progress.iter().all(|&v| v < ERASE_MS)
            && self.config <= 2
            && self.partial_ms <= 127
    }
}
impl Bus {
    /// Choose a direct-mapped placement for the 2 KiB cache. The PS leaves geometry open.
    pub fn direct_mapped_icache(&mut self, line_bytes: usize) -> Result<(), &'static str> {
        if !line_bytes.is_power_of_two()
            || !(2..=2048).contains(&line_bytes)
            || self.nvmc.cache != 0
        {
            return Err("invalid line size or cache already enabled");
        }
        self.nvmc.tags = vec![u32::MAX; 2048 / line_bytes];
        Ok(())
    }
    #[inline]
    pub(crate) fn track_fetch(&mut self, pc: u32) -> bool {
        let n = &mut self.nvmc;
        if n.tags.is_empty() || n.cache & 1 == 0 {
            return false;
        }
        if pc < Self::FLASH_SIZE {
            let line = (pc as usize & 2047) * n.tags.len() / 2048;
            let tag = pc >> 11;
            let miss = usize::from(n.tags[line] != tag);
            n.tags[line] = tag;
            if n.cache & 256 != 0 {
                n.profile[miss] = n.profile[miss].saturating_add(1);
            }
        }
        true
    }
    pub fn flash_busy(&self) -> bool {
        self.nvmc.due.is_some()
    }
    fn program(&mut self, i: usize, v: u32) {
        for (byte, x) in self.flash[i..i + 4].iter_mut().zip(v.to_le_bytes()) {
            *byte &= x;
        }
        self.irq_dirty |= 1 << 15;
    }
    pub(super) fn complete_nvmc(&mut self) {
        let n = &mut self.nvmc;
        n.due = None;
        if let Some((i, v)) = n.queued.take() {
            n.due = Some(self.now.saturating_add(41 * 64));
            self.program(i, v);
        } else {
            n.flash_write = false;
            match n.erase.take() {
                Some(Erase::Page(i, ms)) => {
                    n.progress[i] += ms;
                    if n.progress[i] >= ERASE_MS {
                        self.flash[i * PAGE..(i + 1) * PAGE].fill(255);
                        n.progress[i] = 0;
                        self.irq_dirty |= 1 << 15;
                    }
                }
                Some(Erase::All) => {
                    self.uicr.fill(!0);
                    self.flash.fill(255);
                    n.progress.fill(0);
                    self.irq_dirty |= 1 << 15;
                }
                Some(Erase::Uicr) => self.uicr.fill(!0),
                None => {}
            }
        }
        self.schedule();
    }
    pub(super) fn nonvolatile(&mut self, a: u32, w: Option<u32>) -> Option<u32> {
        if a == 0x4001e514 && self.protected() && w == Some(1) {
            return Some(0);
        }
        if self.low_supply.contains(&true)
            && w.is_some()
            && matches!(a,0..=0xfffff|0x10001000..=0x10001fff)
        {
            return Some(0);
        }
        let n = &mut self.nvmc;

        let idle = n.due.is_none();
        let mut us = 41;
        if n.erase.is_some() && w.is_some() && matches!(a,0..=0xfffff | 0x10001000..=0x10001fff) {
            self.failure = Some(format!(
                "NVMC write during erase at {a:#010x} with READYNEXT=0"
            ));
            return None;
        }

        match a {
            0x4001e400 if w.is_none() => return Some(idle.into()),
            0x4001e408 if w.is_none() => {
                return Some((idle || (n.flash_write && n.queued.is_none())).into());
            }
            0x4001e540 if n.tags.is_empty() && w.is_some_and(|v| v & 256 != 0) => {
                self.failure = Some("unsupported NVMC cache profiling at 0x4001e540".into());
                return None;
            }
            0x4001e540 => {
                if w.is_some_and(|v| v & !257 != 0) {
                    return None;
                }
                let value = register(&mut n.cache, w, 257)?;
                if w.is_some() && n.cache & 1 == 0 {
                    n.tags.fill(u32::MAX);
                }
                return Some(value);
            }
            0x4001e548 | 0x4001e54c => {
                return register(&mut n.profile[usize::from(a == 0x4001e54c)], w, !0);
            }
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
            0..=0xfffff if n.config == 1 => {
                let i = a as usize;
                let v = w?;
                if n.progress[i / PAGE] != 0 {
                    return None;
                }
                if !idle {
                    if !n.flash_write || n.queued.is_some() {
                        return None;
                    }
                    n.queued = Some((i, v));
                    return Some(0);
                }
                n.flash_write = true;
                n.due = Some(self.now.saturating_add(41 * 64));
                self.program(i, v);
                self.schedule();
                return Some(0);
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
                us = ms * if partial { 1050 } else { 1000 };
                n.erase = Some(Erase::Page(addr / PAGE, ms));
            }
            0x4001e50c | 0x4001e514 if idle && n.config == 2 && w == Some(1) => {
                if a == 0x4001e50c {
                    us = 169000;
                    n.erase = Some(Erase::All);
                } else {
                    us = ERASE_MS * 1000;
                    n.erase = Some(Erase::Uicr);
                }
            }
            _ => return None,
        }
        n.due = Some(self.now.saturating_add(u64::from(us) * 64));

        self.schedule();
        Some(0)
    }
}
