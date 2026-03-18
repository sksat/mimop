//! ARM Cortex-M0+ processor core.
//!
//! Groups per-core state that belongs together architecturally:
//! - CPU register file (CpuState)
//! - NVIC (part of the Cortex-M0+ processor, not an external peripheral)
//! - Event register (ARM WFE/SEV mechanism)
//!
//! Also includes emulator-specific per-core state:
//! - Decode cache (instruction cache optimization)
//! - WFE sleep tracking
//! - Running flag (core lifecycle)

use crate::cpu::decode_cache::DecodeCache;
use crate::cpu::state::CpuState;
use crate::nvic::Nvic;

pub struct Core {
    pub cpu: CpuState,
    pub nvic: Nvic,
    decode_cache: DecodeCache,
    event_register: bool,
    wfe_sleeping: bool,
    running: bool,
}

impl Core {
    pub fn new(running: bool) -> Self {
        Self {
            cpu: CpuState::default(),
            nvic: Nvic::new(),
            decode_cache: DecodeCache::new(),
            event_register: false,
            wfe_sleeping: false,
            running,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn set_running(&mut self, running: bool) {
        self.running = running;
    }

    pub fn is_wfe_sleeping(&self) -> bool {
        self.wfe_sleeping
    }

    pub fn set_wfe_sleeping(&mut self, sleeping: bool) {
        self.wfe_sleeping = sleeping;
    }

    pub fn event_register(&self) -> bool {
        self.event_register
    }

    pub fn set_event(&mut self) {
        self.event_register = true;
    }

    pub fn clear_event(&mut self) {
        self.event_register = false;
    }

    /// Wake this core from WFE sleep.
    pub fn wake(&mut self) {
        self.wfe_sleeping = false;
    }

    /// Set event and wake (SEV-like behavior).
    pub fn signal_event(&mut self) {
        self.event_register = true;
        self.wfe_sleeping = false;
    }

    /// Destructure into mutable references to CPU, NVIC, and decode cache.
    /// Enables the borrow checker to see disjoint borrows.
    pub(crate) fn as_parts_mut(&mut self) -> (&mut CpuState, &mut Nvic, &mut DecodeCache) {
        (&mut self.cpu, &mut self.nvic, &mut self.decode_cache)
    }

    pub(crate) fn invalidate_decode_cache(&mut self) {
        self.decode_cache.invalidate_all();
    }
}
