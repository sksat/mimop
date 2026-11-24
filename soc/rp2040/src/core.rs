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

/// Maximum nesting depth for active exceptions.
/// Cortex-M0+ has 4 priority levels for external IRQs, plus system exceptions.
const MAX_EXCEPTION_DEPTH: usize = 8;

pub struct Core {
    pub cpu: CpuState,
    pub nvic: Nvic,
    decode_cache: DecodeCache,
    event_register: bool,
    wfe_sleeping: bool,
    running: bool,
    /// Stack of active exception numbers (architectural, i.e., IRQ + 16).
    /// Tracks nesting order for correct active bit clearing on exception return.
    /// Stored in Core (not NVIC) because system exceptions are not part of NVIC.
    active_exception_stack: Vec<u8>,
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
            active_exception_stack: Vec::new(),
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

    /// Disjoint execution state plus the exception stack for contention rollback.
    pub(crate) fn as_dual_parts_mut(
        &mut self,
    ) -> (&mut CpuState, &mut Nvic, &mut DecodeCache, &mut Vec<u8>) {
        (
            &mut self.cpu,
            &mut self.nvic,
            &mut self.decode_cache,
            &mut self.active_exception_stack,
        )
    }

    /// Push an exception number onto the active exception stack.
    /// Called during exception entry. Panics if nesting exceeds MAX_EXCEPTION_DEPTH.
    pub fn push_active_exception(&mut self, exception_number: u8) {
        assert!(
            self.active_exception_stack.len() < MAX_EXCEPTION_DEPTH,
            "active exception stack overflow: depth {} exceeds max {}",
            self.active_exception_stack.len(),
            MAX_EXCEPTION_DEPTH
        );
        self.active_exception_stack.push(exception_number);
    }

    /// Pop the most recently entered exception number from the stack.
    /// Called during exception return. Returns None if the stack is empty.
    pub fn pop_active_exception(&mut self) -> Option<u8> {
        self.active_exception_stack.pop()
    }

    /// Current active exception nesting depth.
    pub fn active_exception_depth(&self) -> usize {
        self.active_exception_stack.len()
    }

    /// Clear the active exception stack. Called on core reset/relaunch.
    pub fn reset_active_exceptions(&mut self) {
        self.active_exception_stack.clear();
    }

    /// Truncate exception stack to given depth (for contention rollback).
    pub fn truncate_exception_stack(&mut self, depth: usize) {
        self.active_exception_stack.truncate(depth);
    }

    pub(crate) fn invalidate_decode_cache(&mut self) {
        self.decode_cache.invalidate_all();
    }
}
