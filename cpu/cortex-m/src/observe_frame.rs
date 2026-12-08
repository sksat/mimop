//! Committed exception transitions for observed Cortex-M steps.

/// A boundary entry can be followed by an instruction that enters another
/// exception in the same STM32 step. Four slots also cover return and entry
/// on that instruction; fault escalation chooses a target before committing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Transition {
    /// No committed transition in this slot.
    #[default]
    None,
    /// An entry committed: exception number, stacked PC, handler PC.
    Entry(u16, u32, u32),
    /// A return committed to this PC.
    Return(u32),
}

/// Small commit log sampled only by observed single steps.
#[derive(Clone, Copy, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObserveState {
    /// Wrapping sequence for the ring of committed transitions.
    pub seq: u64,
    /// Recent transitions in commit order by sequence modulo four.
    pub transitions: [Transition; 4],
    /// Wrapping count of committed entries.
    pub entry_seq: u64,
    /// Last committed entry: exception number, stacked PC, handler PC.
    pub entry: (u16, u32, u32),
    /// Wrapping count of committed returns.
    pub return_seq: u64,
    /// Last resumed PC.
    pub return_pc: u32,
}

impl std::fmt::Debug for ObserveState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Observation history does not participate in architectural snapshots.
        f.write_str("ObserveState")
    }
}

impl ObserveState {
    fn record(&mut self, transition: Transition) {
        self.transitions[self.seq as usize % self.transitions.len()] = transition;
        self.seq = self.seq.wrapping_add(1);
    }
    /// Transitions committed after `old`, in commit order.
    pub fn since(&self, old: Self) -> impl Iterator<Item = Transition> + '_ {
        let count = self.seq.wrapping_sub(old.seq);
        debug_assert!(count <= self.transitions.len() as u64);
        (0..count.min(self.transitions.len() as u64)).map(move |offset| {
            self.transitions[old.seq.wrapping_add(offset) as usize % self.transitions.len()]
        })
    }
    /// Record a completed entry, after the handler PC is installed.
    // Called from SoC exception commit sites that inline into the hot run
    // loops; keeping the recorder out of line leaves those loops' codegen as
    // it is without an observer (RP2350 DMA workloads moved +5-6% Ir/tick
    // when this was inlined).
    #[cold]
    #[inline(never)]
    pub fn entry(&mut self, exception: u16, return_pc: u32, handler_pc: u32) {
        self.record(Transition::Entry(exception, return_pc, handler_pc));
        self.entry = (exception, return_pc, handler_pc);
        self.entry_seq = self.entry_seq.wrapping_add(1);
    }
    /// Record a completed return, after the resumed PC is installed.
    #[cold]
    #[inline(never)]
    pub fn return_to(&mut self, pc: u32) {
        self.record(Transition::Return(pc));
        self.return_pc = pc;
        self.return_seq = self.return_seq.wrapping_add(1);
    }
}

/// Retirement evidence shared by the two RP Cortex-M observers.
pub fn retires_before_entry(
    old_pc: u32,
    new_pc: u32,
    old_eligible: bool,
    old_runnable: bool,
    old_wfe_sleeping: bool,
    new_wfe_sleeping: bool,
    old: ObserveState,
    new: ObserveState,
) -> bool {
    let entry = (new.entry_seq != old.entry_seq).then_some(new.entry);
    let sync_fault = entry.is_some_and(|(n, ret, _)| (3..=7).contains(&n) && ret == old_pc);
    let woke_and_ran = old_runnable
        && old_wfe_sleeping
        && !new_wfe_sleeping
        && new_pc != old_pc
        && entry.is_none();
    (old_eligible || woke_and_ran) && !sync_fault
}

/// Emit transitions in architectural commit order.
pub fn emit_transitions<O: essiun_core::exec_observe::ExecObserver + ?Sized>(
    obs: &mut O,
    core: u8,
    old: ObserveState,
    new: ObserveState,
    tick: u64,
) {
    for transition in new.since(old) {
        match transition {
            Transition::Entry(exception, return_pc, handler_pc) => {
                obs.exception_entry(core, exception, return_pc, handler_pc, tick);
            }
            Transition::Return(return_pc) => obs.exception_return(core, return_pc, tick),
            Transition::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ObserveState, Transition, emit_transitions, retires_before_entry};
    use essiun_core::exec_observe::{ExecEvent, RecordingObserver};
    #[test]
    fn committed_return_precedes_reentry_and_sync_fault_does_not_retire() {
        let old = ObserveState::default();
        let mut new = old;
        new.return_to(0x102);
        new.entry(15, 0x102, 0x200);
        let mut obs = RecordingObserver::default();
        emit_transitions(&mut obs, 0, old, new, 7);
        assert_eq!(
            obs.events,
            [
                ExecEvent::ExceptionReturn {
                    core: 0,
                    return_pc: 0x102,
                    tick: 7
                },
                ExecEvent::ExceptionEntry {
                    core: 0,
                    exception: 15,
                    return_pc: 0x102,
                    handler_pc: 0x200,
                    tick: 7
                },
            ]
        );
        assert!(retires_before_entry(
            0x100, 0x200, true, true, false, false, old, new
        ));
        new.entry(3, 0x100, 0x200);
        assert!(!retires_before_entry(
            0x100, 0x200, true, true, false, false, old, new
        ));
    }
    #[test]
    fn ring_preserves_two_entries_and_a_return_in_one_step() {
        let old = ObserveState::default();
        let mut new = old;
        new.entry(14, 0x100, 0x200);
        new.return_to(0x100);
        new.entry(15, 0x100, 0x300);
        assert_eq!(
            new.since(old).collect::<Vec<_>>(),
            [
                Transition::Entry(14, 0x100, 0x200),
                Transition::Return(0x100),
                Transition::Entry(15, 0x100, 0x300),
            ]
        );
    }
}
