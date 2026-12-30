//! Architectural observation outside the STM32 execution path.
use super::Stm32f4System;
#[cfg(test)]
use super::Stm32f411System;
use crate::chip::F4Chip;
use mimop_core::exec_observe::ExecObserver;
use mimop_cortex_m::mainline::observe::ObservedStep;

impl<C: F4Chip> Stm32f4System<C> {
    /// Execute one step and derive boundary entry and instruction retirement.
    /// Firmware-requested resets inside this step emit `core_reset`.
    /// Explicit `reset()` calls occur outside this step and emit no event.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> bool {
        let step = ObservedStep::begin(&mut self.cpu, self.executed, self.tick);
        let result = self.step_one();
        let halted = self.halt.is_some();
        step.finish(&mut self.cpu, self.executed, self.tick, halted, obs);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_step_does_not_enable_recording() {
        let mut sys = Stm32f411System::new(None);
        sys.step_one();
        assert!(sys.cpu.observe.is_none());
    }
}
