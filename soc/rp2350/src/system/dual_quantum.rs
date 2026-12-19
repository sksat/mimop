//! Two SRAM-only chains commute when neither observes the other's stores.
//! The quiet window excludes IRQs and external events. BlockBus excludes
//! MMIO and SIO, so PIO delays can settle after commit. Each core's first
//! store per word saves the original for rollback. Equal retired counts
//! and no trailer exit preserve paired ticks up to the ordinary exit tail.
//! The leader's word set and code hull exclude trailer stores. Trailer
//! reads exclude leader stores, with reads inside the trailer code hull
//! covered by the final store check along with instruction fetches.
//! Thus every committed pair has the same effects in tick order. A failed
//! attempt must restore SRAM, both CPUs and the global monitor.
//! Monitor clears commute because no block can create or test a reservation.

use super::*;
use essiun_rp_common::memory::FlatMemory;
use std::{cell::Cell, ops::Range};

const SLOTS: usize = 2048;
const INITIAL: u64 = 128;

#[derive(Default)]
pub(super) struct Scheduler {
    scratch: Option<Box<Recorder>>,
    budget: u64,
    backoff: u64,
    resume: u64,
    commits: u64,
    rollbacks: u64,
    ticks: u64,
}

// BlockBus admits only 0x2xxx_xxxx SRAM. Shifting an aligned address
// left once leaves three low flag bits without touching the upper epoch.
const WRITE: u64 = 1;
const LOGGED: u64 = 2;
const TRAILER: u64 = 4;
const FLAGS: u64 = WRITE | LOGGED | TRAILER;

type Hull = (u32, u32);

struct Recorder {
    words: Box<[Cell<u64>; SLOTS]>,
    epoch: u64,
    // At most one original per occupied slot, including trailer stores.
    undo: Box<[Cell<(u32, u32)>]>,
    count: Cell<usize>,
    overflow: Cell<bool>,
}

impl Recorder {
    fn new() -> Self {
        Self {
            words: vec![Cell::default(); SLOTS]
                .into_boxed_slice()
                .try_into()
                .unwrap(),
            epoch: 0,
            undo: vec![Cell::default(); SLOTS].into_boxed_slice(),
            count: Cell::new(0),
            overflow: Cell::new(false),
        }
    }

    fn begin(&mut self) {
        self.count.set(0);
        self.overflow.set(false);
        // Every stale slot compares below the current epoch, including its flags.
        self.epoch = self.epoch.wrapping_add(1 << 32);
        if self.epoch == 0 {
            self.words.fill(Cell::default());
            self.epoch = 1 << 32;
        }
    }

    #[inline]
    fn lookup(&self, word: u32, key: u64) -> Option<(&Cell<u64>, u64)> {
        let hash = ((word >> 2).wrapping_mul(0x9e37_79b9) >> (32 - SLOTS.ilog2())) as usize;
        let cell = &self.words[hash];
        let slot = cell.get();
        if slot & !FLAGS == key {
            Some((cell, slot))
        } else if slot < self.epoch {
            Some((cell, 0))
        } else {
            self.collision(hash, key)
        }
    }

    #[inline(never)]
    fn collision(&self, hash: usize, key: u64) -> Option<(&Cell<u64>, u64)> {
        // Bound pathological clusters as well as the cost of a full table.
        for i in 1..16 {
            let cell = &self.words[(hash + i) & (SLOTS - 1)];
            let slot = cell.get();
            if slot < self.epoch {
                return Some((cell, 0));
            }
            if slot & !FLAGS == key {
                return Some((cell, slot));
            }
        }
        self.overflow.set(true);
        None
    }

    fn save(&self, ram: &FlatMemory, word: u32) {
        let n = self.count.get();
        self.undo[n].set((word, ram.read32(word).unwrap()));
        self.count.set(n + 1);
    }
}

#[derive(Clone, Copy)]
struct Track<'a, const LEAD: bool> {
    recorder: &'a Recorder,
    code: &'a Cell<Hull>,
    leader: &'a Hull,
}

fn overlaps(word: u32, code: &Hull) -> bool {
    word < code.1 && word + 4 > code.0
}

