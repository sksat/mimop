//! Execution events emitted by observed single-step paths.

/// Receives the exact architectural execution stream of the single-step path.
pub trait ExecObserver {
    /// An instruction retired on `core`. `pc` is its byte address (Thumb bit
    /// clear; AVR word PC multiplied by two). `tick` is the virtual tick when
    /// it started; `ticks` excludes interrupt-entry latency.
    fn retired(&mut self, core: u8, pc: u32, tick: u64, ticks: u32);

    /// An exception or interrupt was taken after stacking and vector fetch
    /// committed. `exception` is the architectural number, `return_pc` is the
    /// byte address resumed on return, and `handler_pc` is the first handler
    /// instruction byte address (the vector slot on AVR).
    /// `tick` is the commit tick, at least `tick + ticks` of any instruction
    /// retired earlier on this core in the same step.
    fn exception_entry(
        &mut self,
        core: u8,
        exception: u16,
        return_pc: u32,
        handler_pc: u32,
        tick: u64,
    ) {
        let _ = (core, exception, return_pc, handler_pc, tick);
    }

    /// An exception return committed and resumed at `return_pc` (byte address).
    /// `tick` is the commit tick, at least the end of any instruction retired
    /// earlier on this core in the same step.
    fn exception_return(&mut self, core: u8, return_pc: u32, tick: u64) {
        let _ = (core, return_pc, tick);
    }

    /// The core was reset, discarding its call stack. `pc` is its new byte PC.
    fn core_reset(&mut self, core: u8, pc: u32, tick: u64) {
        let _ = (core, pc, tick);
    }

    /// The host reset the whole board between steps (a scheduled reset
    /// input), so every core's call stack is gone.
    fn board_reset(&mut self, tick: u64) {
        let _ = tick;
    }
}

/// Observer that intentionally discards events.
pub struct NoObserver;

impl ExecObserver for NoObserver {
    fn retired(&mut self, _: u8, _: u32, _: u64, _: u32) {}
}

/// An architectural event recorded during an observed step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecEvent {
    /// An instruction retired.
    Retired {
        /// Hardware core index.
        core: u8,
        /// Instruction byte address.
        pc: u32,
        /// Virtual tick at instruction start.
        tick: u64,
        /// Instruction duration in ticks.
        ticks: u32,
    },
    /// An exception or interrupt entered.
    ExceptionEntry {
        /// Hardware core index.
        core: u8,
        /// Architectural exception number.
        exception: u16,
        /// Byte address resumed on return.
        return_pc: u32,
        /// Handler entry byte address.
        handler_pc: u32,
        /// Virtual tick at entry.
        tick: u64,
    },
    /// An exception return committed.
    ExceptionReturn {
        /// Hardware core index.
        core: u8,
        /// Resumed instruction byte address.
        return_pc: u32,
        /// Virtual tick at return.
        tick: u64,
    },
    /// A core reset.
    CoreReset {
        /// Hardware core index.
        core: u8,
        /// New byte PC.
        pc: u32,
        /// Virtual tick at reset.
        tick: u64,
    },
    /// The host reset the whole board between steps.
    BoardReset {
        /// Virtual tick of the boundary.
        tick: u64,
    },
}

/// Observer that appends events in execution order.
#[derive(Debug, Default)]
pub struct RecordingObserver {
    /// Events collected so far.
    pub events: Vec<ExecEvent>,
}

impl ExecObserver for RecordingObserver {
    fn retired(&mut self, core: u8, pc: u32, tick: u64, ticks: u32) {
        self.events.push(ExecEvent::Retired {
            core,
            pc,
            tick,
            ticks,
        });
    }

    fn exception_entry(
        &mut self,
        core: u8,
        exception: u16,
        return_pc: u32,
        handler_pc: u32,
        tick: u64,
    ) {
        self.events.push(ExecEvent::ExceptionEntry {
            core,
            exception,
            return_pc,
            handler_pc,
            tick,
        });
    }

    fn core_reset(&mut self, core: u8, pc: u32, tick: u64) {
        self.events.push(ExecEvent::CoreReset { core, pc, tick });
    }

    fn exception_return(&mut self, core: u8, return_pc: u32, tick: u64) {
        self.events.push(ExecEvent::ExceptionReturn {
            core,
            return_pc,
            tick,
        });
    }

    fn board_reset(&mut self, tick: u64) {
        self.events.push(ExecEvent::BoardReset { tick });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observers_accept_all_event_kinds_through_trait_object() {
        let mut recording = RecordingObserver::default();
        let obs: &mut dyn ExecObserver = &mut recording;
        obs.retired(1, 0x100, 3, 2);
        obs.exception_entry(1, 15, 0x104, 0x200, 5);
        obs.core_reset(1, 0, 6);
        assert_eq!(
            recording.events,
            [
                ExecEvent::Retired {
                    core: 1,
                    pc: 0x100,
                    tick: 3,
                    ticks: 2
                },
                ExecEvent::ExceptionEntry {
                    core: 1,
                    exception: 15,
                    return_pc: 0x104,
                    handler_pc: 0x200,
                    tick: 5
                },
                ExecEvent::CoreReset {
                    core: 1,
                    pc: 0,
                    tick: 6
                },
            ]
        );
        let mut none = NoObserver;
        none.retired(0, 0, 0, 1);
        none.exception_entry(0, 0, 0, 0, 0);
        none.core_reset(0, 0, 0);
    }
}
