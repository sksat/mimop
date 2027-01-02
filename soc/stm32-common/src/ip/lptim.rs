//! Low-power timer (RM0444 §§26.4, 26.7). All elapsed time is measured in CPU ticks.
use super::merge;
use mimop::time::Tick;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Timer {
    isr: u32,
    ier: u32,
    cfgr: u32,
    mux: u32,
    cr: u32,
    counter: u32,
    programmed: [u32; 2],
    active: [u32; 2],
    pending: u32,
    reset: u8,
    /// Kernel clocks until the written ENABLE takes effect.
    enabling: u8,
    /// Kernel clocks until a started counter runs.
    starting: u8,
    armed: bool,
    running: bool,
    once: bool,
    routed: bool,
    down: bool,
    set: bool,
    pins: [bool; 3],
    raw: [bool; 3],
    filter: [u8; 3],
    phase: u64,
    prescale: u64,
    anchor: u64,
    cpu: u64,
    rate: u64,
    gate: bool,
}

/// Allocate low-power counters only when firmware accesses their registers.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Lptim(Option<Box<[Timer; 5]>>);

impl Lptim {
    /// Whether clock changes have to be propagated.
    pub fn configured(&self) -> bool {
        self.0.is_some()
    }
    /// Synchronize before changing the kernel source or entering Stop.
    pub fn clock(&mut self, i: usize, now: Tick, cpu: u32, rate: u32, gate: bool, reset: bool) {
        self.clock_ratio(i, now, (cpu.into(), rate.into()), gate, reset);
    }
    /// Preserve fractional CPU ticks per kernel clock across PLL dividers.
    pub fn clock_ratio(
        &mut self,
        i: usize,
        now: Tick,
        (cpu, rate): (u64, u64),
        gate: bool,
        reset: bool,
    ) {
        let t = &mut self
            .0
            .get_or_insert_with(|| Box::new(std::array::from_fn(|_| Timer::reset())))[i];
        t.sync(now);
        if reset {
            *t = Timer {
                anchor: now.0,
                ..Timer::reset()
            };
        }
        if cpu != t.cpu || rate != t.rate {
            t.phase = 0;
        }
        t.cpu = cpu;
        t.rate = rate;
        t.gate = gate;
    }
    /// Earliest unasserted interrupt or output transition.
    #[inline]
    pub fn deadline(&self) -> Option<Tick> {
        self.0.as_deref().and_then(Self::earliest)
    }
    // Most firmware leaves the LPTIMs unused, and every boundary asks for the deadline.
    #[cold]
    fn earliest(timers: &[Timer; 5]) -> Option<Tick> {
        timers.iter().filter_map(Timer::deadline).min()
    }
    /// Interrupt line after IER masking.
    pub fn irq(&self, i: usize) -> bool {
        self.0.as_ref().is_some_and(|a| a[i].ier & a[i].isr != 0)
    }
    /// Current register value with lazy counter synchronization.
    pub fn read(&self, i: usize, off: u32, now: Tick) -> u32 {
        let Some(t) = self.0.as_ref().map(|a| &a[i]).filter(|t| t.gate) else {
            return 0;
        };
        let mut t = t.clone();
        t.sync(now);
        match off {
            0 => t.isr,
            8 => t.ier,
            12 => t.cfgr,
            16 => t.cr,
            20 => t.programmed[0],
            24 => t.programmed[1],
            28 => t.counter,
            32 if i == 0 => t.mux & 1 | ((t.mux >> 3) & 2),
            32 | 36 => t.mux,
            _ => 0,
        }
    }
    /// Only CPU accesses consume a reset-on-read count.
    pub fn read_apb(&mut self, i: usize, off: u32, now: Tick) -> u32 {
        if off == 28
            && let Some(t) = self.0.as_mut().map(|a| &mut a[i])
            && t.gate
            && t.cr & 17 == 17
        {
            t.sync(now);
            return std::mem::take(&mut t.counter);
        }
        self.read(i, off, now)
    }
    /// Apply an APB write to an enabled instance.
    pub fn write(
        &mut self,
        i: usize,
        off: u32,
        v: u32,
        lanes: u32,
        now: Tick,
    ) -> Result<(), &'static str> {
        let t = &mut self
            .0
            .get_or_insert_with(|| Box::new(std::array::from_fn(|_| Timer::reset())))[i];
        t.sync(now);
        if !t.gate {
            return Ok(());
        }
        match off {
            4 => t.isr &= !(v & lanes & 127),
            8 => t.ier = merge(t.ier, v, lanes, 127),
            12 if t.cr & 1 == 0 => {
                t.cfgr = merge(t.cfgr, v, lanes, 0x01fe_eedf);
            }
            16 => {
                let n = merge(t.cr, v, lanes, 31);
                if n & 1 != 0 && t.cr & 1 == 0 {
                    t.enabling = 2;
                }
                t.cr = if n & 1 == 0 { 0 } else { n & 25 };
                if n & 1 == 0 {
                    t.armed = false;
                    t.running = false;
                    t.counter = 0;
                    t.phase = 0;
                    t.prescale = 0;
                    t.set = false;
                    t.pending = 0;
                    t.reset = 0;
                    t.enabling = 0;
                    t.starting = 0;
                } else {
                    if n & 8 != 0 {
                        t.reset = 3;
                    }
                    if n & 6 != 0 {
                        t.once = n & 2 != 0;
                        t.armed = true;
                        if !t.running {
                            t.running = t.cfgr & (3 << 17) == 0;
                            if t.running {
                                t.starting = 3;
                            }
                            t.counter = 0;
                            t.prescale = 0;
                            t.set = false;
                        }
                    }
                }
            }
            20 | 24 if t.cr & 1 != 0 => {
                let j = ((off - 20) / 4) as usize;
                if t.pending & (8 << j) != 0 {
                    return Err("unsupported: LPTIM write before synchronization");
                }
                t.programmed[j] = merge(t.programmed[j], v, lanes, 65535);
                t.pending |= 8 << j;
            }
            32 | 36 => {
                let (value, lanes, mask) = match (off, i) {
                    (32, 0) => (v & 1 | (v & 2) << 3, lanes & 1 | (lanes & 2) << 3, 0x11),
                    (36, 0 | 1) => (v, lanes, 0x33),
                    (_, 0..=2) => (v, lanes, 3),
                    _ => return Ok(()),
                };
                t.mux = merge(t.mux, value, lanes, mask);
                for pin in 0..2 {
                    if t.mux >> (4 * pin) & 3 != 0 {
                        t.sample(pin, false);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Schedule waveform edges only for observed outputs.
    pub fn route(&mut self, i: usize, routed: bool) {
        if let Some(a) = self.0.as_mut() {
            a[i].routed = routed;
        }
    }
    /// Level of the alternate function output. WAVPOL acts even before ENABLE
    /// (RM0444 §26.4.10).
    pub fn output(&self, i: usize) -> Option<bool> {
        Some(self.0.as_ref()?[i].level())
    }
    /// RM0433 tables 360–362 connect LPTIM3..5 to the other timer outputs.
    pub fn cascade(&mut self, now: Tick) {
        let Some(a) = self.0.as_mut() else { return };
        for t in a.iter_mut() {
            t.sync(now);
        }
        for i in 2..5 {
            let source = 1 + (a[i].cfgr >> 13 & 7) as usize;
            if a[i].cfgr & (3 << 17) == 0 || source >= 5 || source == i {
                continue;
            }
            a[source].routed = true;
            let high = a[source].level();
            a[i].sample(2, high);
        }
    }
    /// COMP1 and COMP2 can feed both the trigger and the pulse counter.
    pub fn comparators(&mut self, levels: u32, now: Tick) {
        let Some(a) = self.0.as_mut() else {
            return;
        };
        for (i, t) in a[..2].iter_mut().enumerate() {
            let sel = t.cfgr >> 13 & 7;
            if sel < 6 && t.mux == 0 {
                continue;
            }
            t.sync(now);
            if sel >= 6 {
                t.sample(2, levels & (1 << (sel - 6)) != 0);
            }
            if i == 0 {
                if t.mux & 3 == 1 {
                    t.sample(0, levels & 1 != 0);
                }
                if t.mux >> 4 & 3 == 1 {
                    t.sample(1, levels & 2 != 0);
                }
            } else if t.mux & 3 != 0 {
                t.sample(0, levels & t.mux & 3 != 0);
            }
        }
    }
    /// Sample the RTC signals connected to each trigger mux.
    pub fn rtc(&mut self, levels: [u32; 2], now: Tick) {
        let Some(a) = self.0.as_mut() else { return };
        for (t, levels) in a.iter_mut().zip(levels) {
            let sel = t.cfgr >> 13 & 7;
            if (1..=5).contains(&sel) {
                t.sync(now);
                t.sample(2, levels & (1 << (sel - 1)) != 0);
            }
        }
    }
    /// Instances whose trigger or input comes from an SAI (RM0433 tables 360–362, §43.7.10).
    fn audio_routes(&self) -> impl Iterator<Item = (usize, usize, u8)> + '_ {
        self.0.iter().flat_map(|timers| {
            timers.iter().enumerate().skip(2).flat_map(|(i, t)| {
                let sel = t.cfgr >> 13 & 7;
                let trigger = match (i, sel) {
                    (2, 4 | 5) => Some(1 << (sel - 4)),
                    (3, 4 | 5) => Some(4 << (sel - 4)),
                    (4, 3 | 4) => Some(64 << (sel - 3)),
                    _ => None,
                }
                .filter(|_| t.cfgr & 3 << 17 != 0);
                let input = match (i, t.mux & 3) {
                    (2, 1) => Some(64),
                    (2, 2) => Some(128),
                    _ => None,
                };
                trigger
                    .map(|bit| (i, 2, bit))
                    .into_iter()
                    .chain(input.map(|bit| (i, 0, bit)))
            })
        })
    }
    /// Whether an SAI frame has to be observed.
    pub fn uses_audio(&self) -> bool {
        self.audio_routes().next().is_some()
    }
    /// Sample the SAI frame synchronization lines in the order of `sai::Fabric::frame_syncs`.
    pub fn audio(&mut self, levels: u8, now: Tick) {
        let routes: Vec<_> = self.audio_routes().collect();
        let Some(a) = self.0.as_mut() else { return };
        for (i, pin, bit) in routes {
            a[i].sync(now);
            a[i].sample(pin, levels & bit != 0);
        }
    }
    /// Sample IN1, IN2 or ETR, indexed from zero.
    pub fn input(&mut self, i: usize, pin: usize, high: bool, now: Tick) {
        let Some(t) = self.0.as_mut().map(|a| &mut a[i]) else {
            return;
        };
        t.sync(now);
        if (pin < 2 && t.mux >> (pin * 4) & 3 == 0)
            || (pin == 2 && i < 2 && t.cfgr & (7 << 13) == 0)
        {
            t.sample(pin, high);
        }
    }
}

/// Register bits that an instance without the encoder mode implements
/// (RM0444 §26.3, RM0433 §43.3).
pub const fn without_encoder(offset: u32) -> u32 {
    match offset {
        4 | 8 => !0x60,
        12 => !(1 << 24),
        36 => !0x30,
        _ => !0,
    }
}

impl Timer {
    fn level(&self) -> bool {
        self.set ^ (self.cfgr & (1 << 21) != 0)
    }
    /// The counter advances, past the synchronization delays.
    fn counting(&self) -> bool {
        self.running && self.enabling == 0 && self.starting == 0
    }
    fn reset() -> Self {
        Self {
            programmed: [0, 1],
            active: [0, 1],
            ..Default::default()
        }
    }
    fn sample(&mut self, pin: usize, high: bool) {
        if std::mem::replace(&mut self.raw[pin], high) == high {
            return;
        }
        let filter = self.cfgr >> (if pin == 2 { 6 } else { 3 }) & 3;
        self.filter[pin] = 0;
        if self.cr & 1 != 0 && filter != 0 && high != self.pins[pin] {
            self.filter[pin] = 1 << filter;
        } else {
            self.accept(pin, high);
        }
    }
    fn accept(&mut self, pin: usize, high: bool) {
        if std::mem::replace(&mut self.pins[pin], high) == high || self.cr & 1 == 0 {
            return;
        }
        let edge = if high { 1 } else { 2 };
        let polarity = self.cfgr >> 1 & 3;
        let active = polarity == 2 || (polarity == 0) == high;
        if pin == 0 && self.cfgr & 1 != 0 {
            if active {
                self.kernel(1);
            }
            return;
        }
        if pin == 2 {
            if self.armed
                && (self.cfgr >> 17) & edge != 0
                && (!self.running || self.cfgr & (1 << 19) != 0)
            {
                self.running = true;
                self.starting = 2;
                self.isr |= 4;
                self.counter = 0;
                self.prescale = 0;
            }
        } else if self.counting() {
            if self.cfgr & (1 << 24) != 0 {
                if active {
                    let down = (self.pins[0] == self.pins[1]) ^ (pin == 1);
                    if down != self.down {
                        self.isr |= if down { 64 } else { 32 };
                        self.down = down;
                    }
                    if down {
                        if self.counter == 0 {
                            self.counter = self.active[1];
                            self.isr |= 2;
                        } else {
                            self.counter -= 1;
                        }
                    } else {
                        self.advance(1);
                    }
                }
            } else if pin == 0 && self.external() && active {
                self.count(1);
            }
        }
    }
    fn external(&self) -> bool {
        self.cfgr & (1 | 1 << 23 | 1 << 24) != 0
    }
    fn divisor(&self) -> u64 {
        1 << (self.cfgr >> 9 & 7)
    }
    fn sync(&mut self, now: Tick) {
        if now.0 <= self.anchor {
            return;
        }
        let dt = now.0 - self.anchor;
        self.anchor = now.0;
        if self.cr & 1 == 0 || self.rate == 0 || self.cpu == 0 {
            return;
        }
        let total = u128::from(dt) * u128::from(self.rate) + u128::from(self.phase);
        self.phase = (total % u128::from(self.cpu)) as u64;
        let mut clocks = (total / u128::from(self.cpu)) as u64;
        // CKSEL clocks the kernel logic from Input 1. The filters keep the internal clock.
        let internal = self.cfgr & 1 == 0;
        while clocks != 0 {
            let synchronizers = [self.reset, self.enabling, self.starting];
            let Some(n) = self
                .filter
                .into_iter()
                .chain(synchronizers.into_iter().filter(|_| internal))
                .filter(|n| *n != 0)
                .min()
            else {
                break;
            };
            let take = clocks.min(u64::from(n));
            if internal {
                self.kernel(take);
            }
            for pin in 0..3 {
                if self.filter[pin] != 0 {
                    self.filter[pin] -= take as u8;
                    if self.filter[pin] == 0 {
                        self.accept(pin, self.raw[pin]);
                    }
                }
            }
            clocks -= take;
        }
        if clocks != 0 && internal {
            self.kernel(clocks);
        }
    }
    /// Advance the kernel logic, at most to the end of the next synchronization delay.
    fn kernel(&mut self, n: u64) {
        if self.pending != 0 {
            self.isr |= self.pending;
            self.pending = 0;
            if self.cfgr & (1 << 22) == 0 || !self.running || self.active[1] == 0 {
                self.active = self.programmed;
            }
        }
        if self.enabling != 0 {
            self.enabling -= n as u8;
        } else if self.starting != 0 {
            self.starting -= n as u8;
        } else if self.running && (self.cfgr & 1 != 0 || !self.external()) {
            self.count(n);
        }
        if self.reset != 0 {
            self.reset -= n as u8;
            if self.reset == 0 {
                self.counter = 0;
                self.cr &= !8;
            }
        }
    }
    fn count(&mut self, n: u64) {
        let total = self.prescale + n;
        self.prescale = total % self.divisor();
        self.advance(total / self.divisor());
    }
    fn advance(&mut self, mut n: u64) {
        while n > 0 && self.running {
            let [cmp, arr] = self.active.map(u64::from);
            let start = u64::from(self.counter);
            let period = arr + 1;
            let wrap = period.saturating_sub(start).max(1);
            let take = if self.once || self.programmed != self.active {
                n.min(wrap)
            } else {
                n
            };
            let end = start + take;
            if cmp <= arr && end >= if start < cmp { cmp } else { period + cmp } {
                self.isr |= 1;
            }
            if end >= if start < arr { arr } else { period + arr } {
                self.isr |= 2;
            }
            self.counter = (end % period) as u32;
            if self.cfgr & (1 << 20) != 0 {
                self.set |= cmp < arr && end > cmp;
            } else {
                self.set = u64::from(self.counter) > cmp && u64::from(self.counter) < arr;
            }
            n -= take;
            if take >= wrap {
                self.active = self.programmed;
                if self.once {
                    self.running = false;
                    // Set-once mode discards later triggers (RM0444 §26.4.8).
                    self.armed &= self.cfgr & (1 << 20) == 0;
                }
            }
        }
    }
    fn deadline(&self) -> Option<Tick> {
        if self.cr & 1 == 0 || self.rate == 0 || self.cpu == 0 {
            return None;
        }
        let mut clocks = if self.cfgr & 1 != 0 {
            u64::MAX
        } else if self.pending != 0 {
            1
        } else if self.reset != 0 {
            u64::from(self.reset)
        } else {
            u64::MAX
        };
        if self.running && !self.external() {
            let [cmp, arr] = self.active.map(u64::from);
            let cnt = u64::from(self.counter);
            let period = arr + 1;
            let wrap = period.saturating_sub(cnt).max(1);
            let mut steps = if self.once || self.active != self.programmed {
                wrap
            } else {
                u64::MAX
            };
            for (flag, value) in [(1, cmp), (2, arr)] {
                if value <= arr && self.ier & !self.isr & flag != 0 {
                    steps = steps.min(if value > cnt {
                        value - cnt
                    } else {
                        wrap + value
                    });
                }
            }
            if self.routed && cmp + 1 < arr {
                if self.set && self.cfgr & (1 << 20) == 0 && cnt < arr {
                    steps = steps.min(arr - cnt);
                }
                if !self.set {
                    steps = steps.min(if cnt <= cmp {
                        cmp + 1 - cnt
                    } else {
                        wrap + cmp + 1
                    });
                }
            }
            if steps != u64::MAX {
                clocks = clocks.min(
                    steps * self.divisor() - self.prescale
                        + u64::from(self.enabling + self.starting),
                );
            }
        }
        for n in self.filter {
            if n != 0 {
                clocks = clocks.min(u64::from(n));
            }
        }
        if clocks == u64::MAX {
            return None;
        }
        let dt = (u128::from(clocks) * u128::from(self.cpu) - u128::from(self.phase))
            .div_ceil(u128::from(self.rate));
        self.anchor.checked_add(u64::try_from(dt).ok()?).map(Tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // RM0444 §26.7 LPTIM_CFGR.TRGFLT and CKFLT require consecutive equal samples.
    #[test]
    fn filtered_trigger_then_external_count() {
        let mut p = Lptim::default();
        p.clock(0, Tick(0), 1, 1, true, false);
        for (off, v) in [
            (12, 1 << 23 | 1 << 17 | 1 << 6 | 2 << 3),
            (16, 1),
            (24, 99),
            (16, 5),
        ] {
            p.write(0, off, v, !0, Tick(0)).unwrap();
        }
        p.input(0, 2, true, Tick(1));
        p.input(0, 2, false, Tick(2));
        assert_eq!(p.read(0, 0, Tick(5)) & 4, 0);
        p.input(0, 2, true, Tick(5));
        assert_eq!(p.deadline(), Some(Tick(7)));
        p.input(0, 0, true, Tick(8));
        assert_eq!(p.read(0, 28, Tick(11)), 0);
        assert_eq!(p.read(0, 28, Tick(12)), 1);
    }

    fn running(writes: &[(u32, u32)]) -> Lptim {
        let mut p = Lptim::default();
        p.clock(0, Tick(0), 1, 1, true, false);
        for &(off, v) in writes {
            p.write(0, off, v, !0, Tick(0)).unwrap();
        }
        p
    }

    // RM0444 §26.4.13: two clocks enable the timer. §26.4.7: a software start
    // takes three more, an external trigger two.
    #[test]
    fn start_is_synchronized_to_the_kernel_clock() {
        let p = running(&[(8, 2), (16, 1), (24, 9), (16, 5)]);
        assert_eq!(p.read(0, 28, Tick(5)), 0);
        assert_eq!(p.read(0, 28, Tick(6)), 1);
        let mut q = p.clone();
        q.read_apb(0, 28, Tick(0));
        q.write(0, 4, !0, !0, Tick(3)).unwrap();
        assert_eq!(q.deadline(), Some(Tick(14)));

        let mut p = running(&[(12, 1 << 17), (16, 1), (24, 99), (16, 5)]);
        p.input(0, 2, true, Tick(20));
        assert_eq!(p.read(0, 0, Tick(20)) & 4, 4);
        assert_eq!(p.read(0, 28, Tick(22)), 0);
        assert_eq!(p.read(0, 28, Tick(23)), 1);
    }

    // RM0444 §26.4.12. Input 1 clocks the kernel logic and the register
    // updates, and loses five edges between ENABLE and the first count.
    #[test]
    fn input_one_clocks_the_kernel_logic() {
        for polarity in [0, 1] {
            let mut p = running(&[(12, 1 | polarity << 1 | 1 << 9), (16, 1), (24, 9), (16, 5)]);
            let edge = |p: &mut Lptim, n: u64| {
                p.input(0, 0, polarity == 0, Tick(10 * n));
                p.input(0, 0, polarity != 0, Tick(10 * n + 5));
            };
            if polarity != 0 {
                p.input(0, 0, true, Tick(1));
            }
            assert_eq!(p.read(0, 0, Tick(9)), 0);
            edge(&mut p, 1);
            assert_eq!(p.read(0, 0, Tick(19)), 16);
            for n in 2..=6 {
                edge(&mut p, n);
            }
            assert_eq!(p.read(0, 28, Tick(69)), 0);
            edge(&mut p, 7);
            assert_eq!(p.read(0, 28, Tick(79)), 1);
            p.write(0, 16, 9, !0, Tick(79)).unwrap();
            edge(&mut p, 8);
            edge(&mut p, 9);
            assert_eq!(p.read(0, 16, Tick(99)), 9);
            edge(&mut p, 10);
            assert_eq!(p.read(0, 16, Tick(109)), 1);
            assert_eq!(p.read(0, 28, Tick(109)), 0);
        }
    }

    // RM0444 §26.4.5. The internal clock filters Input 1 also when it is the counter clock.
    #[test]
    fn filters_guard_an_external_clock() {
        let mut p = running(&[(12, 1 | 1 << 3), (16, 1), (24, 99), (16, 5)]);
        let mut t = 0;
        for _ in 0..7 {
            p.input(0, 0, true, Tick(t + 10));
            p.input(0, 0, false, Tick(t + 11));
            p.input(0, 0, true, Tick(t + 20));
            p.input(0, 0, false, Tick(t + 30));
            t += 40;
        }
        assert_eq!(p.read(0, 28, Tick(t)), 2);
        // No internal clock, no filtered edge.
        p.clock(0, Tick(t), 1, 0, true, false);
        p.input(0, 0, true, Tick(t + 10));
        assert_eq!(p.read(0, 28, Tick(t + 100)), 2);
    }

    // RM0444 §26.4.8, figures 273 and 274.
    #[test]
    fn set_once_discards_later_triggers() {
        for (wave, cycles) in [(0, 2), (1, 1)] {
            let mut p = running(&[
                (12, wave << 20 | 1 << 17),
                (16, 1),
                (20, 2),
                (24, 9),
                (16, 3),
            ]);
            let mut started = 0;
            for t in [50, 100] {
                p.input(0, 2, true, Tick(t));
                p.input(0, 2, false, Tick(t + 1));
                started += u32::from(p.read(0, 28, Tick(t + 5)) == 3);
                assert_eq!(p.read(0, 28, Tick(t + 30)), 0);
            }
            assert_eq!(started, cycles);
        }
    }

    // RM0433 LPTIM external trigger connections, tables 360–362.
    #[test]
    fn lptim2_output_triggers_lptim3() {
        let mut p = Lptim::default();
        for i in 1..=2 {
            p.clock(i, Tick(0), 1, 1, true, false);
            for (off, v) in [
                (12, if i == 2 { 1 << 17 } else { 0 }),
                (16, 1),
                (20, 2),
                (24, 9),
                (16, 5),
            ] {
                p.write(i, off, v, !0, Tick(0)).unwrap();
            }
        }
        p.cascade(Tick(1));
        assert_eq!(p.deadline(), Some(Tick(8)));
        p.cascade(Tick(8));
        assert_eq!(p.read(2, 28, Tick(12)), 2);
    }

    // RM0351 §§34.7.9–10, RM0444 §26.7.9 and RM0433 §§43.7.9–10.
    #[test]
    fn remapping_disconnects_the_gpio_counter_input() {
        for (i, offset, mux) in [(0, 32, 1), (1, 32, 3), (0, 36, 1), (1, 36, 2), (2, 36, 1)] {
            let mut p = Lptim::default();
            p.clock(i, Tick(0), 1, 1, true, false);
            for (reg, v) in [(offset, mux), (12, 1 << 23), (16, 1), (24, 99), (16, 5)] {
                p.write(i, reg, v, !0, Tick(0)).unwrap();
            }
            p.input(i, 0, true, Tick(3));
            assert_eq!(p.read(i, offset, Tick(4)), mux);
            assert_eq!(p.read(i, 28, Tick(4)), 0);
        }
    }

    // RM0444 tables 138–139 and RM0433 tables 358–359.
    #[test]
    fn comparator_triggers_are_selected_independently() {
        let mut p = Lptim::default();
        for i in 0..2 {
            p.clock(i, Tick(0), 1, 1, true, false);
            for (reg, v) in [
                (12, 1 << 17 | (6 + i as u32) << 13),
                (16, 1),
                (24, 99),
                (16, 5),
            ] {
                p.write(i, reg, v, !0, Tick(0)).unwrap();
            }
        }
        p.comparators(2, Tick(2));
        assert_eq!(p.read(0, 0, Tick(2)) & 4, 0);
        assert_eq!(p.read(1, 0, Tick(2)) & 4, 4);
        p.comparators(3, Tick(3));
        assert_eq!(p.read(0, 0, Tick(3)) & 4, 4);
    }
    // RM0433 tables 358–362. Disconnected and SAI sources must never alias RTC.
    #[test]
    fn inactive_trigger_sources_stay_armed() {
        for (i, sel) in [(0, 6), (1, 7), (2, 4), (3, 5), (4, 3), (4, 4)] {
            let mut p = Lptim::default();
            p.clock(i, Tick(0), 1, 1, true, false);
            for (reg, v) in [(12, 1 << 17 | sel << 13), (16, 1), (24, 99), (16, 5)] {
                p.write(i, reg, v, !0, Tick(0)).unwrap();
            }
            p.rtc([!0; 2], Tick(1));
            p.input(i, 2, true, Tick(2));
            p.cascade(Tick(3));
            assert_eq!(p.read(i, 0, Tick(10)) & 4, 0);
            assert_eq!(p.read(i, 28, Tick(10)), 0);
        }
    }

    // RM0444 tables 138–139. COMP3 shares its selector with TAMP3 on the other instance.
    #[test]
    fn g0_tamper_three_only_starts_lptim2() {
        let mut p = Lptim::default();
        for i in 0..2 {
            p.clock(i, Tick(0), 1, 1, true, false);
            for (reg, v) in [(12, 1 << 17 | 5 << 13), (16, 1), (24, 99), (16, 5)] {
                p.write(i, reg, v, !0, Tick(0)).unwrap();
            }
        }
        p.rtc([0, 16], Tick(2));
        assert_eq!(p.read(0, 28, Tick(7)), 0);
        assert_eq!(p.read(1, 28, Tick(7)), 3);
    }
}
