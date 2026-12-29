//! RM0433 §25.4. Regular and injected ranks share one sampling/SAR engine.
use super::*;
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Scan {
    pub bits: u32,
    rank: [u8; 2],
    count: [u16; 2],
    sum: [u32; 2],
    group: usize,
    sample: u32,
    subgroup: u8,
    resume: bool,
    wait: bool,
    pending: bool,
    fifo: [u32; 8],
    len: u8,
    frozen: bool,
    last_jdr: usize,
}
impl Adc {
    /// Zero-based converter index. Single-transfer request, independent of EOC.
    pub fn request(&self, i: usize) -> bool {
        self.units.get(i).is_some_and(|u| {
            self.common[i / 2].clocks.bus
                && u.r[CFG] & 1 != 0
                && u.r[0] & 16 == 0
                && u.scan.len != 0
                && !u.scan.frozen
        })
    }
    pub fn burst_request(&self, i: usize) -> bool {
        self.request(i) && self.units[i].scan.len >= 4
    }
    /// Call after synchronizing to the final DMA beat.
    pub fn dma_done(&mut self, i: usize) {
        if let Some(u) = self.units.get_mut(i)
            && u.r[CFG] & 3 == 1
        {
            u.abort(0);
            // Unread results belong to the completed transfer. DR stays frozen.
            u.scan.len = 0;
            u.scan.frozen = true;
        }
    }
}
impl Unit {
    fn last(&self, j: usize) -> u8 {
        if j == 0 {
            (self.r[12] & 15) as u8
        } else {
            (self.r[19] & 3) as u8
        }
    }
    fn channel(&self, j: usize, rank: u8) -> usize {
        let n = rank as usize + 1;
        let field = if j == 1 {
            self.r[19] >> (3 + 6 * n)
        } else {
            self.r[12 + n / 5] >> (6 * (n % 5))
        };
        (field & 31) as usize
    }
    pub(super) fn external(&self, j: usize) -> bool {
        if j == 0 {
            self.r[CFG] & 0xc00 != 0
        } else {
            self.r[19] & 0x180 != 0
        }
    }
    pub(super) fn arm(&mut self, i: usize, c: &Common, cmd: u32) -> Write {
        let cfg = self.r[CFG];
        if i < 2 && c.ccr & 31 != 0 {
            return Err("unsupported ADC dual mode");
        }
        if cfg & 3 == 2 {
            return Err("unsupported ADC DFSDM");
        }
        if cfg & (1 << 25) != 0 {
            return Err("unsupported ADC JAUTO");
        }
        if cfg & CAL == 0 {
            return Err("unsupported ADC injected queue");
        }
        self.check_format()?;
        self.scan.bits = self.bits()?;
        let mut missing = false;
        for j in 0..2 {
            let bit = 4 << j;
            if cmd & bit == 0 {
                continue;
            }
            for rank in 0..=self.last(j) {
                missing |= self.check_input(i, self.channel(j, rank), c.ccr)?;
            }
            if self.scan.rank[j] > self.last(j) {
                self.clear_rank(j)
            }
            if j == 0 {
                self.scan.frozen = false;
            }
            self.r[CR] |= bit;
            if self.external(j) {
                self.source(j)?;
                continue;
            }
            self.launch(j);
        }
        Ok(missing.then_some(Limit::MissingPcsel))
    }
    pub(super) fn clear_rank(&mut self, j: usize) {
        self.scan.rank[j] = 0;
        self.scan.sum[j] = 0;
        self.scan.count[j] = 0;
    }
    pub(super) fn abort(&mut self, j: usize) {
        self.clear_rank(j);
        if j == 0 {
            self.scan.subgroup = 0;
            self.scan.resume = false;
            self.scan.wait = false;
            self.scan.pending = false;
        }
        if self.scan.group == j && matches!(self.phase, Phase::Latency | Phase::Sample | Phase::Sar)
        {
            self.idle_or_resume()
        }
    }
    pub(super) fn launch(&mut self, j: usize) {
        let busy = self.phase != Phase::Idle;
        if j == 0 && self.external(0) && self.r[CFG] & 16384 != 0 && (busy || self.r[0] & 64 != 0) {
            self.scan.pending = true;
            self.scan.resume = true;
            return;
        }
        if busy && j == self.scan.group {
            return;
        }
        if busy {
            self.scan.resume = true;
            if j == 0 {
                return;
            }
        }
        if j == 1 && self.r[4] & 1024 != 0 {
            self.scan.sum[0] = 0;
            self.scan.count[0] = 0;
        }
        self.scan.group = j;
        self.begin(Phase::Latency, if busy { 6 } else { 4 })
    }
    fn idle_or_resume(&mut self) {
        self.begin(Phase::Idle, 0);
        if self.scan.resume && !self.scan.wait {
            if self.scan.pending && self.r[0] & 64 != 0 {
                return;
            }
            self.scan.pending = false;
            self.scan.resume = false;
            self.scan.group = 0;
            self.sampling()
        }
    }
    fn sampling(&mut self) {
        let j = self.scan.group;
        let ch = self.channel(j, self.scan.rank[j]);
        let smp = self.r[5 + ch / 10] >> (3 * (ch % 10)) & 7;
        self.begin(
            Phase::Sample,
            [3, 5, 17, 33, 65, 129, 775, 1621][smp as usize],
        )
    }
    pub(super) fn conversion(&mut self, i: usize, inputs: &Inputs) {
        let j = self.scan.group;
        let rank = self.scan.rank[j];
        let ch = self.channel(j, rank);
        match self.phase {
            Phase::Latency => {
                self.sampling();
                return;
            }
            Phase::Sample => {
                if j == 0 {
                    self.r[0] |= 2
                }
                self.scan.sample = self.sample(i, ch, inputs);
                self.begin(Phase::Sar, self.scan.bits + 1);
                return;
            }
            _ => {}
        }
        let os = self.r[4];
        let triggered = j == 0 && os & 513 == 513;
        let target = if os & (1 << j) != 0 {
            1 + (os >> 16 & 1023)
        } else {
            1
        };
        self.scan.sum[j] += self.scan.sample;
        self.scan.count[j] += 1;
        if u32::from(self.scan.count[j]) < target {
            if triggered {
                self.pause(j)
            } else {
                self.sampling()
            }
            return;
        }
        let value = self.result(ch as u32, j, self.scan.sum[j]);
        self.scan.count[j] = 0;
        self.scan.sum[j] = 0;
        let end = rank == self.last(j);
        self.scan.rank[j] = if end { 0 } else { rank + 1 };
        let cfg = self.r[CFG];
        if j == 1 {
            self.scan.last_jdr = 32 + rank as usize;
            self.r[self.scan.last_jdr] = value;
            self.r[0] |= if end { 96 } else { 32 };
            if end || cfg & (1 << 20) != 0 {
                self.pause(j)
            } else {
                self.sampling()
            }
            return;
        }
        self.push(value);
        if end {
            self.r[0] |= 8
        }
        self.scan.subgroup += 1;
        let disc = cfg & 65536 != 0 && u32::from(self.scan.subgroup) > (cfg >> 17 & 7);
        if end || disc || triggered {
            self.scan.subgroup = 0
        }
        if triggered || disc || end && cfg & 0x12000 != 8192 {
            self.pause(j)
        } else if cfg & 16384 != 0 && self.r[0] & 4 != 0 {
            self.scan.wait = true;
            self.scan.resume = true;
            self.begin(Phase::Idle, 0)
        } else {
            self.sampling()
        }
    }
    fn pause(&mut self, j: usize) {
        if !self.external(j) {
            self.r[CR] &= !(4 << j)
        }
        self.idle_or_resume()
    }
    pub(super) fn acknowledge(&mut self) {
        if (self.scan.wait && self.r[0] & 4 == 0) || (self.scan.pending && self.r[0] & 64 == 0) {
            self.scan.wait = false;
            if self.phase == Phase::Idle {
                self.idle_or_resume()
            }
        }
    }
    fn push(&mut self, value: u32) {
        if self.r[CFG] & 4096 != 0 {
            if self.scan.len != 0 {
                self.r[0] |= 16
            }
            self.scan.len = 0;
        } else if self.scan.len == 8 || self.r[0] & 16 != 0 {
            self.r[0] |= 16;
            return;
        }
        self.scan.fifo[self.scan.len as usize] = value;
        self.scan.len += 1;
        self.r[0] |= 4;
    }
    pub(super) fn data_read(&mut self, k: usize) -> u32 {
        if k == 16 {
            if self.scan.len != 0 && !self.scan.frozen {
                self.r[16] = self.scan.fifo[0];
                self.scan.fifo.rotate_left(1);
                self.scan.len -= 1;
            }
            self.r[0] &= !4;
            self.acknowledge();
        } else if k == self.scan.last_jdr && k >= 32 {
            self.r[0] &= !32
        }
        self.r[k]
    }
}

