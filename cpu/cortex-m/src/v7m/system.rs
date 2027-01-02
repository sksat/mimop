//! Decisions at instruction exits and state restoration.
use crate::v7m::{
    V7mChip, delivery as exception,
    scs::{OP_LIMITS_PENDING, Scs},
    sleep::{SleepKind, SleepState},
};
use crate::v7m::{
    V7mProfile,
    execute::CpuError,
    state::{CpuState, ExecMode},
};
use mimop::{bus::BusError, state::StateError};

/// Reject restored exclusive monitors with a size no LDREX/STREX can tag.
pub fn validate_monitor<P: V7mProfile>(cpu: &CpuState<P>) -> Result<(), StateError> {
    if cpu
        .local_monitor
        .is_some_and(|tag| !matches!(tag.size, 1 | 2 | 4))
    {
        return Err(StateError::InvalidState(
            "Cortex-M exclusive monitor size".into(),
        ));
    }
    Ok(())
}

/// Reject restored interrupt state at positions this chip reserves, because
/// NVIC reads rely on those bits being clear.
pub fn validate_nvic<C: V7mChip>(scs: &Scs<C>) -> Result<(), StateError> {
    if scs.nvic.valid_geometry() {
        Ok(())
    } else {
        Err(StateError::InvalidState(
            "NVIC state at reserved positions".into(),
        ))
    }
}

/// Execute-never fetches remain eligible for architectural fault delivery.
pub fn silicon_halt<P: V7mProfile>(
    error: &CpuError<P>,
    pc: u32,
    unmodelled: impl FnOnce(u32) -> bool,
) -> Option<String> {
    if let CpuError::BusError(BusError::Unmapped { address })
    | CpuError::FetchError(BusError::Unmapped { address }) = error
        && unmodelled(*address)
        && !(matches!(error, CpuError::FetchError(_)) && exception::default_map_xn(*address))
    {
        return Some(format!(
            "unmodelled silicon address {address:#010x} at PC {pc:#010x}"
        ));
    }
    None
}

/// Halt reason for a CPU error that is not delivered as a fault.
pub fn cpu_halt<P: V7mProfile>(error: &CpuError<P>, pc: u32) -> String {
    let address = match error {
        CpuError::BusError(bus) | CpuError::FetchError(bus) => {
            let (BusError::Unmapped { address }
            | BusError::Alignment { address, .. }
            | BusError::ReadOnly { address }
            | BusError::AccessViolation { address }
            | BusError::SecurityViolation { address }
            | BusError::PrivilegeViolation { address }
            | BusError::Refused { address }) = bus;
            format!(" at address {address:#010x}")
        }
        _ => String::new(),
    };
    format!("CPU error at PC {pc:#010x}: {error:?}{address}")
}

/// Rare outcome of an instruction exit that needs the whole machine.
pub enum Exit {
    /// Stop with this reason.
    Halt(String),
    /// Perform a system reset (AIRCR.SYSRESETREQ).
    Reset,
}

/// Apply the first pending hint or control request. Sleep and event updates
/// are written in place, so the common WFI/WFE/SEV exits build no message.
/// Only the selected request is consumed; a pending reset survives an
/// unsupported operation.
pub fn take_control<C: V7mChip>(
    cpu: &mut CpuState<C::Profile>,
    scs: &mut Scs<C>,
    sleep: &mut SleepState<C>,
    pc: u32,
    op_limits: &mut mimop::op_limits::BusAttention,
) -> Option<Exit> {
    if let Some(reason) = scs.take_control_slot() {
        if reason == OP_LIMITS_PENDING {
            forward_op_limits(scs, op_limits);
            return None;
        }
        return Some(Exit::Halt(format!("{reason} at PC {pc:#010x}")));
    } else if scs.take_reset_request() {
        return Some(Exit::Reset);
    } else if cpu.wfi_requested {
        cpu.wfi_requested = false;
        return enter_wfi(scs, sleep, pc).map(Exit::Halt);
    } else if cpu.wfe_requested {
        cpu.wfe_requested = false;
        if sleep.event {
            sleep.event = false;
        } else {
            sleep.kind = Some(SleepKind::Wfe);
        }
    } else if cpu.sev_requested {
        cpu.sev_requested = false;
        sleep.event = true;
    }
    None
}

/// SCS violations join the bus's list so the next boundary applies the
/// operating-limit policy to both sources alike.
#[cold]
#[inline(never)]
fn forward_op_limits<C: V7mChip>(scs: &mut Scs<C>, op_limits: &mut mimop::op_limits::BusAttention) {
    op_limits.extend_op_limits(scs.take_op_limits());
}

/// SLEEPONEXIT only applies on the final return to Thread mode.
pub fn sleep_on_exit<C: V7mChip>(
    mode: ExecMode,
    scs: &Scs<C>,
    sleep: &mut SleepState<C>,
    pc: u32,
) -> Option<String> {
    if mode == ExecMode::Thread && scs.active_count() == 0 && scs.scr() & (1 << 1) != 0 {
        enter_wfi(scs, sleep, pc)
    } else {
        None
    }
}

fn enter_wfi<C: V7mChip>(scs: &Scs<C>, sleep: &mut SleepState<C>, pc: u32) -> Option<String> {
    if !C::SUPPORTS_DEEP_SLEEP && scs.scr() & (1 << 2) != 0 {
        return Some(format!(
            "unsupported: SLEEPDEEP (Stop/Standby) at PC {pc:#010x}"
        ));
    }
    sleep.kind = Some(SleepKind::Wfi);
    None
}