impl<const LEAD: bool> Track<'_, LEAD> {
    #[inline]
    fn admit(self, ram: &FlatMemory, word: u32, write: bool, probe: bool) -> bool {
        // Hulls only grow. For any read word overlapping our current hull,
        // a trailer store is already denied by the leader hull check, and
        // a leader store forces rollback against the final trailer hull.
        if !write && overlaps(word, &self.code.get()) {
            return true;
        }
        let rec = self.recorder;
        let key = rec.epoch | (u64::from(word) << 1);
        let Some((cell, slot)) = rec.lookup(word, key) else {
            return false;
        };
        if slot != 0 {
            if !LEAD && slot & TRAILER == 0 {
                return !write && slot & WRITE == 0;
            }
            if !write || slot & LOGGED != 0 {
                return true;
            }
        } else if !LEAD && !write {
            return true;
        }
        if !LEAD && write && overlaps(word, self.leader) {
            return false;
        }
        // Probes reserve slots so scalar fallback cannot overflow mid-transfer.
        let logged = write && !probe;
        if logged {
            rec.save(ram, word);
        }
        let owner = if LEAD { 0 } else { TRAILER };
        let flags = if logged {
            WRITE | LOGGED
        } else if write {
            WRITE
        } else {
            0
        };
        cell.set(key | owner | flags);
        true
    }

    #[inline(never)]
    fn multiple(self, ram: &FlatMemory, mut word: u32, end: u32, write: bool, probe: bool) -> bool {
        while word < end {
            if !self.admit(ram, word, write, probe) {
                return false;
            }
            word += 4;
        }
        true
    }
}

impl<const LEAD: bool> block_bus::Mode for Track<'_, LEAD> {
    fn hull(self, code: Range<u32>) {
        self.code.set((code.start, code.end))
    }

    #[inline]
    fn access(
        self,
        ram: &FlatMemory,
        addr: u32,
        len: u64,
        kind: BusAccessKind,
        probe: bool,
    ) -> bool {
        let write = kind == BusAccessKind::Write;
        let word = addr & !3;
        let end = addr + len as u32;
        if end <= word + 4 {
            return end == word || self.admit(ram, word, write, probe);
        }
        self.multiple(ram, word, end, write, probe)
    }
}

// block_body excludes CP7 MCR/MRC, MSR to non-secure system registers,
// and exception entry/return. RCP and the boxed observe/security state
// therefore cannot change and need no rollback.
fn checkpoint(core: &mut CpuCore) -> CpuState {
    let CpuCore::Arm(cpu) = core else {
        unreachable!()
    };
    let observe = cpu.observe.take();
    let security = cpu.coproc.security.take();
    let saved = cpu.clone();
    cpu.observe = observe;
    cpu.coproc.security = security;
    saved
}

fn restore(core: &mut CpuCore, mut saved: CpuState) {
    let CpuCore::Arm(cpu) = core else {
        unreachable!()
    };
    saved.observe = cpu.observe.take();
    saved.coproc.security = cpu.coproc.security.take();
    *cpu = saved;
}

impl Rp2350System {
    /// Diagnostic only. Number of committed paired block chains.
    pub fn dual_quantum_commits(&self) -> u64 {
        self.quantum.commits
    }
    /// Diagnostic only. Failed attempts, including failed retries.
    pub fn dual_quantum_rollbacks(&self) -> u64 {
        self.quantum.rollbacks
    }
    /// Diagnostic only. Paired ticks committed by speculative execution.
    pub fn dual_quantum_ticks(&self) -> u64 {
        self.quantum.ticks
    }

    fn quantum_chain<const CORE: usize>(
        &mut self,
        budget: u64,
        mode: impl block_bus::Mode,
    ) -> (u64, Option<QuietExit>, BusEffects) {
        let (core, nvic, scs, mpu) = if CORE == 0 {
            (
                &mut self.core0,
                &mut self.nvic0,
                &mut self.scs0,
                &mut self.mpu0,
            )
        } else {
            (
                &mut self.core1,
                &mut self.nvic1,
                &mut self.scs1,
                &mut self.mpu1,
            )
        };
        let CpuCore::Arm(state) = core else {
            unreachable!()
        };
        let privileged = crate::cpu::coproc::is_privileged(state);
        let negative = mpu_negative_priority(mpu, state, scs);
        let irq_mask = crate::sysexc::icsr_mask_of(state);
        let expected = QuietExpected {
            mode: state.mode(),
            exit_mask: FusedOutcome::exit_mask(state.mode()),
            privileged,
            negative,
            irq_mask,
            identity: None,
        };
        let mut effects = BusEffects::default();
        // SRAM and the admitted system register reads are time-independent.
        // A fresh fused state forces lazy FP work onto the ordinary path.
        let bus = SystemBus {
            bus: &mut self.bus,
            periph: &mut self.periph,
            dma: &mut self.dma,
            monitor: &mut self.global_monitor,
            tick: self.current_tick,
            local: CoreBusBinding {
                nvic,
                scs,
                irq_mask,
                core_id: CORE as u32,
            },
            effects: &mut effects,
        };
        let mut bus = MpuCheckedBus::new(bus, mpu, privileged, negative);
        let mut ports = CoprocPorts {
            rcp: Some(RcpPort {
                rcp: &mut self.rcp,
                core_id: CORE,
            }),
        };
        let mut fused = FusedState::new();
        let mut window = CachedFetchWindow::EMPTY;
        let BlockRun { retired, stop } = run_block_chain::<CORE, _, _>(
            &mut self.block_cache,
            &mut window,
            state,
            &mut bus,
            &mut ports,
            &mut fused,
            budget,
            &expected,
            |_| true,
            mode,
        );
        let exit = match stop {
            BlockStop::Fault(outcome) => Some((fused.finish(outcome), state.pc(), 0)),
            BlockStop::Exit { pc_before } => Some((Ok(()), pc_before, 0)),
            _ => None,
        };
        debug_assert_eq!(effects, BusEffects::default());
        (retired, exit, effects)
    }

