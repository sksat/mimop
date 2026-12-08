//! Architectural observation outside the STM32 execution path.
use super::Stm32f411System;
use essiun_core::exec_observe::ExecObserver;
use essiun_cortex_m::observe_frame::Transition;

impl Stm32f411System {
    /// Execute one step and derive boundary entry and instruction retirement.
    /// Firmware-requested resets inside this step emit `core_reset`.
    /// Explicit `reset()` calls occur outside this step and emit no event.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> bool {
        self.cpu.observe.get_or_insert_with(Default::default);
        let pc = self.cpu.pc();
        let before = self.cpu.observe.as_ref().unwrap().cursor();
        let executed = self.executed;
        let tick = self.tick.0;
        let result = self.step_one();
        if self.cpu.observe.is_none() {
            if self.executed != executed && self.halt.is_none() {
                obs.retired(0, pc, tick, 1);
            }
            obs.core_reset(0, self.cpu.pc(), tick);
            self.cpu.observe = Some(Default::default());
            return result;
        }
        let after = self.cpu.observe.as_ref().unwrap();
        let did_execute = self.executed != executed;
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
        if did_execute && !fault && self.halt.is_none() {
            obs.retired(0, insn_pc, tick, 1);
        }
        for event in after.since(before).skip(usize::from(boundary.is_some())) {
            match event {
                Transition::Entry(n, ret, handler) => {
                    obs.exception_entry(0, n, ret, handler, self.tick.0)
                }
                Transition::Return(return_pc) => obs.exception_return(0, return_pc, self.tick.0),
                Transition::None => {}
            }
        }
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
