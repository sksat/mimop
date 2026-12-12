//! Architectural observation outside the STM32 execution path.
use essiun_core::{exec_observe::ExecObserver, time::Tick};
use essiun_cortex_m::{
    mainline::{MainlineProfile, state::CpuState},
    observe_frame::{ObserveCursor, Transition},
};

/// Owned cursor so the SoC can borrow the whole machine for its normal step.
pub struct ObservedStep {
    pc: u32,
    before: ObserveCursor,
    executed: u64,
    tick: u64,
}

impl ObservedStep {
    pub fn begin<P: MainlineProfile>(cpu: &mut CpuState<P>, executed: u64, tick: Tick) -> Self {
        let before = cpu.observe.get_or_insert_with(Default::default).cursor();
        Self {
            pc: cpu.pc(),
            before,
            executed,
            tick: tick.0,
        }
    }

    pub fn finish<P: MainlineProfile, O: ExecObserver + ?Sized>(
        self,
        cpu: &mut CpuState<P>,
        executed: u64,
        end: Tick,
        halted: bool,
        obs: &mut O,
    ) {
        let Self {
            pc, before, tick, ..
        } = self;
        let Some(after) = cpu.observe.as_ref() else {
            if executed != self.executed && !halted {
                obs.retired(0, pc, tick, 1);
            }
            obs.core_reset(0, cpu.pc(), tick);
            cpu.observe = Some(Default::default());
            return;
        };
        let did_execute = executed != self.executed;
        let boundary = match after.since(before).next() {
            Some(Transition::Entry(n, ret, handler)) if ret == pc && !(3..=7).contains(&n) => {
                Some((n, ret, handler))
            }
            _ => None,
        };
        if let Some((n, ret, handler)) = boundary {
            obs.exception_entry(0, n, ret, handler, tick);
        }
        let insn_pc = boundary.map_or(pc, |(_, _, handler)| handler);
        let fault = after.since(before).any(|event| {
            matches!(event,
            Transition::Entry(n, ret, _) if (3..=7).contains(&n) && ret == insn_pc)
        });
        if did_execute && !fault && !halted {
            obs.retired(0, insn_pc, tick, 1);
        }
        for event in after.since(before).skip(usize::from(boundary.is_some())) {
            match event {
                Transition::Entry(n, ret, handler) => {
                    obs.exception_entry(0, n, ret, handler, end.0)
                }
                Transition::Return(return_pc) => obs.exception_return(0, return_pc, end.0),
                Transition::None => {}
            }
        }
    }
}
