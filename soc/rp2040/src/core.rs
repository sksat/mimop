//! ARM Cortex-M0+ processor core.
//!
//! Groups per-core state that belongs together architecturally:
//! - CPU register file (CpuState)
//! - SCS, including NVIC, SCB, and SysTick
//! - Event register (ARM WFE/SEV mechanism)
//!
//! Also includes emulator-specific per-core state:
//! - Decode cache (instruction cache optimization)
//! - WFE and WFI sleep tracking
//! - Running flag (core lifecycle)

use crate::cpu::decode_cache::DecodeCache;
use crate::cpu::state::CpuState;
use mimop::derived_clock::DerivedClock;
use mimop_cortex_m::v6m::scs::Scs;
use mimop_cortex_m::v6m::systick::Generated;

pub type RpScs = Scs<32, mimop_cortex_m::v6m::pmsav6::Pmsa<8>, Generated>;

/// Instruction that suspended execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SleepKind {
    Wfe,
    Wfi,
    ExceptionReturn,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Core {
    pub cpu: CpuState,
    pub scs: RpScs,
    // Cache: a cold cache is correct after restore and avoids stale instruction bytes.
    #[serde(skip, default = "DecodeCache::new")]
    decode_cache: DecodeCache,
    event_register: bool,
    sleep_kind: Option<SleepKind>,
    running: bool,
}

impl Clone for Core {
    fn clone(&self) -> Self {
        let Self {
            cpu,
            scs,
            decode_cache: _, // cache: a cold decode cache avoids stale instructions
            event_register,
            sleep_kind,
            running,
        } = self;
        Self {
            cpu: cpu.clone(),
            scs: scs.clone(),
            // A clone must not inherit stale decoded instructions.
            decode_cache: DecodeCache::new(),
            event_register: *event_register,
            sleep_kind: *sleep_kind,
            running: *running,
        }
    }
}

impl Core {
    pub fn new(running: bool) -> Self {
        Self {
            cpu: CpuState::default(),
            // RP2040's watchdog TICK generator is approximated by a fixed 1 us reference grid.
            scs: RpScs::new(DerivedClock::new(crate::timer::TICKS_PER_US, 1), 0),
            decode_cache: DecodeCache::new(),
            event_register: false,
            sleep_kind: None,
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
        self.sleep_kind == Some(SleepKind::Wfe)
    }

    pub fn set_wfe_sleeping(&mut self, sleeping: bool) {
        self.sleep_kind = sleeping.then_some(SleepKind::Wfe);
    }

    /// Whether execution is suspended by WFE or WFI.
    pub fn is_sleeping(&self) -> bool {
        self.sleep_kind.is_some()
    }

    /// Executes nothing: asleep, not launched, or held in reset by the PSM.
    pub fn is_parked(&self) -> bool {
        !self.running || self.is_sleeping()
    }

    /// Kind of sleep, if any; WFI leaves the event register untouched.
    pub fn sleep_kind(&self) -> Option<SleepKind> {
        self.sleep_kind
    }

    /// Enter or leave WFI sleep after the instruction retires.
    pub fn set_wfi_sleeping(&mut self, sleeping: bool) {
        self.sleep_kind = sleeping.then_some(SleepKind::Wfi);
    }

    pub(crate) fn sleep_on_exit(&mut self) {
        self.sleep_kind = Some(SleepKind::ExceptionReturn);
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

    /// Wake this core from WFE or WFI sleep.
    pub fn wake(&mut self) {
        self.sleep_kind = None;
    }

    /// Set event and wake (SEV-like behavior).
    pub fn signal_event(&mut self) {
        self.event_register = true;
        if self.sleep_kind == Some(SleepKind::Wfe) {
            self.sleep_kind = None;
        }
    }

    /// Destructure into mutable references to CPU, NVIC, and decode cache.
    /// Enables the borrow checker to see disjoint borrows.
    pub(crate) fn as_parts_mut(&mut self) -> (&mut CpuState, &mut RpScs, &mut DecodeCache) {
        (&mut self.cpu, &mut self.scs, &mut self.decode_cache)
    }

    /// Current active exception nesting depth.
    pub fn active_exception_depth(&self) -> usize {
        self.scs.active_exception_count() as usize
    }

    pub(crate) fn invalidate_decode_cache(&mut self) {
        self.decode_cache.invalidate_all();
    }
}