    fn attempt(
        &mut self,
        rec: &mut Recorder,
        budget: u64,
    ) -> Result<(u64, Option<QuietExit>, BusEffects), u64> {
        #[cfg(debug_assertions)]
        let rcp = self.rcp;
        let checkpoint = (
            checkpoint(&mut self.core0),
            checkpoint(&mut self.core1),
            self.global_monitor.clone(),
        );
        rec.begin();
        let code = Cell::new((0, 0));
        let lead = self.quantum_chain::<0>(
            budget,
            Track::<true> {
                recorder: rec,
                code: &code,
                leader: &(0, 0),
            },
        );
        let leader = code.take();
        let writes = rec.count.get();
        let (paired, exit) = if lead.0 == 0 || rec.overflow.get() {
            (0, None)
        } else {
            let (n, exit, _) = self.quantum_chain::<1>(
                lead.0,
                Track::<false> {
                    recorder: rec,
                    code: &code,
                    leader: &leader,
                },
            );
            (n, exit)
        };
        let trailer = code.take();
        if !rec.overflow.get()
            && paired == lead.0
            && exit.is_none()
            && !rec.undo[..writes]
                .iter()
                .any(|entry| overlaps(entry.get().0, &trailer))
        {
            return Ok(lead);
        }
        for entry in &rec.undo[..rec.count.get()] {
            let (word, old) = entry.get();
            assert!(self.bus.sram_mut().write32(word, old));
        }
        restore(&mut self.core0, checkpoint.0);
        restore(&mut self.core1, checkpoint.1);
        self.global_monitor = checkpoint.2;
        #[cfg(debug_assertions)]
        debug_assert_eq!(self.rcp, rcp);
        // Validation stamps may refer to speculative instruction bytes.
        self.block_cache.begin_chain();
        self.quantum.rollbacks += 1;
        // A full-length replay would repeat the same final hull conflict.
        Err(if paired < lead.0 { paired } else { 0 })
    }

