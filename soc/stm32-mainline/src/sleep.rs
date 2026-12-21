//! ARMv7-M event register and sleep state (DDI 0403E B1.5.17-B1.5.19).
use crate::{
    MainlineChip, exception,
    nvic::{NvicGeometry, NvicWords},
    scs::Scs,
};
use essiun_cortex_m::mainline::state::CpuState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SleepKind {
    /// Wait for interrupt eligibility under DDI 0403E B1.5.19.
    Wfi,
    /// Wait for an event or preempting exception under DDI 0403E B1.5.18.
    Wfe,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct SleepState<C: MainlineChip> {
    pub kind: Option<SleepKind>,
    pub event: bool,
    last_pending: <C::Irqs as NvicGeometry>::Words,
    last_system: [bool; 7],
}

impl<C: MainlineChip> Default for SleepState<C> {
    fn default() -> Self {
        Self {
            kind: None,
            event: false,
            last_pending: NvicWords::ZERO,
            last_system: [false; 7],
        }
    }
}

impl<C: MainlineChip> SleepState<C> {
    /// Halting debug entry completes WFI/WFE without consuming an event (DDI0403E B1.5.19).
    pub fn wake_for_debug(&mut self) -> bool {
        self.kind.take().is_some()
    }

    pub fn observe_pending(&mut self, scs: &Scs<C>) {
        let pending = scs.nvic.pending_words();
        let active = scs.nvic.active_words();
        let system = [2, 4, 5, 6, 11, 14, 15].map(|n| scs.raw_pending(n));
        if scs.scr() & (1 << 4) != 0
            && (pending
                .as_ref()
                .iter()
                .zip(self.last_pending)
                .zip(active)
                .any(|((&a, b), active)| a & !b & !active != 0)
                || system
                    .iter()
                    .zip(self.last_system)
                    .zip([2, 4, 5, 6, 11, 14, 15])
                    .any(|((&a, b), n)| a && !b && !scs.active(n)))
        {
            self.event = true;
        }
        self.last_pending = pending;
        self.last_system = system;
    }

    pub fn wake(&mut self, cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> bool {
        if self.kind.is_none() {
            return true;
        }
        match self.kind {
            Some(SleepKind::Wfi) if exception::choose_for_wake(cpu, scs).is_some() => {
                self.kind = None
            }
            Some(SleepKind::Wfe) if self.event => {
                self.event = false;
                self.kind = None;
            }
            Some(SleepKind::Wfe) if exception::choose(cpu, scs).is_some() => self.kind = None,
            _ => {}
        }
        self.kind.is_none()
    }
}
