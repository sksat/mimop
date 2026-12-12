//! ARMv7-M exception arbitration (DDI 0403E B1.5).
use crate::{MainlineChip, scs::Scs};
use essiun_cortex_m::mainline::state::CpuState;

/// Compute the current preemption ceiling from active handlers and masks.
pub fn execution_priority<C: MainlineChip>(cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> i16 {
    execution_priority_with(cpu, scs, true)
}

fn execution_priority_with<C: MainlineChip>(
    cpu: &CpuState<C::Profile>,
    scs: &Scs<C>,
    honour_primask: bool,
) -> i16 {
    let mut priority = scs
        .active_exceptions()
        .map(|n| scs.group_priority(scs.priority(n)))
        .min()
        .unwrap_or(256);
    if honour_primask && cpu.primask {
        priority = priority.min(0);
    }
    if cpu.basepri != 0 {
        priority = priority.min(scs.group_priority(cpu.basepri as i16));
    }
    if cpu.faultmask {
        priority = priority.min(-1);
    }
    priority
}

/// Select the highest-priority exception eligible to preempt.
pub fn choose<C: MainlineChip>(cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> Option<u16> {
    let execution = execution_priority(cpu, scs);
    scs.pending_exceptions()
        .filter(|&n| scs.group_priority(scs.priority(n)) < execution)
        .min_by_key(|&n| (scs.priority(n), n))
}

/// WFI wake ignores PRIMASK but retains BASEPRI and FAULTMASK (DDI 0403E B1.5.19).
pub fn choose_for_wake<C: MainlineChip>(cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> Option<u16> {
    let priority = execution_priority_with(cpu, scs, false);
    scs.pending_exceptions()
        .filter(|&n| scs.group_priority(scs.priority(n)) < priority)
        .min_by_key(|&n| (scs.priority(n), n))
}
