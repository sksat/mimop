use super::profile::MainlineProfile;
use super::state::{CpuState, ExecMode};
use essiun_core::bus::BusAccessor;

/// CPACR MMIO address (SCB, ARMv8-M). Read through the bus so the executor
/// stays decoupled from the SCS object — the SystemBus routes this offset to
/// `Scs`. A bus that does not map the SCS (e.g. a bare `MockBus`) returns an
/// error, which is treated as "every coprocessor disabled".
pub const CPACR_ADDR: u32 = 0xE000_ED88;

/// CONTROL.nPRIV (bit 0): Thread mode is unprivileged.
pub const CONTROL_NPRIV: u8 = 0x01;

/// Current CPACR value, or 0 (all access denied) when the bus has no SCS.
pub fn read_cpacr<Ctx, B: BusAccessor<Ctx>>(bus: &mut B, ctx: &Ctx) -> u32 {
    bus.read_sysreg32(ctx, CPACR_ADDR).unwrap_or(0)
}

/// ARMv8-M privilege: Handler mode is always privileged; Thread mode is
/// privileged unless `CONTROL.nPRIV` (bit 0) is set.
pub fn is_privileged<P: MainlineProfile>(state: &CpuState<P>) -> bool {
    state.mode() == ExecMode::Handler || state.control() & CONTROL_NPRIV == 0
}

/// Whether CPACR grants access to coprocessor `coproc` (0..=15) at the
/// given privilege level. `CPn` occupies CPACR bits `[2n+1:2n]` (so CP10 =
/// `[21:20]`, CP11 = `[23:22]`).
pub fn cp_enabled(cpacr: u32, coproc: u8, privileged: bool) -> bool {
    match (cpacr >> (2 * (coproc as u32 & 0xF))) & 0b11 {
        0b01 => privileged,
        0b11 => true,
        // 0b00 = access denied, 0b10 = reserved (UNPREDICTABLE; deny).
        _ => false,
    }
}
