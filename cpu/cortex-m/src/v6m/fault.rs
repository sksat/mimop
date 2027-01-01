//! ARMv6-M fault escalation and invalid-state decisions (B1.5).

use super::scs::{Exception, MpuBank, Scs};
use crate::v6m::systick::Reference;

/// Architectural disposition of a fault or invalid state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultOutcome {
    /// Pend HardFault for exception arbitration.
    PendHardFault,
    /// Execution cannot take HardFault at its current priority.
    Lockup,
}

/// Escalate a fault using execution priority without PRIMASK.
pub fn escalate_fault<const N: usize>(scs: &Scs<N, impl MpuBank, impl Reference>) -> FaultOutcome {
    if scs.execution_priority(false) <= -1 {
        FaultOutcome::Lockup
    } else {
        FaultOutcome::PendHardFault
    }
}

/// Architectural disposition of an SVC instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvcOutcome {
    /// Pend SVCall.
    PendSvCall,
    /// SVCall cannot preempt and escalates to HardFault.
    PendHardFault,
    /// SVC in NMI or HardFault locks up.
    Lockup,
}

/// Resolve SVC against active priority and PRIMASK.
pub fn svc_outcome<const N: usize>(
    scs: &Scs<N, impl MpuBank, impl Reference>,
    primask: bool,
) -> SvcOutcome {
    if scs.execution_priority(false) <= -1 {
        SvcOutcome::Lockup
    } else if scs.priority(Exception::SvCall) >= scs.execution_priority(primask) {
        SvcOutcome::PendHardFault
    } else {
        SvcOutcome::PendSvCall
    }
}

/// Resolve EPSR.T=0 in the context restored by an exception return.
pub fn invalid_return_state<const N: usize>(
    scs: &Scs<N, impl MpuBank, impl Reference>,
) -> FaultOutcome {
    escalate_fault(scs)
}

/// Resolve EPSR.T=0 after vector fetch and successful exception entry.
pub fn invalid_vector_state(entered_exception: Exception) -> FaultOutcome {
    if entered_exception == Exception::Nmi {
        FaultOutcome::Lockup
    } else {
        FaultOutcome::PendHardFault
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_fault_cannot_preempt_nmi_or_itself() {
        let mut scs = Scs::<26>::new(1, 0);
        assert_eq!(escalate_fault(&scs), FaultOutcome::PendHardFault);
        scs.scb.set_active(Exception::HardFault);
        assert_eq!(escalate_fault(&scs), FaultOutcome::Lockup);
        scs.scb.clear_active(Exception::HardFault);
        scs.scb.set_active(Exception::Nmi);
        assert_eq!(escalate_fault(&scs), FaultOutcome::Lockup);
    }

    #[test]
    fn invalid_return_state_uses_returned_context_priority() {
        let mut scs = Scs::<32>::new(1, 0);
        assert_eq!(invalid_return_state(&scs), FaultOutcome::PendHardFault);
        scs.scb.set_active(Exception::Nmi);
        assert_eq!(invalid_return_state(&scs), FaultOutcome::Lockup);
    }

    #[test]
    fn svc_respects_preemption_and_primask() {
        let mut scs = Scs::<26>::new(1, 0);
        assert_eq!(svc_outcome(&scs, false), SvcOutcome::PendSvCall);
        assert_eq!(svc_outcome(&scs, true), SvcOutcome::PendHardFault);
        scs.scb.set_active(Exception::SvCall);
        assert_eq!(svc_outcome(&scs, false), SvcOutcome::PendHardFault);
        scs.scb.set_active(Exception::Nmi);
        assert_eq!(svc_outcome(&scs, false), SvcOutcome::Lockup);
    }

    #[test]
    fn invalid_t_state_preserves_entry_and_return_context_rules() {
        assert_eq!(invalid_vector_state(Exception::Nmi), FaultOutcome::Lockup);
        assert_eq!(
            invalid_vector_state(Exception::HardFault),
            FaultOutcome::PendHardFault
        );
    }
}
