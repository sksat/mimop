//! Conservative single-core polling-lap proof for run_until.
use crate::{MainlineChip, bus::MainlineBus, scs::Scs};
use mimop_core::{
    bus::{AccessWidth, BusAccessKind, BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::mainline::{
    MainlineProfile,
    decode_cache::{DecodeCache, InsnFlags},
    execute::FusedState,
    fetch_policy::FetchPolicy,
    state::{CpuState, ExecMode},
};

/// Exclusive deadline: a real read at any earlier tick returns this value.
pub fn poll_value<B: MainlineBus>(
    bus: &B,
    scs: &Scs<B::Chip>,
    address: u32,
    width: AccessWidth,
    now: Tick,
) -> Option<(u32, Tick)> {
    if address == 0xe000_e010 && width == AccessWidth::Word {
        // RM0383 §10.1 / PM0056 §4.5: only a zero COUNTFLAG makes CSR reads idempotent.
        let view = scs.systick_at(now.0);
        let value = view.peek(0x10);
        if value & (1 << 16) != 0 {
            return None;
        }
        return Some((value, Tick(view.next_fire())));
    }
    if B::BIT_BAND && (0x4200_0000..0x4400_0000).contains(&address) {
        let alias = address - 0x4200_0000;
        let target = 0x4000_0000 + (alias >> 5);
        let bytes = mimop_core::bus::width_bytes(width);
        let aligned = target & !(bytes - 1);
        let bit = (target - aligned) * 8 + ((alias >> 2) & 7);
        let (word, valid) = bus.poll_value(aligned, width, now)?;
        return Some((u32::from(word & (1 << bit) != 0), valid));
    }
    bus.poll_value(address, width, now)
}

/// Address-only hint. COUNTFLAG and peripheral deadlines are checked during the proof.
pub fn is_poll_register<B: MainlineBus>(bus: &B, address: u32, width: AccessWidth) -> bool {
    cpu_poll_hint::<true, _>(bus, address, width)
}

pub(crate) fn cpu_poll_hint<const FLASH: bool, B: MainlineBus>(
    bus: &B,
    address: u32,
    width: AccessWidth,
) -> bool {
    if address == 0xe000_e010 && width == AccessWidth::Word {
        return true;
    }
    if B::BIT_BAND && (0x4200_0000..0x4400_0000).contains(&address) {
        let alias = address - 0x4200_0000;
        let target = 0x4000_0000 + (alias >> 5);
        let bytes = mimop_core::bus::width_bytes(width);
        return bus.is_poll_register(target & !(bytes - 1), width);
    }
    bus.poll_hint::<FLASH>(address, width)
}

/// Retry delays for failed proofs, local to one execution stream.
#[derive(Default)]
pub struct Backoff {
    entries: [BackoffEntry; 8],
    batch_delay: u64,
    batch_skip: u64,
}
#[derive(Default, Clone, Copy)]
struct BackoffEntry {
    pc: u32,
    delay: u64,
    skip: u64,
}
impl Backoff {
    pub fn try_batch(&mut self) -> bool {
        if self.batch_skip == 0 {
            true
        } else {
            self.batch_skip -= 1;
            false
        }
    }
    pub fn suppressed_batch_span(&self) -> u64 {
        // Retry newly warmed laps soon; amortize batches after repeated failures.
        if self.batch_delay <= 4 {
            16
        } else {
            16 * self.batch_delay
        }
    }
    /// Size hint suppression from the paused PC's own backoff, so a one-off
    /// failing read (boot code) costs one short batch while a loop that keeps
    /// failing is suppressed as long as its per-PC delay.
    pub fn finish_batch(&mut self, success: bool, pc: u32) {
        if success {
            self.batch_delay = 0;
            self.batch_skip = 0;
        } else {
            let delay = self.entry(pc).delay.max(1);
            self.batch_delay = delay;
            self.batch_skip = delay;
        }
    }
    fn entry(&mut self, pc: u32) -> &mut BackoffEntry {
        &mut self.entries[((pc >> 1) as usize) & 7]
    }
    fn fail(&mut self, pc: u32) {
        let entry = self.entry(pc);
        // Colliding PCs share the delay so alternating hints cannot restart it.
        entry.delay = entry.delay.saturating_mul(2).clamp(1, 64);
        entry.pc = pc;
        entry.skip = entry.delay;
    }
    fn ready(&mut self, pc: u32) -> bool {
        let entry = self.entry(pc);
        if entry.skip != 0 {
            entry.skip -= 1;
            false
        } else {
            true
        }
    }
    fn success(&mut self, pc: u32) {
        *self.entry(pc) = BackoffEntry::default();
    }
}

struct Probe<'a, B: MainlineBus> {
    bus: &'a B,
    scs: &'a Scs<B::Chip>,
    now: Tick,
    read: Option<(u32, AccessWidth, u32, Tick)>,
    violation: bool,
    repeated_write: bool,
}
impl<B: MainlineBus> Probe<'_, B> {
    fn read(&mut self, a: u32, w: AccessWidth) -> Result<u32, BusError> {
        let size = mimop_core::bus::width_bytes(w) as usize;
        if let Some(value) = self.bus.peek(a, size) {
            return Ok(value);
        }
        if B::BIT_BAND && (0x2200_0000..0x2400_0000).contains(&a) {
            let offset = a - 0x2200_0000;
            let target = 0x2000_0000 + (offset >> 5);
            let bit = (offset >> 2) & 7;
            if let Some(byte) = self.bus.peek(target, 1) {
                return Ok((byte >> bit) & 1);
            }
        }
        if self.read.is_none()
            && let Some((value, valid)) = poll_value(self.bus, self.scs, a, w, self.now)
        {
            self.read = Some((a, w, value, valid));
            return Ok(value);
        }
        self.violation = true;
        Err(BusError::Unmapped { address: a })
    }
    fn reject(&mut self, a: u32) -> BusError {
        self.violation = true;
        BusError::Unmapped { address: a }
    }
}
impl<B: MainlineBus> BusAccessor<()> for Probe<'_, B> {
    fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
        self.read(a, AccessWidth::Byte).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        self.read(a, AccessWidth::HalfWord).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        self.read(a, AccessWidth::Word)
    }
    fn write8(&mut self, _: &(), a: u32, _: u8) -> Result<(), BusError> {
        Err(self.reject(a))
    }
    fn write16(&mut self, _: &(), a: u32, _: u16) -> Result<(), BusError> {
        Err(self.reject(a))
    }
    fn write32(&mut self, _: &(), a: u32, value: u32) -> Result<(), BusError> {
        if self.bus.repeatable_write(a, value) {
            self.repeated_write = true;
            Ok(())
        } else {
            Err(self.reject(a))
        }
    }
    fn read_sysreg32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        Err(self.reject(a))
    }
    fn fetch16_fast(&self, _: &(), a: u32) -> Option<u16> {
        self.bus.peek(a, 2).map(|v| v as u16)
    }
    fn fetch16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        Err(self.reject(a))
    }
    fn probe(&self, _: &(), a: u32, w: AccessWidth, kind: BusAccessKind) -> Result<(), BusError> {
        let sram_alias = B::BIT_BAND
            && (0x2200_0000..0x2400_0000).contains(&a)
            && self
                .bus
                .peek(0x2000_0000 + ((a - 0x2200_0000) >> 5), 1)
                .is_some();
        if kind == BusAccessKind::Read
            && (self
                .bus
                .peek(a, mimop_core::bus::width_bytes(w) as usize)
                .is_some()
                || sram_alias
                || poll_value(self.bus, self.scs, a, w, self.now).is_some())
        {
            Ok(())
        } else {
            Err(BusError::Unmapped { address: a })
        }
    }
    fn read_exclusive(&mut self, _: &(), a: u32, _: AccessWidth) -> Result<u32, BusError> {
        Err(self.reject(a))
    }
    fn write_exclusive(
        &mut self,
        _: &(),
        a: u32,
        _: AccessWidth,
        _: u32,
    ) -> Result<bool, BusError> {
        Err(self.reject(a))
    }
}

