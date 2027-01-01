//! TRNG, datasheet §12.12. The ring oscillator samples come from a deterministic
//! generator, so runs repeat and the numbers carry no entropy. Collection takes the
//! programmed time and passes through the decorrelator and the entropy checks.
use mimop_rp_common::write_kind::WriteKind;

const EHR_VALID: u32 = 1;
const CRNGT_ERR: u32 = 4;
const VN_ERR: u32 = 8;
const CRNGT_BYPASS: u32 = 4;
const VNC_BYPASS: u32 = 2;
const AUTOCORRELATE_BYPASS: u32 = 8;
const TRYS: u32 = 0x3fff;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Trng {
    source: u32,
    imr: u32,
    isr: u32,
    config: u32,
    enabled: bool,
    sample_cycles: u32,
    autocorrelation: u32,
    debug_control: u32,
    debug_enable: u32,
    /// The collected bits while `valid`, otherwise zero.
    ehr: [u32; 6],
    valid: bool,
    run: Option<Run>,
    /// Tick from which the remaining samples of `run` are counted.
    since: u64,
}
/// A collection of 192 bits whose outcome is known from the start.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Run {
    samples: u32,
    bits: [u32; 6],
    error: u32,
}
impl Default for Trng {
    fn default() -> Self {
        Self {
            source: 0x243f_6a88,
            imr: 15,
            isr: 0,
            config: 0,
            enabled: false,
            sample_cycles: 0xffff,
            autocorrelation: 0,
            debug_control: 0,
            debug_enable: 0,
            ehr: [0; 6],
            valid: false,
            run: None,
            since: 0,
        }
    }
}
impl Trng {
    fn sample(&mut self) -> bool {
        let x = &mut self.source;
        *x ^= *x << 13;
        *x ^= *x >> 17;
        *x ^= *x << 5;
        *x >> 31 != 0
    }
    /// The decorrelator keeps the first sample of each unequal pair (von Neumann).
    fn bit(&mut self, samples: &mut u32) -> bool {
        loop {
            *samples += 1;
            let first = self.sample();
            if self.debug_control & VNC_BYPASS != 0 {
                return first;
            }
            *samples += 1;
            if self.sample() != first {
                return first;
            }
        }
    }
    fn collect(&mut self) -> Run {
        let mut run = Run {
            samples: 0,
            bits: [0; 6],
            error: 0,
        };
        let (mut same, mut last, mut block) = (0, false, None);
        for i in 0..192 {
            let bit = self.bit(&mut run.samples);
            run.bits[i / 32] |= u32::from(bit) << (i % 32);
            same = if bit == last { same + 1 } else { 1 };
            last = bit;
            if same == 32 && self.debug_control & VNC_BYPASS == 0 {
                run.error = VN_ERR;
                break;
            }
            if i % 16 == 15 {
                let collected = run.bits[i / 32] >> (i % 32 - 15) & 0xffff;
                if block == Some(collected) && self.debug_control & CRNGT_BYPASS == 0 {
                    run.error = CRNGT_ERR;
                    break;
                }
                block = Some(collected);
            }
        }
        run
    }
    fn cycles(&self) -> u64 {
        u64::from(self.sample_cycles.max(1))
    }
    /// Collection runs while nothing waits for the firmware: a result or an error.
    pub(crate) fn collecting(&self) -> bool {
        self.enabled && !self.valid && self.isr & (CRNGT_ERR | VN_ERR) == 0
    }
    fn restart(&mut self, now: u64) {
        if self.collecting() && self.run.is_none() {
            self.run = Some(self.collect());
            self.since = now;
        }
    }
    fn finish(&self) -> Option<u64> {
        let run = self.run.as_ref().filter(|_| self.enabled)?;
        Some(
            self.since
                .saturating_add(u64::from(run.samples) * self.cycles()),
        )
    }
    /// Account for the samples taken so far before their interval or the source changes.
    fn settle_samples(&mut self, now: u64) {
        let cycles = self.cycles();
        if let Some(run) = self.run.as_mut().filter(|_| self.enabled) {
            let taken = now.saturating_sub(self.since) / cycles;
            run.samples -= taken as u32;
            self.since += taken * cycles;
        }
    }
    pub fn sync(&mut self, now: u64) {
        if self.finish().is_none_or(|t| t > now) {
            return;
        }
        let run = self.run.take().expect("a finished run");
        self.isr |= run.error;
        if run.error == 0 {
            self.ehr = run.bits;
            self.valid = true;
            self.isr |= EHR_VALID;
            if self.debug_control & AUTOCORRELATE_BYPASS == 0 && self.autocorrelation & TRYS != TRYS
            {
                self.autocorrelation += 1;
            }
        }
    }
    /// The tick of the next interrupt, if its source is unmasked.
    pub(crate) fn due(&self) -> u64 {
        if self.irq() {
            return 0;
        }
        match &self.run {
            Some(run) if (run.error | (EHR_VALID * u32::from(run.error == 0))) & !self.imr != 0 => {
                self.finish().unwrap_or(u64::MAX)
            }
            _ => u64::MAX,
        }
    }
    pub(crate) fn irq(&self) -> bool {
        self.isr & !self.imr != 0
    }
    pub(crate) fn defer(&mut self, ticks: u64) {
        self.since = self.since.saturating_add(ticks);
    }
    pub fn read(&mut self, off: u32, now: u64) -> u32 {
        self.sync(now);
        match off {
            0x100 => self.imr,
            0x104 => self.isr,
            0x10c => self.config,
            0x110 => self.valid.into(),
            0x114..=0x128 => {
                let value = self.ehr[(off as usize - 0x114) / 4];
                if off == 0x128 && self.valid {
                    self.ehr = [0; 6];
                    self.valid = false;
                    self.restart(now);
                }
                value
            }
            0x12c => self.enabled.into(),
            0x130 => self.sample_cycles,
            0x134 => self.autocorrelation,
            0x138 => self.debug_control,
            0x1b4 => self.debug_enable,
            0x1b8 => (self.enabled && self.run.is_some()).into(),
            _ => 0,
        }
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind, now: u64) {
        self.sync(now);
        let apply = |old: u32, mask: u32| kind.apply(old, value) & mask;
        match off {
            0x100 => self.imr = apply(self.imr, 15),
            // AUTOCORR_ERR clears only with a reset.
            0x108 => self.isr &= !(apply(0, 13)),
            0x10c => self.config = apply(self.config, 3),
            0x12c => {
                self.settle_samples(now);
                let enabled = apply(self.enabled.into(), 1) != 0;
                if enabled && !self.enabled {
                    self.since = now;
                }
                self.enabled = enabled;
            }
            0x130 => {
                self.settle_samples(now);
                self.sample_cycles = apply(self.sample_cycles, u32::MAX);
            }
            0x134 => self.autocorrelation = 0,
            0x138 => self.debug_control = apply(self.debug_control, 14),
            0x140 if apply(0, 1) != 0 => {
                *self = Self {
                    source: self.source,
                    ..Self::default()
                }
            }
            0x1b4 => self.debug_enable = apply(self.debug_enable, 1),
            0x1bc if !self.enabled => {
                self.run = None;
                self.valid = false;
                self.ehr = [0; 6];
            }
            _ => {}
        }
        self.restart(now);
    }
}
impl mimop::state::RestoreState for Trng {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        let consistent = self.source != 0
            && self.imr & !15 == 0
            && self.isr & !15 == 0
            && self.config & !3 == 0
            && self.debug_control & !14 == 0
            && self.debug_enable & !1 == 0
            && self.autocorrelation & !TRYS == 0
            && (self.valid || self.ehr == [0; 6]);
        if consistent {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("TRNG".into()))
        }
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    use WriteKind::Normal;

    fn streaming() -> Trng {
        let mut t = Trng::default();
        t.write(0x130, 0, Normal, 0);
        t.write(0x138, u32::MAX, Normal, 0);
        t.write(0x12c, 1, Normal, 0);
        t
    }

    // §12.12.4.1: 192 raw samples, one per cycle, then the last word restarts.
    #[test]
    fn raw_samples_stream_one_per_cycle() {
        let mut t = streaming();
        assert_eq!(t.read(0x138, 0), 14);
        assert_eq!((t.read(0x1b8, 191), t.read(0x114, 191)), (1, 0));
        assert_eq!((t.read(0x1b8, 192), t.read(0x110, 192)), (0, 1));
        let first: Vec<_> = (0..6).map(|i| t.read(0x114 + 4 * i, 200)).collect();
        assert!(first.iter().all(|&w| w != 0));
        assert_eq!((t.read(0x1b8, 200), t.read(0x110, 200)), (1, 0));
        assert_eq!(t.read(0x114, 391), 0);
        assert_ne!(t.read(0x114, 392), 0);
        assert_eq!(t.read(0x104, 392), 1);
    }

    #[test]
    fn decorrelator_takes_about_four_samples_per_bit() {
        let mut t = Trng::default();
        t.write(0x130, 25, Normal, 0);
        t.write(0x12c, 1, Normal, 0);
        t.write(0x100, 0, Normal, 0);
        let due = t.due();
        assert!((600 * 25..940 * 25).contains(&due), "{due}");
        assert!(!t.irq());
        t.sync(due);
        assert!(t.irq());
        assert_eq!(t.read(0x134, due), 1);
        t.write(0x108, 1, Normal, due);
        assert!(!t.irq());
        assert_eq!(t.read(0x110, due), 1);
    }

    #[test]
    fn source_pauses_and_the_bit_counter_resets_only_while_it_is_off() {
        let mut t = streaming();
        t.write(0x12c, 0, Normal, 100);
        assert_eq!((t.read(0x1b8, 5000), t.read(0x110, 5000)), (0, 0));
        t.write(0x12c, 1, Normal, 5000);
        assert_eq!(t.read(0x110, 5091), 0);
        t.write(0x1bc, 1, Normal, 5091);
        assert_eq!(t.read(0x110, 5092), 1);
        t.write(0x12c, 0, Normal, 5100);
        t.write(0x1bc, 1, Normal, 5100);
        assert_eq!((t.read(0x110, 5100), t.read(0x114, 5100)), (0, 0));
    }

    #[test]
    fn a_failed_check_shows_no_data_until_it_is_cleared() {
        // Equal neighbouring blocks turn up in about one run of 6000.
        let mut t = Trng::default();
        t.write(0x130, 1, Normal, 0);
        t.write(0x12c, 1, Normal, 0);
        let mut runs = 0;
        let now = loop {
            let now = t.finish().unwrap();
            if t.read(0x104, now) & CRNGT_ERR != 0 {
                break now;
            }
            t.read(0x128, now);
            runs += 1;
            assert!(runs < 100_000);
        };
        assert_eq!((t.read(0x110, now), t.read(0x114, now)), (0, 0));
        assert_eq!(t.read(0x1b8, now + 10_000), 0);
        t.write(0x108, CRNGT_ERR, Normal, now + 10_000);
        assert_eq!(t.read(0x1b8, now + 10_000), 1);
    }

    #[test]
    fn software_reset_restores_registers_but_not_the_numbers() {
        let mut t = streaming();
        let first = t.read(0x114, 192);
        t.write(0x140, 1, Normal, 200);
        assert_eq!((t.read(0x100, 200), t.read(0x130, 200)), (15, 0xffff));
        assert_eq!((t.read(0x12c, 200), t.read(0x114, 200)), (0, 0));
        t.write(0x130, 0, Normal, 200);
        t.write(0x138, 14, Normal, 200);
        t.write(0x12c, 1, Normal, 200);
        assert_ne!(t.read(0x114, 392), first);
    }
}