    pub(super) fn run_dual_quantum<const PWM: bool>(&mut self, end: Tick, pio: bool) -> bool {
        // !INLINE_DMA means no channel was active at window entry. Starting
        // one needs MMIO, which ends the window and cannot pass BlockBus.
        // DMA lag is local to inline-DMA chains and cannot reach this path.
        debug_assert!(!self.dma.has_active_channels());
        let now = self.current_tick.0;
        if self.quantum.resume > now {
            return self.run_dual_quiet::<false, PWM>(end.min(Tick(self.quantum.resume)), pio);
        }
        let mut due = if pio {
            pio_next_due(&self.periph)
        } else {
            u64::MAX
        };
        let deadline = chain_deadline(&self.periph, end.0, due, u64::MAX);
        // PIO due at T settles after the tick increments to T, so the
        // next instruction is strictly in the future and needs its own tail.
        debug_assert!(deadline > now);
        let available = deadline.saturating_sub(now).saturating_sub(1);
        if available < MIN_CHAIN_RETIRED
            || self.gpio_dirty
            || !matches!((&self.core0, &self.core1), (CpuCore::Arm(a), CpuCore::Arm(b)) if a.it_state == 0 && b.it_state == 0)
        {
            return self.run_dual_quiet::<false, PWM>(end.min(Tick(now.saturating_add(16))), pio);
        }
        // Hosts can replace SRAM. The undo log requires complete words.
        if (self.bus.sram().base() | self.bus.sram().size() as u32) & 3 != 0 {
            return self.run_dual_quiet::<false, PWM>(end, pio);
        }
        let mut rec = self
            .quantum
            .scratch
            .take()
            .unwrap_or_else(|| Box::new(Recorder::new()));
        let q = self.quantum.budget.max(INITIAL);
        // With sustained contention even the first trailer access can
        // discard a whole leader chain. Probe for recovery at minimum cost.
        let budget = if self.quantum.backoff >= INITIAL {
            MIN_CHAIN_RETIRED
        } else {
            q.min(available)
        };
        let mut result = self.attempt(&mut rec, budget);
        if let Err(prefix) = result
            && prefix >= MIN_CHAIN_RETIRED
        {
            result = self.attempt(&mut rec, prefix);
        }
        let wrote = rec.count.get() != 0;
        self.quantum.scratch = Some(rec);
        let Ok((n, exit, effects)) = result else {
            return self.quantum_fallback::<PWM>(end, pio);
        };
        if n == 0 && exit.is_none() {
            // An unadmitted leader instruction says nothing about contention.
            return self.run_dual_quiet::<false, PWM>(Tick(now + 1), pio);
        }
        self.batch_break = false;
        self.quantum.commits += 1;
        self.quantum.ticks += n;
        self.block_ticks += n;
        self.fused_dual_ticks += n;
        self.profile.add_total_steps(n);
        self.profile.add_cpu_steps(2 * n);
        self.profile.add_irq_checks(2 * n);
        self.profile.add_timer_settles(n);
        self.current_tick = Tick(now + n);
        if due <= now + n {
            let mut gpio = QuietGpioResolve::new::<PWM>(
                &self.periph,
                #[cfg(debug_assertions)]
                now,
            );
            // Only delays can be due. Simultaneous SMs sample the same pads.
            while due <= now + n {
                let pins = gpio_pin_level_lo_of(&self.resolved_gpio);
                for block in [
                    &mut self.periph.pio0,
                    &mut self.periph.pio1,
                    &mut self.periph.pio2,
                ] {
                    if block.next_due_or_max() == due {
                        debug_assert!(!block.next_is_instruction_at(due));
                        block.step(Tick(due), pins);
                    }
                }
                #[cfg(feature = "profile")]
                self.profile.lazy_pwm_pio_post_resolve();
                gpio.settle::<PWM>(
                    &self.periph,
                    #[cfg(debug_assertions)]
                    due,
                    &mut self.resolved_gpio,
                    &mut self.resolved_gpio_hi,
                    &mut self.profile,
                );
                due = pio_next_due(&self.periph);
            }
        }
        if n >= MIN_CHAIN_RETIRED {
            // Keep speculative stores bounded even after long idle windows.
            self.quantum.budget = (q * 2).min(if !wrote && n == q { 1 << 20 } else { 4096 });
            self.quantum.backoff = 0;
        }
        if let Some(exit) = exit {
            self.profile.inc_total_steps();
            self.fused_dual_ticks += 1;
            return self.finish_quiet_exit::<true, false>(0, exit, effects, pio);
        }
        true
    }

    fn quantum_fallback<const PWM: bool>(&mut self, end: Tick, pio: bool) -> bool {
        self.quantum.back_off(self.current_tick.0);
        self.run_dual_quiet::<false, PWM>(end.min(Tick(self.quantum.resume)), pio)
    }
}

impl Scheduler {
    fn back_off(&mut self, now: u64) {
        self.budget = INITIAL;
        self.backoff = (self.backoff * 2).clamp(16, 4096);
        self.resume = now.saturating_add(self.backoff);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use block_bus::Mode;

    #[test]
    fn reset_and_restore_forget_contention() {
        use essiun_core::state::SaveState;
        let mut sys = Rp2350System::new();
        let saved = sys.save_state().unwrap();
        for reset in [true, false] {
            sys.quantum.back_off(100);
            sys.quantum.commits = 1;
            sys.quantum.ticks = 128;
            sys.quantum.rollbacks = 1;
            if reset {
                sys.debug_reset();
            } else {
                sys.restore_state(&saved).unwrap();
            }
            let q = &sys.quantum;
            assert_eq!((q.resume, q.backoff, q.budget), (0, 0, 0));
            assert_eq!((q.commits, q.ticks, q.rollbacks), (0, 0, 0));
        }
    }

    #[test]
    fn leader_sio_decline_preserves_budget() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        sys.bus.sram_mut().load(pc, &0xe7fe_6808u32.to_le_bytes());
        sys.launch_core1(pc + 3, 0x2003_0000, 0x2000_1000);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        state.r[1] = 0xd000_0000;
        sys.quantum.budget = 4096;
        assert!(sys.run_dual_quantum::<false>(Tick(64), false));
        assert_eq!(sys.current_tick, Tick(1));
        let q = &sys.quantum;
        assert_eq!(
            (q.budget, q.backoff, q.resume, q.rollbacks),
            (4096, 0, 0, 0)
        );
    }