// Execute exactly the bytes that matched the warmed cache entry.
struct LapFetch(u32);

impl<B: MainlineBus> FetchPolicy<(), Probe<'_, B>> for LapFetch {
    fn word(&mut self, _: &Probe<'_, B>, _: &(), _: u32) -> Option<u32> {
        Some(self.0)
    }
    fn halfword(&mut self, _: &Probe<'_, B>, _: &(), _: u32) -> Option<u16> {
        None
    }
}

/// Return the number of instruction ticks that can be skipped.
#[cold]
#[inline(never)]
pub fn fast_forward<C: MainlineChip, B: MainlineBus<Chip = C>>(
    cpu: &CpuState<C::Profile>,
    cache: &mut DecodeCache<C::Profile>,
    bus: &B,
    scs: &Scs<C>,
    now: Tick,
    end: Tick,
    backoff: &mut Backoff,
    proof_attempts: &mut u64,
) -> u64
where
    // A speculative lap must not interact with external coprocessors.
    C::Profile: for<'a> MainlineProfile<Ports<'a> = ()>,
{
    // Handler-mode laps are never proven (exception return and ISR exits are
    // rejected), so ISRs that read pollable registers do not pay for a proof.
    if end.0.saturating_sub(now.0) < 16
        || cpu.mode() != ExecMode::Thread
        || !backoff.ready(cpu.pc())
    {
        return 0;
    }
    *proof_attempts += 1;
    let mut sim = cpu.clone();
    let mut probe = Probe {
        bus,
        scs,
        now,
        read: None,
        violation: false,
        repeated_write: false,
    };
    let mut read_offset = 0;
    let mut lap = None;
    for i in 0..16 {
        let pc = sim.pc();
        let (hw1, hw2) = if let Some(word) = bus.peek(pc, 4) {
            (word as u16, Some((word >> 16) as u16))
        } else {
            // A narrow instruction may occupy the last readable halfword.
            let Some(hw1) = bus.peek(pc, 2) else { break };
            (
                hw1 as u16,
                bus.peek(pc.wrapping_add(2), 2).map(|v| v as u16),
            )
        };
        if !cache.contains_fetched(pc, hw1, hw2) {
            break;
        }
        probe.now = Tick(now.0 + i);
        let had_read = probe.read.is_some();
        let outcome =
            mimop_cortex_m::mainline::fused::execute_one_cached_classified::<false, _, _, _>(
                &mut sim,
                &mut probe,
                &(),
                &mut (),
                cache,
                &mut LapFetch(u32::from(hw1) | u32::from(hw2.unwrap_or(0)) << 16),
                &mut FusedState::new(),
            );
        if outcome.is_fault()
            || outcome.flags().has(InsnFlags::EXIT | InsnFlags::IT)
            || probe.violation
            || sim.mode() != ExecMode::Thread
            || sim.wfe_requested
            || sim.wfi_requested
            || sim.sev_requested
            || mimop_cortex_m::mainline::exc_return::is_exc_return(sim.pc())
        {
            break;
        }
        if !had_read && probe.read.is_some() {
            read_offset = i;
        }
        if sim.pc() == cpu.pc() {
            if sim == *cpu && probe.read.is_some() {
                lap = Some(i + 1);
            }
            break;
        }
    }
    let Some(period) = lap else {
        backoff.fail(cpu.pc());
        return 0;
    };
    let (address, width, value, valid) = probe.read.unwrap();
    let first = now.0 + read_offset;
    // Probe rejects writes that change state. DMA can change memory only at a bus
    // event, which caps this deadline along with SysTick and the batch end.
    let deadline = valid
        .0
        .min(bus.next_event().map_or(u64::MAX, |t| t.0))
        .min(scs.systick_deadline())
        .min(end.0);
    if first >= deadline
        || poll_value(bus, scs, address, width, Tick(first)).is_none_or(|(v, _)| v != value)
    {
        return 0;
    }
    let by_read = (deadline - 1 - first) / period + 1;
    let by_end = (end.0 - now.0) / period;
    backoff.success(cpu.pc());
    // Execute the final lap to retain the last synchronization tick.
    by_read
        .min(by_end)
        .saturating_sub(u64::from(probe.repeated_write))
        * period
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternating_poll_and_sram_pc_retains_backoff() {
        let mut backoff = Backoff::default();
        let poll_pc = 0x0800_000a;
        let sram_pc = 0x0800_000e;
        let mut attempts = 0;
        for _ in 0..1024 {
            for pc in [poll_pc, sram_pc] {
                if backoff.ready(pc) {
                    attempts += 1;
                    backoff.fail(pc);
                }
            }
        }
        // Delays double to a cap of 64 so a lap that becomes provable later is
        // retried; per PC that is ~7 attempts to reach the cap, then one per 65.
        assert!(
            attempts <= 2 * (7 + 1024 / 65 + 1),
            "{attempts} proof attempts"
        );
    }

    #[test]
    fn colliding_poll_pcs_keep_growing_delay() {
        let mut backoff = Backoff::default();
        let pcs = [0x0800_000a, 0x0800_001a];
        for (i, expected) in [1, 2, 4, 8, 16, 32, 64, 64].into_iter().enumerate() {
            backoff.fail(pcs[i & 1]);
            assert_eq!(backoff.entry(pcs[0]).delay, expected);
        }
    }
}