impl Unit {
    pub(super) fn accepts(&self, j: usize) -> bool {
        if j == 0 && (self.scan.frozen || self.scan.resume) {
            return false;
        }
        if self.r[CFG] & 16384 != 0 && self.r[0] & [4, 64][j] != 0 {
            return false;
        }
        self.phase == Phase::Idle || self.scan.group != j
    }
}

impl Unit {
    pub(super) fn valid_scan(&self, i: usize, c: &Common) -> bool {
        let s = &self.scan;
        if s.group > 1
            || s.len > 8
            || s.rank[0] > 15
            || s.rank[1] > 3
            || s.subgroup > 15
            || !matches!(s.last_jdr, 0 | 32..=35)
            || s.sample > 65535
            || !matches!(s.bits, 0 | 8 | 10 | 12 | 14 | 16)
            || s.wait && (!s.resume || self.r[0] & 4 == 0)
            || s.pending && !s.resume
            || s.resume && self.r[CR] & 4 == 0
        {
            return false;
        }
        for j in 0..2 {
            if s.count[j] >= 1024 || s.sum[j] > u32::from(s.count[j]) * 65535 {
                return false;
            }
            if self.r[CR] & (4 << j) != 0
                && (self.bits() != Ok(s.bits)
                    || s.rank[j] > self.last(j)
                    || self.external(j) && self.source(j).is_err()
                    || (0..=self.last(j))
                        .any(|rank| self.check_input(i, self.channel(j, rank), c.ccr).is_err()))
            {
                return false;
            }
        }
        !matches!(self.phase, Phase::Latency | Phase::Sample | Phase::Sar)
            || (self.r[CR] & (4 << s.group) != 0 && (s.group != 0 || !s.frozen))
    }
}

impl Unit {
    pub(super) fn sequence_boundary(&self) -> bool {
        self.phase == Phase::Sample
            && self.scan.group == 0
            && self.scan.rank[0] == 0
            && self.scan.count[0] == 0
    }
}