    #[test]
    fn hull_reads_skip_only_the_covered_words() {
        let mut rec = Recorder::new();
        rec.begin();
        let ram = FlatMemory::new(0x2000_0000, 16, false);
        let base = ram.base();
        let code = Cell::default();
        let lead = Track::<true> {
            recorder: &rec,
            code: &code,
            leader: &(0, 0),
        };
        lead.hull(base..base + 4);
        for probe in [true, false] {
            assert!(lead.access(&ram, base, 4, BusAccessKind::Read, probe));
        }
        assert!(rec.words.iter().all(|slot| slot.get() == 0));
        assert!(lead.access(&ram, base + 3, 2, BusAccessKind::Read, false));
        assert_eq!(rec.words.iter().filter(|slot| slot.get() != 0).count(), 1);
        assert!(lead.access(&ram, base + 8, 4, BusAccessKind::Write, false));
        let leader = code.take();
        let trail = Track::<false> {
            recorder: &rec,
            code: &code,
            leader: &leader,
        };
        for word in [base, base + 4] {
            assert!(!trail.access(&ram, word, 4, BusAccessKind::Write, false));
        }
        assert!(!trail.access(&ram, base + 8, 4, BusAccessKind::Read, false));
        trail.hull(base + 8..base + 12);
        // This conflict is deferred to the final undo-log check.
        assert!(trail.access(&ram, base + 8, 4, BusAccessKind::Read, false));
        assert!(overlaps(rec.undo[0].get().0, &code.get()));
    }

    #[test]
    fn epoch_wrap_cannot_reuse_old_logged_flags() {
        let mut rec = Recorder::new();
        rec.begin();
        let first = rec.epoch;
        rec.words[0].set(first | TRAILER | WRITE | LOGGED);
        rec.epoch = u64::from(u32::MAX) << 32;
        rec.begin();
        assert_eq!(rec.epoch, first);
        assert_eq!(rec.words[0].get(), 0);
    }

    #[test]
    fn probes_reserve_and_partial_stores_save_each_original_once() {
        let mut rec = Recorder::new();
        rec.begin();
        let mut ram = FlatMemory::new(0x2000_0000, 16, false);
        let base = ram.base();
        ram.write32(base, 42);
        let code = Cell::new((0, 0));
        let lead = Track::<true> {
            recorder: &rec,
            code: &code,
            leader: &(0, 0),
        };
        let write = BusAccessKind::Write;
        assert!(lead.access(&ram, base + 3, 2, write, true));
        assert_eq!(rec.count.get(), 0);
        assert!(lead.access(&ram, base + 3, 2, write, false));
        ram.write32(base, 99);
        assert!(lead.access(&ram, base, 4, write, false));
        assert_eq!(rec.count.get(), 2);
        assert_eq!(rec.undo[0].get(), (base, 42));
        let trail = Track::<false> {
            recorder: &rec,
            code: &code,
            leader: &(0, 0),
        };
        assert!(!trail.access(&ram, base + 4, 1, BusAccessKind::Read, true));
        for probe in [true, false, false] {
            assert!(trail.access(&ram, base + 8, 8, write, probe));
        }
        assert_eq!(rec.count.get(), 4);
    }

    #[test]
    fn rollback_keeps_boxed_cpu_extensions() {
        let mut cpu = CpuState::default();
        cpu.coproc.enable_security();
        cpu.observe = Some(Box::default());
        let mut core = CpuCore::Arm(cpu);
        let saved = checkpoint(&mut core);
        assert!(saved.observe.is_none() && saved.coproc.security.is_none());
        restore(&mut core, saved);
        let CpuCore::Arm(cpu) = core else {
            unreachable!()
        };
        assert!(cpu.observe.is_some() && cpu.coproc.security.is_some());
    }
}
