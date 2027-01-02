//! Two SRAM-only chains commute when neither observes the other's stores.
//! The quiet window excludes IRQs and external events. BlockBus excludes
//! MMIO and SIO, so PIO can settle after commit. Each core's first
//! store per word saves the original for rollback. Equal retired counts
//! and no trailer exit preserve paired ticks up to the ordinary exit tail.
//! The leader's word set and code hull exclude trailer stores. Trailer
//! reads exclude leader stores, with reads inside the trailer code hull
//! covered by the final store check along with instruction fetches.
//! Thus every committed pair has the same effects in tick order. A failed
//! attempt must restore SRAM and both CPUs. Blocks exclude exclusives and
//! decline stores that would clear a reservation before any effect.

use super::*;
use crate::exclusive::Reservation;
use mimop_rp_common::memory::FlatMemory;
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
    code: Cell<Hull>,
    leader: Option<Hull>,
    /// What the other core has reserved while this one runs. A store there
    /// owes it an event on that very tick, which only the ordinary path can
    /// deliver.
    peer_reserved: Option<Reservation>,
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
            code: Cell::default(),
            leader: None,
            peer_reserved: None,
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

    fn begin(&mut self, peer_reserved: Option<Reservation>) {
        self.peer_reserved = peer_reserved;
        self.code.set((0, 0));
        self.leader = None;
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

fn overlaps(word: u32, code: &Hull) -> bool {
    word < code.1 && word + 4 > code.0
}

impl Recorder {
    fn begin_trailer(&mut self, peer_reserved: Option<Reservation>) {
        self.peer_reserved = peer_reserved;
        self.leader = Some(self.code.take());
    }

    #[inline]
    fn admit<const WRITE_ACCESS: bool>(&self, ram: &FlatMemory, word: u32, probe: bool) -> bool {
        // Hulls only grow. For any read word overlapping our current hull,
        // a trailer store is already denied by the leader hull check, and
        // a leader store forces rollback against the final trailer hull.
        if !WRITE_ACCESS && overlaps(word, &self.code.get()) {
            return true;
        }
        let key = self.epoch | (u64::from(word) << 1);
        let Some((cell, slot)) = self.lookup(word, key) else {
            return false;
        };
        if !WRITE_ACCESS {
            // Only the leader must record reads. The trailer can read
            // anything except a word reserved or written by the leader.
            if self.leader.is_some() {
                return slot & (TRAILER | WRITE) != WRITE;
            }
            if slot == 0 {
                cell.set(key);
            }
            return true;
        }
        if slot != 0 {
            if self.leader.is_some() && slot & TRAILER == 0 {
                return false;
            }
            if slot & LOGGED != 0 {
                return true;
            }
        }
        let owner = if let Some(code) = self.leader {
            if overlaps(word, &code) {
                return false;
            }
            TRAILER
        } else {
            0
        };
        if self.peer_reserved.is_some_and(|r| r.overlaps(word, 4)) {
            return false;
        }
        // Probes reserve slots so scalar fallback cannot overflow mid-transfer.
        if probe {
            cell.set(key | owner | WRITE);
        } else {
            self.save(ram, word);
            cell.set(key | owner | WRITE | LOGGED);
        }
        true
    }

    fn access_range<const WRITE_ACCESS: bool>(
        &self,
        ram: &FlatMemory,
        addr: u32,
        len: u64,
        probe: bool,
    ) -> bool {
        let word = addr & !3;
        let end = addr + len as u32;
        if end <= word + 4 {
            return end == word || self.admit::<WRITE_ACCESS>(ram, word, probe);
        }
        self.multiple::<WRITE_ACCESS>(ram, word, end, probe)
    }

    #[inline(never)]
    fn multiple<const WRITE_ACCESS: bool>(
        &self,
        ram: &FlatMemory,
        mut word: u32,
        end: u32,
        probe: bool,
    ) -> bool {
        while word < end {
            if !self.admit::<WRITE_ACCESS>(ram, word, probe) {
                return false;
            }
            word += 4;
        }
        true
    }
}

impl block_bus::Mode for &Recorder {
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
        if kind == BusAccessKind::Write {
            self.access_range::<true>(ram, addr, len, probe)
        } else {
            self.access_range::<false>(ram, addr, len, probe)
        }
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
        mode: &Recorder,
    ) -> (u64, Option<QuietExit>, BusEffects) {
        // Core 0 always leads to preserve CPU0-before-CPU1 exit ordering.
        debug_assert_eq!(CORE, usize::from(mode.leader.is_some()));
        let core_id = CORE;
        let (core, nvic, scs, mpu) = if core_id == 0 {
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
        let restriction = restriction(privileged, scs, &self.periph);
        let irq_mask = crate::sysexc::icsr_mask_of(state);
        let expected = QuietExpected {
            mode: state.mode(),
            privileged,
            negative,
            irq_mask,
            identity: None,
        };
        let mut effects = BusEffects::default();
        // SRAM and the admitted system register reads are time-independent.
        // A fresh fused state forces lazy FP work onto the ordinary path.
        let bus = QuietBus {
            bus: &mut self.bus,
            periph: &mut self.periph,
            dma: &mut self.dma,
            monitor: &mut self.global_monitor,
            tick: self.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(privileged),
                nvic,
                scs,
                irq_mask,
                core_id: core_id as u32,
            },
            effects: &mut effects,
        };
        let mut bus = MpuCheckedBus::from_policies(
            bus,
            MpuPolicy::new(mpu, privileged, negative, restriction),
        );
        let mut ports = CoprocPorts {
            rcp: Some(RcpPort {
                rcp: &mut self.rcp,
                core_id,
            }),
        };
        let mut fused = FusedState::new();
        let mut window = CachedFetchWindow::EMPTY;
        let BlockRun { retired, stop } = run_block_chain(
            &mut self.block_cache,
            &mut window,
            state,
            &mut bus,
            &mut ports,
            &mut fused,
            budget,
            &expected,
            admit_all,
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
        rolled_back: &mut u64,
    ) -> Result<(u64, Option<QuietExit>, BusEffects), u64> {
        #[cfg(debug_assertions)]
        let rcp = self.rcp;
        #[cfg(debug_assertions)]
        let monitor = self.global_monitor.clone();
        let checkpoint = (checkpoint(&mut self.core0), checkpoint(&mut self.core1));
        rec.begin(self.global_monitor.reservation(1));
        let lead = self.quantum_chain::<0>(budget, rec);
        rec.begin_trailer(self.global_monitor.reservation(0));
        let writes = rec.count.get();
        let (paired, exit) = if lead.0 == 0 || rec.overflow.get() {
            (0, None)
        } else {
            let (n, exit, _) = self.quantum_chain::<1>(lead.0, rec);
            (n, exit)
        };
        #[cfg(debug_assertions)]
        debug_assert_eq!(self.global_monitor, monitor);
        let trailer = rec.code.get();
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
        #[cfg(debug_assertions)]
        debug_assert_eq!(self.rcp, rcp);
        // Validation stamps may refer to speculative instruction bytes.
        self.block_cache.begin_chain();
        *rolled_back = rolled_back.saturating_add(lead.0).saturating_add(paired);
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
        // The shared window already stops before PWM pad changes and routed
        // IRQs. Only PIO can observe its pins until the reserved exit tick.
        let available = (end.0 - now).saturating_sub(1);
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
        let mut rolled_back = 0;
        let mut result = self.attempt(&mut rec, budget, &mut rolled_back);
        if let Err(prefix) = result
            && prefix >= MIN_CHAIN_RETIRED
        {
            result = self.attempt(&mut rec, prefix, &mut rolled_back);
        }
        let wrote = rec.count.get() != 0;
        self.quantum.scratch = Some(rec);
        let Ok((n, exit, mut effects)) = result else {
            return self.quantum_fallback::<PWM>(end, pio, rolled_back, true);
        };
        if n == 0 && exit.is_none() {
            return self.quantum_fallback::<PWM>(end, pio, rolled_back, false);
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
        if pio {
            let due = pio_next_due(&self.periph);
            if due <= self.current_tick.0 {
                let gpio = QuietGpioResolve::new::<PWM>(
                    &self.periph,
                    #[cfg(debug_assertions)]
                    now,
                );
                let mut bus = QuietBus {
                    bus: &mut self.bus,
                    periph: &mut self.periph,
                    dma: &mut self.dma,
                    monitor: &mut self.global_monitor,
                    tick: self.current_tick,
                    local: (),
                    effects: &mut effects,
                };
                let mut dma_unused = u64::MAX;
                catch_up_pio::<false, PWM, _>(
                    &mut bus,
                    self.current_tick,
                    due,
                    &mut dma_unused,
                    Some(gpio),
                    &mut self.resolved_gpio,
                    &mut self.resolved_gpio_hi,
                    &mut self.profile,
                );
            }
        }
        if self.block_cache.refusal_pending() {
            self.settle_quantum_refusal(rolled_back);
        } else if n >= MIN_CHAIN_RETIRED {
            // Keep speculative stores bounded even after long idle windows.
            self.quantum.budget = (q * 2).min(if !wrote && n == q { 1 << 20 } else { 4096 });
            self.quantum.backoff = 0;
        }
        if pio {
            // Same write-back as the single-core loop after its PIO tail.
            self.gpio_dirty = effects.gpio_dirty;
        }
        if let Some(exit) = exit {
            self.profile.inc_total_steps();
            self.fused_dual_ticks += 1;
            return self.finish_quiet_exit::<false>(true, 0, exit, effects, pio);
        }
        true
    }

    #[cold]
    fn settle_quantum_refusal(&mut self, rolled_back: u64) {
        let now = self.current_tick.0;
        let extra_loss = 64u64.saturating_add(rolled_back.saturating_mul(4));
        let wait = self
            .block_cache
            .settle_refusal(now, self.block_ticks, extra_loss);
        // Without a wait the credit is back. A short budget would only start
        // more chains, and each start cuts straight code into new blocks.
        if wait != 0 {
            self.quantum.budget = INITIAL;
            self.quantum.resume = now.saturating_add(wait);
        }
    }

    fn quantum_fallback<const PWM: bool>(
        &mut self,
        end: Tick,
        pio: bool,
        rolled_back: u64,
        failed: bool,
    ) -> bool {
        let now = self.current_tick.0;
        if self.block_cache.refusal_pending() {
            self.settle_quantum_refusal(rolled_back);
        } else if failed {
            self.quantum.back_off(now);
        }
        // An unadmitted leader instruction says nothing about contention.
        let until = self.quantum.resume.max(now.saturating_add(1));
        self.run_dual_quiet::<false, PWM>(end.min(Tick(until)), pio)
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
    fn refused_trailer_backs_off_after_prefix_commit() {
        use super::super::tests::{BUILD_PC, limited_cache_system};
        let mut sys = limited_cache_system(0, &[0xe7fe], true);
        sys.block_cache.fill(BUILD_PC, &[0xfe, 0xe7]);
        let trailer = BUILD_PC + 0x100;
        let code = [1, 0x30].repeat(2 * MAX_BLOCK_INSNS);
        sys.bus.sram_mut().load(trailer, &code);
        sys.block_cache.fill(trailer, &code);
        assert!(sys.run_dual_quantum::<false>(Tick(128), false));
        assert!(sys.block_cache.refusals() > 0);
        assert_eq!(sys.quantum.rollbacks, 1);
        assert_eq!(sys.quantum.ticks, MAX_BLOCK_INSNS as u64);
        assert_eq!(sys.quantum.backoff, 0);
        let loss = 8 * (1 + sys.block_cache.fresh_validations()) + 64 + 4 * (127 + 16) - 16;
        assert_eq!(sys.quantum.resume, sys.current_tick.0 + loss * 96);
    }

    #[test]
    fn reset_and_restore_forget_contention() {
        use mimop::state::SaveState;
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
        rec.begin(None);
        let ram = FlatMemory::new(0x2000_0000, 16, false);
        let base = ram.base();
        let lead = &rec;
        lead.hull(base..base + 4);
        for probe in [true, false] {
            assert!(lead.access(&ram, base, 4, BusAccessKind::Read, probe));
        }
        assert!(rec.words.iter().all(|slot| slot.get() == 0));
        assert!(lead.access(&ram, base + 3, 2, BusAccessKind::Read, false));
        assert_eq!(rec.words.iter().filter(|slot| slot.get() != 0).count(), 1);
        assert!(lead.access(&ram, base + 8, 4, BusAccessKind::Write, false));
        rec.begin_trailer(None);
        let trail = &rec;
        for word in [base, base + 4] {
            assert!(!trail.access(&ram, word, 4, BusAccessKind::Write, false));
        }
        assert!(!trail.access(&ram, base + 8, 4, BusAccessKind::Read, false));
        trail.hull(base + 8..base + 12);
        // This conflict is deferred to the final undo-log check.
        assert!(trail.access(&ram, base + 8, 4, BusAccessKind::Read, false));
        assert!(overlaps(rec.undo[0].get().0, &rec.code.get()));
    }

    #[test]
    fn epoch_wrap_cannot_reuse_old_logged_flags() {
        let mut rec = Recorder::new();
        rec.begin(None);
        let first = rec.epoch;
        rec.words[0].set(first | TRAILER | WRITE | LOGGED);
        rec.epoch = u64::from(u32::MAX) << 32;
        rec.begin(None);
        assert_eq!(rec.epoch, first);
        assert_eq!(rec.words[0].get(), 0);
    }

    #[test]
    fn probes_reserve_and_partial_stores_save_each_original_once() {
        let mut rec = Recorder::new();
        rec.begin(None);
        let mut ram = FlatMemory::new(0x2000_0000, 16, false);
        let base = ram.base();
        ram.write32(base, 42);
        let lead = &rec;
        let write = BusAccessKind::Write;
        assert!(lead.access(&ram, base + 3, 2, write, true));
        assert_eq!(rec.count.get(), 0);
        assert!(lead.access(&ram, base + 3, 2, write, false));
        ram.write32(base, 99);
        assert!(lead.access(&ram, base, 4, write, false));
        assert_eq!(rec.count.get(), 2);
        assert_eq!(rec.undo[0].get(), (base, 42));
        rec.begin_trailer(None);
        let trail = &rec;
        assert!(!trail.access(&ram, base + 4, 1, BusAccessKind::Read, true));
        for probe in [true, false, false] {
            assert!(trail.access(&ram, base + 8, 8, write, probe));
        }
        assert_eq!(rec.count.get(), 4);
    }

    #[test]
    fn rollback_keeps_boxed_cpu_extensions() {
        let cpu = CpuState {
            observe: Some(Box::default()),
            ..Default::default()
        };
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
