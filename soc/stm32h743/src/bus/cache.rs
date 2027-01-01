//! PM0253 §4.8. Deterministic round-robin replacement, no speculative fills.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Line {
    base: Option<u32>,
    bytes: [u8; 32],
    dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Array {
    lines: Vec<Line>,
    next: Vec<usize>,
}
impl Array {
    fn new(ways: usize) -> Self {
        Self {
            lines: vec![Line::default(); 512],
            next: vec![0; 512 / ways],
        }
    }
    fn set(&self, base: u32) -> usize {
        (base as usize / 32) % self.next.len()
    }
    fn lookup(&self, base: u32) -> Option<usize> {
        let set = self.set(base);
        (set..512)
            .step_by(self.next.len())
            .find(|&i| self.lines[i].base == Some(base))
    }
    fn victim(&mut self, base: u32) -> usize {
        let set = self.set(base);
        let sets = self.next.len();
        if let Some(i) = (set..512)
            .step_by(sets)
            .find(|&i| self.lines[i].base.is_none())
        {
            return i;
        }
        let i = set + sets * self.next[set];
        self.next[set] = (self.next[set] + 1) % (512 / sets);
        i
    }
    fn valid(&self, ways: usize) -> bool {
        self.lines.len() == 512
            && self.next.len() == 512 / ways
            && self.next.iter().all(|&n| n < ways)
            && self.lines.iter().enumerate().all(|(i, l)| match l.base {
                None => !l.dirty,
                Some(a) => {
                    a & 31 == 0
                        && self.lookup(a) == Some(i)
                        && (matches!(a >> 28, 6 | 7 | 12 | 13)
                            || m::window(a, 32)
                                .is_some_and(|(b, _)| matches!(b, 3..=5) || b == 0 && !l.dirty))
                        && (ways == 4 || !l.dirty)
                }
            })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Caches {
    instruction: Array,
    data: Array,
}
impl Caches {
    pub(super) fn valid(&self) -> bool {
        self.instruction.valid(2) && self.data.valid(4)
    }
}
impl Stm32h743Bus {
    /// Enable the M7 cache model. Firmware still controls CCR.IC and CCR.DC.
    pub fn enable_exact_cache(&mut self) {
        self.caches.get_or_insert_with(|| {
            Box::new(Caches {
                instruction: Array::new(2),
                data: Array::new(4),
            })
        });
        self.refresh_memory_mode();
    }
    fn clean_line(&mut self, line: &mut Line) {
        if !line.dirty {
            return;
        }
        let base = line.base.unwrap();
        let Some((bank, pos)) = m::window(base, 32) else {
            // Never translate dirty RAM into NOR command cycles after remapping.
            if !self.cacheable_fmc(base, Some(0)) {
                self.attention
                    .set_unsupported(format!("FMC cache writeback unavailable at {base:#x}"));
                return;
            }
            self.wait_fmc(base, 32, true);
            for k in (0..32).step_by(4) {
                let v = read_bytes(&line.bytes, k, 4);
                if self
                    .external_access(base + k as u32, AccessWidth::Word, Some(v))
                    .is_err()
                {
                    self.attention
                        .set_unsupported(format!("FMC cache writeback failed at {base:#x}"));
                    return;
                }
            }
            line.dirty = false;
            return;
        };
        if !self.ram_checks.is_empty() {
            self.ram_checks
                .retain(|a, _| !(*a >= base && *a < base + 32));
        }
        self.memory[bank][pos..pos + 32].copy_from_slice(&line.bytes);
        line.dirty = false;
    }
    pub(super) fn maintain(&mut self, op: u32, value: u32) {
        let Some(mut c) = self.caches.take() else {
            return;
        };
        let base = value & !31;
        match op {
            0xf50 => c.instruction.lines.fill(Line::default()),
            0xf58 => {
                if let Some(i) = c.instruction.lookup(base) {
                    c.instruction.lines[i] = Line::default();
                }
            }
            0xf5c | 0xf60 | 0xf64 | 0xf68 | 0xf6c | 0xf70 | 0xf74 => {
                let i = if matches!(op, 0xf60 | 0xf6c | 0xf74) {
                    Some((value >> 30) as usize * 128 + c.data.set(base))
                } else {
                    c.data.lookup(base)
                };
                if let Some(i) = i {
                    let line = &mut c.data.lines[i];
                    if op >= 0xf64 {
                        self.clean_line(line);
                    }
                    if !matches!(op, 0xf64 | 0xf68 | 0xf6c) {
                        *line = Line::default();
                    }
                }
            }
            _ => {}
        }
        self.caches = Some(c);
    }
    pub(super) fn cached(
        &mut self,
        scs: &crate::scs::Scs,
        a: u32,
        width: AccessWidth,
        store: Option<u32>,
        instruction: bool,
    ) -> Option<u32> {
        if scs.ccr() & (1 << if instruction { 17 } else { 16 }) == 0 {
            return None;
        }
        let n = mimop::bus::width_bytes(width);
        let internal = m::window(a, n);
        let (bank, pos) = internal.unwrap_or((usize::MAX, a as usize));
        if internal.is_some() && !matches!(bank, 0 | 3..=5)
            || !a.is_multiple_of(n)
            || bank == 0 && (store.is_some() || !self.flash_if.readable(pos & !31, 32))
        {
            return None;
        }
        let attr = scs.mpu().and_then(|m| m.region_attributes(a));
        let policy = match attr {
            None if bank == 0 => 2,
            None if a >= 0xc0000000 => return None,
            None => 1,
            Some(r) if r & (1 << 18) != 0 => return None,
            Some(r) => match (r >> 19 & 7, r >> 16 & 3) {
                (0, 2) => 2,
                (0, 3) => 3,
                (1, 3) => 1,
                (4..=7, p) => p,
                _ => 0,
            },
        };
        if policy == 0 {
            return None;
        }
        let base = a & !31;
        let c = self.caches.as_ref()?;
        let hit = if instruction { &c.instruction } else { &c.data }.lookup(base);
        if hit.is_none() && store.is_some() && policy != 1 {
            return None;
        }
        if internal.is_none()
            && (!self.cacheable_fmc(a, store) || hit.is_none() && !self.cacheable_fmc(a, None))
        {
            return None;
        }
        let mut c = self.caches.take().unwrap();
        let array = if instruction {
            &mut c.instruction
        } else {
            &mut c.data
        };
        let i = hit.unwrap_or_else(|| {
            let i = array.victim(base);
            let l = &mut array.lines[i];
            self.clean_line(l);
            l.base = Some(base);
            let p = pos & !31;
            if internal.is_none() {
                self.wait_fmc(base, 32, false);
                for k in (0..32).step_by(4) {
                    let word = self
                        .external_access(base + k as u32, AccessWidth::Word, None)
                        .expect("validated aligned FMC line");
                    l.bytes[k..k + 4].copy_from_slice(&word.to_le_bytes());
                }
            } else if bank != 0 && !self.ram_checks.is_empty() {
                for k in (0..32).step_by(8) {
                    l.bytes[k..k + 8]
                        .copy_from_slice(&self.ecc_access(bank, p + k, 8, false).to_le_bytes());
                }
            } else {
                l.bytes.copy_from_slice(&self.memory[bank][p..p + 32]);
            }
            i
        });
        let line = &mut array.lines[i];
        let offset = pos & 31;
        let n = n as usize;
        let result = if let Some(v) = store {
            line.bytes[offset..offset + n].copy_from_slice(&v.to_le_bytes()[..n]);
            line.dirty |= policy != 2;
            (policy != 2).then_some(0)
        } else {
            Some(read_bytes(&line.bytes, offset, n))
        };
        self.caches = Some(c);
        result
    }
}
