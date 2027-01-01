//! RP2350 TIMER0 and TIMER1 (§12.8).

pub const TIMER0_BASE: u32 = 0x400b_0000;
pub const TIMER1_BASE: u32 = 0x400b_8000;
pub const TIMER_SIZE: u32 = 0x4000;

/// Default system clock (§8.1), which is also the unit of `Tick`.
pub const SYS_CLK_HZ: u64 = 150_000_000;

pub type Timer = mimop_rp_common::timer::Timer<{ SYS_CLK_HZ / 1_000_000 }, true>;
