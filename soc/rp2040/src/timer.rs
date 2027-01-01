//! RP2040 TIMER (§4.6).

/// Default system clock, which is also the unit of `Tick`.
pub const SYS_CLK_HZ: u64 = 125_000_000;
pub const TICKS_PER_US: u64 = SYS_CLK_HZ / 1_000_000;

pub type Timer = mimop_rp_common::timer::Timer<TICKS_PER_US, false>;
