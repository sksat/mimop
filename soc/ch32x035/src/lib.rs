//! Direct ELF execution on the CH32X035F7P6.
mod elf;
mod pads;
mod state;
pub use pads::*;
mod mmio;
pub use mimop_core::lenient_mmio::{LenientMmioWarning, MmioPolicy};
mod fabric;
#[cfg(test)]
mod tests;
mod timer;
use fabric::Fabric;
use mimop_qingke_v4::Hart;
#[derive(serde::Serialize, serde::Deserialize, Clone, Default, Debug, PartialEq, Eq)]
/// CH32X035F7P6 with a single V4C hart.
pub struct System {
    /// Processor and interrupt controller.
    pub hart: Hart,
    bus: Fabric,
    /// Virtual time in 48 MHz ticks.
    pub now: u64,
    entry: u32,
    next_cpu: u64,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
/// In-memory checkpoint including peripheral deadlines.
pub struct Snapshot(System);
impl System {
    /// Choose how unsupported peripheral accesses are handled.
    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) {
        self.bus.fallback.policy = policy
    }

    /// Diagnostics collected by lenient MMIO.
    pub fn warnings(&self) -> &[LenientMmioWarning] {
        self.bus.fallback.store.warnings()
    }

    /// Capture a checkpoint at the current virtual time.
    pub fn save(&self) -> Snapshot {
        Snapshot(self.clone())
    }

    /// Resume from a checkpoint.
    pub fn restore(state: Snapshot) -> Self {
        state.0
    }

    /// Whether PC17 TX and PC16 RX are connected, respectively.
    pub fn uart4_route(&self) -> (bool, bool) {
        self.bus.uart4_route()
    }

    /// Process the next CPU boundary and schedule its successor.
    pub fn step_one(&mut self) -> Result<(), String> {
        self.now = self.next_cpu;
        self.bus.now = self.now;
        self.bus.fallback.pc = self.hart.pc;
        if self.bus.cycles >= self.bus.due {
            self.bus.sync();
            self.bus.serial_events()?;
            self.bus.schedule(&mut self.hart.pfic)?
        }
        self.hart
            .step(&mut self.bus)
            .map_err(|e| format!("tick {} PC {:#x}: {e}", self.now, self.hart.pc))?;
        if self.hart.pfic.reset_requested {
            self.hart = Hart::default();
            self.hart.pc = self.entry;
            self.bus.reset()?;
        }
        if self.bus.dirty {
            self.bus.schedule(&mut self.hart.pfic)?
        }
        self.bus.cycles += 1;
        self.next_cpu += self.bus.div();
        self.now = self.next_cpu;
        Ok(())
    }

    /// Execute CPU boundaries strictly before the given 48 MHz tick.
    pub fn run_until(&mut self, end: u64) -> Result<(), String> {
        if end < self.now {
            return Err("time reversal".into());
        }
        while self.next_cpu < end {
            if self.hart.idle_until_event() && self.bus.cycles < self.bus.due && !self.bus.dirty {
                let div = self.bus.div();
                let skip =
                    (self.bus.due - self.bus.cycles).min((end - self.next_cpu).div_ceil(div));
                self.bus.cycles += skip;
                self.next_cpu += skip * div;
                self.bus.now = self.next_cpu - div;
                self.bus.fallback.pc = self.hart.pc;
                continue;
            }
            self.step_one()?
        }
        self.now = end;
        Ok(())
    }
}
