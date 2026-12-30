//! Direct ELF execution on the CH32X035F7P6.
mod elf;
mod mmio;
pub use mimop_core::lenient_mmio::{LenientMmioWarning, MmioPolicy};
mod fabric;
#[cfg(test)]
mod tests;
mod timer;
use fabric::Fabric;
use mimop_qingke_v4::Hart;
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct System {
    pub hart: Hart,
    bus: Fabric,
    pub now: u64,
    entry: u32,
    next_cpu: u64,
}
#[derive(Clone)]
pub struct Snapshot(System);
impl System {
    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) {
        self.bus.fallback.policy = policy
    }
    pub fn warnings(&self) -> &[LenientMmioWarning] {
        self.bus.fallback.store.warnings()
    }

    pub fn save(&self) -> Snapshot {
        Snapshot(self.clone())
    }
    pub fn restore(state: Snapshot) -> Self {
        state.0
    }
    /// PB12 transitions at the resolved pad, in 48 MHz ticks.
    pub fn edges(&self) -> &[(u64, bool)] {
        &self.bus.edges
    }
    /// Whether PC17 TX and PC16 RX are connected, respectively.
    pub fn uart4_route(&self) -> (bool, bool) {
        self.bus.uart4_route()
    }
    pub fn step_one(&mut self) -> Result<(), String> {
        self.now = self.next_cpu;
        self.bus.now = self.now;
        self.bus.fallback.pc = self.hart.pc;
        if self.bus.cycles >= self.bus.due {
            self.bus.sync();
            self.bus.schedule(&mut self.hart.pfic)
        }
        let div = self.bus.div();
        self.hart
            .step(&mut self.bus)
            .map_err(|e| format!("tick {} PC {:#x}: {e}", self.now, self.hart.pc))?;
        if self.hart.pfic.reset_requested {
            self.hart = Hart::default();
            self.hart.pc = self.entry;
            self.bus.reset();
        }
        if self.bus.dirty {
            self.bus.schedule(&mut self.hart.pfic)
        }
        self.bus.cycles += 1;
        self.next_cpu += div;
        self.now = self.next_cpu;
        Ok(())
    }
    pub fn run_until(&mut self, end: u64) -> Result<(), String> {
        if end < self.now {
            return Err("time reversal".into());
        }
        while self.next_cpu < end {
            self.step_one()?
        }
        self.now = end;
        Ok(())
    }
}
