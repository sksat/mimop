//! Single-core halting debug. The host supplies power, memory and cache hooks.
/// Keep breakpoint checks outside the normal execution loop.
#[macro_export]
macro_rules! impl_cortex_m_debug {
    ([$($bounds:tt)*] $system:ty, $arch:ident, $count:expr) => {
        use essiun_core::debug::{BreakpointId, CoreId, DebugTarget, RegisterId, StopReason};
        impl $($bounds)* $system {
            fn debug_halt(&mut self) {
                self.debug.halt();
                // Halting debug completes WFI/WFE (DDI0403E B1.5.19).
                self.wake_for_debug();
            }
            fn stop_or(&self, reason: StopReason) -> StopReason {
                self.halt_reason()
                    .map_or(reason, |s| StopReason::Error(s.into()))
            }
        }

        impl $($bounds)* DebugTarget for $system {
            fn core_count(&self) -> CoreId {
                1
            }
            fn current_tick(&self) -> Tick {
                self.tick
            }
            fn halt(&mut self, core: CoreId) {
                if core == 0 {
                    self.debug_halt();
                }
            }
            fn resume(&mut self, core: CoreId) {
                if core == 0 {
                    self.debug.resume(self.debug_pc());
                }
            }
            fn is_halted(&self, core: CoreId) -> bool {
                core != 0 || self.debug.halted() || self.is_halted()
            }
            fn reset(&mut self) {
                if let Err(reason) = self.reset() {
                    self.halt = Some(reason);
                }
            }
            fn single_step(&mut self, core: CoreId) -> StopReason {
                if core != 0 {
                    return StopReason::Error("invalid core ID".into());
                }
                if let Some(reason) = &self.halt {
                    self.debug.halt();
                    return StopReason::Error(reason.clone());
                }
                self.debug_halt();
                self.step_one();
                // The pending step event also completes a newly executed WFI/WFE.
                self.debug_halt();
                self.stop_or(StopReason::SingleStep)
            }
            fn run_until_stop(&mut self, limit: Tick) -> StopReason {
                if self.debug.halted() || self.is_halted() {
                    return self.stop_or(StopReason::HaltRequest);
                }
                if !self.debug.has_breakpoints() {
                    self.run_until(limit);
                } else {
                    loop {
                        let pc = self.debug_pc();
                        if self.debug.should_stop(pc) {
                            self.debug_halt();
                            return self.stop_or(StopReason::Breakpoint(pc));
                        }
                        if self.tick >= limit {
                            break;
                        }
                        self.debug.clear_skip();
                        if !self.step_one() {
                            break;
                        }
                    }
                }
                self.stop_or(StopReason::HaltRequest)
            }
            fn register_count(&self) -> RegisterId {
                $count
            }
            fn read_register(&self, core: CoreId, id: RegisterId) -> Option<u32> {
                if core != 0 {
                    return None;
                }
                $crate::$arch::debug_regs::read_debug_register(&self.cpu, id)
            }
            fn write_register(&mut self, core: CoreId, id: RegisterId, value: u32) -> bool {
                if core != 0
                    || !$crate::$arch::debug_regs::write_debug_register(
                        &mut self.cpu,
                        id,
                        value,
                    )
                {
                    return false;
                }
                self.boundary_dirty = true;
                true
            }
            fn set_breakpoint(&mut self, addr: u32) -> Option<BreakpointId> {
                self.peek(addr, 1)?;
                self.debug.insert(addr)
            }
            fn clear_breakpoint(&mut self, id: BreakpointId) -> bool {
                self.debug.remove(id)
            }

            fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
                for (i, b) in buf.iter_mut().enumerate() {
                    let Some(v) = addr.checked_add(i as u32).and_then(|a| self.peek(a, 1)) else {
                        return i;
                    };
                    *b = v as u8;
                }
                buf.len()
            }
            fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
                if self.peek(addr, 1).is_none() {
                    if addr & 3 == 0
                        && let Ok(word) = data.try_into()
                        && self.cpu_write32(addr, u32::from_le_bytes(word)).is_ok()
                    {
                        return 4;
                    }
                    return 0;
                }
                let mut n = 0;
                for &byte in data {
                    let Some(a) = addr.checked_add(n) else { break };
                    if !self.debug_patch(a, byte) {
                        break;
                    }
                    n += 1;
                }
                if n != 0 {
                    self.invalidate_debug_code();
                }
                n as usize
            }
        }
    };
}
