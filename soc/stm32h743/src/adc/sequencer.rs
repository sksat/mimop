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
    pub(super) fifo: [(u32, bool); 8],
    len: u8,
    frozen: bool,
    last_jdr: usize,
}
impl Adc {
    pub(crate) fn packed(&self) -> bool {
        let ccr = self.common[0].ccr;
        matches!(ccr & DUAL, 1..=3 | 6 | 7) && ccr & (2 << 14) != 0
    }
    pub(crate) fn cdr2_enabled(&self) -> bool {
        self.packed() && self.common[0].ccr & DAMDF == 2 << 14
    }
    pub(crate) fn cdr2_request(&self) -> bool {
        let master = &self.units[0];
        let source = &self.units[usize::from(self.common[0].cdr2_slave)];
        self.common[0].clocks.bus
            && matches!(master.r[CFGR] & DMNGT, DMA_ONE_SHOT | DMA_CIRCULAR)
            && !master.scan.frozen
            && source.r[ISR] & (EOC | OVR) == EOC
    }
    /// Zero-based converter index. Single-transfer request, for each unread word.
    pub fn request(&self, i: usize) -> bool {
        if i < 2 && self.packed() && (i == 1 || self.units[1].r[ISR] & (EOC | OVR) != EOC) {
            return false;
        }
        self.units.get(i).is_some_and(|u| {
            self.common[i / 2].clocks.bus
                && matches!(u.r[CFGR] & DMNGT, DMA_ONE_SHOT | DMA_CIRCULAR)
                && u.r[ISR] & OVR == 0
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
            && u.r[CFGR] & DMNGT == DMA_ONE_SHOT
        {
            u.abort(0);
            // Unread results belong to the completed transfer. DR stays frozen.
            u.scan.len = 0;
            u.r[ISR] &= !EOC;
            u.scan.frozen = true;
        }
    }
}
impl Unit {
    fn last(&self, j: usize) -> u8 {
        if j == 0 {
            (self.r[SQR1] & SQR1_L) as u8
        } else {
            (self.r[JSQR] & JL) as u8
        }
    }
    fn channel(&self, j: usize, rank: u8) -> usize {
        let n = rank as usize + 1;
        let field = if j == 1 {
            self.r[JSQR] >> (3 + 6 * n)
        } else {
            self.r[SQR1 + n / 5] >> (6 * (n % 5))
        };
        (field & 31) as usize
    }
    pub(super) fn external(&self, j: usize) -> bool {
        self.polarity(j) != 0
    }
    pub(super) fn polarity(&self, j: usize) -> u32 {
        if j == 0 {
            field(self.r[CFGR], EXTEN)
        } else {
            field(self.r[JSQR], JEXTEN)
        }
    }
    pub(super) fn flush_injected(&mut self) {
        if self.r[CFGR] & JQDIS == 0 {
            let empty = self.r[CFGR] & JQM != 0;
            self.queue.flush(&mut self.r[JSQR], empty);
        }
    }
    pub(super) fn check_context(&self, i: usize, c: &Common) -> Result<bool, &'static str> {
        let mut missing = false;
        for rank in 0..=self.last(1) {
            missing |= self.check_input(i, self.channel(1, rank), c.ccr)?;
        }
        Ok(missing)
    }
    pub(super) fn arm(&mut self, i: usize, c: &Common, cmd: u32) -> Write {
        let cfg = self.r[CFGR];
        if i < 2
            && (!matches!(c.ccr & DUAL, 0..=3 | 5..=7 | 9)
                || c.ccr & DUAL != 0 && c.ccr & DAMDF == 1 << 14)
        {
            return Err("unsupported ADC dual mode");
        }

        let auto = cfg & JAUTO != 0;
        if auto
            && (cfg & (DISCEN | JDISCEN | JQDIS) != JQDIS
                || self.external(1)
                || cmd & JADSTART != 0)
        {
            return Err("unsupported ADC JAUTO with injected trigger, queue or discontinuous mode");
        }
        self.check_format()?;
        self.scan.bits = self.bits()?;
        let mut missing = auto && self.check_context(i, c)?;
        for (j, &bit) in START.iter().enumerate() {
            if cmd & bit == 0 {
                continue;
            }
            if j == 1 && cfg & JQDIS == 0 {
                self.r[CR] |= JADSTART;
                if self.queue.empty() {
                    continue;
                }
                let mut trial = self.clone();
                trial.queue.complete(&mut trial.r[JSQR], false);
                missing |= trial.check_context(i, c)?;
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
        if j == 0
            && self.external(0)
            && self.r[CFGR] & AUTDLY != 0
            && (busy || self.r[ISR] & JEOS != 0)
        {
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
        if j == 1 && self.r[CFGR2] & ROVSM != 0 {
            self.scan.sum[0] = 0;
            self.scan.count[0] = 0;
        }
        self.scan.group = j;
        self.begin(
            Phase::Latency,
            if busy {
                PREEMPT_HALF_CYCLES
            } else {
                TRIGGER_HALF_CYCLES + if j == 0 { self.slave_delay } else { 0 }
            },
        )
    }
    fn idle_or_resume(&mut self) {
        self.begin(Phase::Idle, 0);
        if self.scan.resume && !self.scan.wait {
            if self.scan.pending && self.r[ISR] & JEOS != 0 {
                return;
            }
            self.scan.pending = false;
            self.scan.resume = false;
            self.scan.group = 0;
            self.sampling()
        }
    }
    pub(super) fn interleaved_delay(&self, ccr: u32) -> Result<u32, &'static str> {
        let delay = (ccr & DELAY) >> 8;
        if delay > 8 {
            return Err("reserved ADC interleaving delay");
        }
        Ok(self.sample_duration(0) + (3 + 2 * delay).min(self.scan.bits + 1))
    }
    fn sampling(&mut self) {
        self.begin(Phase::Sample, self.sample_duration(self.scan.group))
    }
    fn sample_duration(&self, j: usize) -> u32 {
        let ch = self.channel(j, self.scan.rank[j]);
        let smp = self.r[SMPR1 + ch / 10] >> (3 * (ch % 10)) & 7;
        SAMPLE_HALF_CYCLES[smp as usize]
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
                    self.r[ISR] |= EOSMP
                }
                self.scan.sample = self.sample(i, ch, inputs);
                self.begin(Phase::Sar, sar_half_cycles(self.scan.bits));
                return;
            }
            _ => {}
        }
        let os = self.r[CFGR2];
        let triggered = j == 0 && os & (TROVS | ROVSE) == (TROVS | ROVSE);
        let target = if os & [ROVSE, JOVSE][j] != 0 {
            1 + field(os, OSVR)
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
        let cfg = self.r[CFGR];
        if j == 1 {
            self.scan.last_jdr = JDR1 + rank as usize;
            self.r[self.scan.last_jdr] = value;
            self.r[ISR] |= if end { JEOC | JEOS } else { JEOC };
            if end && cfg & JQDIS == 0 {
                self.queue.complete(&mut self.r[JSQR], cfg & JQM != 0);
                self.idle_or_resume();
            } else if end && cfg & JAUTO != 0 {
                if cfg & CONT != 0 {
                    self.scan.group = 0;
                    self.sampling();
                } else {
                    self.pause(0);
                }
            } else if end || cfg & JDISCEN != 0 {
                self.pause(j)
            } else {
                self.sampling()
            }
            return;
        }
        self.push(value, end);
        self.scan.subgroup += 1;
        let disc = cfg & DISCEN != 0 && u32::from(self.scan.subgroup) > field(cfg, DISCNUM);
        if end || disc || triggered {
            self.scan.subgroup = 0
        }
        if end && cfg & JAUTO != 0 {
            self.scan.group = 1;
            self.sampling();
        } else if triggered || disc || end && cfg & (DISCEN | CONT) != CONT {
            self.pause(j)
        } else if cfg & AUTDLY != 0 && self.r[ISR] & EOC != 0 {
            self.scan.wait = true;
            self.scan.resume = true;
            self.begin(Phase::Idle, 0)
        } else {
            self.sampling()
        }
    }
    fn pause(&mut self, j: usize) {
        if !self.external(j) {
            self.r[CR] &= !START[j]
        }
        self.idle_or_resume()
    }
    pub(super) fn acknowledge(&mut self) {
        if (self.scan.wait && self.r[ISR] & EOC == 0)
            || (self.scan.pending && self.r[ISR] & JEOS == 0)
        {
            self.scan.wait = false;
            if self.phase == Phase::Idle {
                self.idle_or_resume()
            }
        }
    }
    fn push(&mut self, value: u32, end: bool) {
        if self.r[CFGR] & OVRMOD != 0 {
            if self.scan.len != 0 {
                self.r[ISR] |= OVR
            }
            self.scan.len = 0;
        } else if self.scan.len == 8 || self.r[ISR] & OVR != 0 {
            self.r[ISR] |= OVR;
            return;
        }
        self.scan.fifo[self.scan.len as usize] = (value, end);
        self.scan.len += 1;
        if self.scan.len == 1 {
            self.present_head();
        }
    }

    // RM0433 Rev 9 §§25.4.24–25 and ADC_ISR tie EOC to new data in DR
    // and EOS to the last word becoming available there.
    // Despite Fig. 170, ST Community "STM32H743 ADC1 EOS flag will not be
    // set until I read the DR" (2020/2022) reports EOS on a four-rank scan
    // only after three DR reads or three EOC clears.
    fn present_head(&mut self) {
        if self.scan.len == 0 {
            self.r[ISR] &= !EOC;
        } else {
            self.r[ISR] |= EOC;
            if self.scan.fifo[0].1 {
                self.r[ISR] |= EOS;
            }
        }
    }

    pub(super) fn take_head(&mut self) {
        if self.scan.len != 0 {
            // PollForConversion can acknowledge the last word before GetValue.
            self.r[DR] = self.scan.fifo[0].0;
            self.scan.fifo.rotate_left(1);
            self.scan.len -= 1;
            self.present_head();
        }
        self.acknowledge();
    }

    pub(super) fn data_read(&mut self, k: usize) -> u32 {
        if k == DR {
            self.take_head();
        } else if k == self.scan.last_jdr && k >= JDR1 {
            self.r[ISR] &= !JEOC
        }
        self.r[k]
    }

    pub(super) fn accepts(&self, j: usize) -> bool {
        if j == 0 && (self.scan.frozen || self.scan.resume) {
            return false;
        }
        if self.r[CFGR] & AUTDLY != 0 && self.r[ISR] & [EOC, JEOS][j] != 0 {
            return false;
        }
        self.phase == Phase::Idle || self.scan.group != j
    }

    pub(super) fn valid_scan(&self, i: usize, c: &Common) -> bool {
        let s = &self.scan;
        if s.group > 1
            || s.len > 8
            || (s.len != 0) != (self.r[ISR] & EOC != 0)
            || s.frozen && s.len != 0
            || s.rank[0] > 15
            || s.rank[1] > 3
            || s.subgroup > 15
            || !matches!(s.last_jdr, 0 | JDR1..=JDR4)
            || s.sample > 65535
            || !matches!(s.bits, 0 | 8 | 10 | 12 | 14 | 16)
            || s.wait && (!s.resume || self.r[ISR] & EOC == 0)
            || s.pending && !s.resume
            || s.resume && self.r[CR] & ADSTART == 0
        {
            return false;
        }
        for (j, &bit) in START.iter().enumerate() {
            if s.count[j] >= 1024 || s.sum[j] > u32::from(s.count[j]) * 65535 {
                return false;
            }
            if j == 1 && self.r[CFGR] & JQDIS == 0 && self.queue.empty() {
                if s.rank[1] != 0 {
                    return false;
                }
                continue;
            }
            if self.r[CR] & bit != 0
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
            || (s.group == 1 && self.r[CFGR] & JAUTO != 0 && self.r[CR] & ADSTART != 0)
            || (self.r[CR] & START[s.group] != 0
                && (s.group != 0 || !s.frozen)
                && !(s.group == 1 && self.r[CFGR] & JQDIS == 0 && self.queue.empty()))
    }

    pub(super) fn sequence_boundary(&self) -> bool {
        self.phase == Phase::Sample
            && self.scan.group == 0
            && self.scan.rank[0] == 0
            && self.scan.count[0] == 0
    }
}
