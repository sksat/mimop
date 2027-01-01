//! ARMv7-M exception arbitration and delivery (DDI 0403E B1.5).
use crate::v7m::{
    V7mChip,
    bus::V7mBus,
    cpu_bus::{AccessContext, CpuView, Execution},
    scs::{CoreScs, Scs},
};
use crate::v7m::{
    V7mProfile,
    exc_return::{exc_return_integrity, is_exc_return},
    exception::{
        enter_after_failed_stacking, enter_tail_chained, exception_return, push_exception_frame,
    },
    execute::CpuError,
    state::{CpuState, ExecMode},
};
use mimop::bus::{AccessWidth, BusError};

/// Compute the current preemption ceiling from active handlers and masks.
pub fn execution_priority<C: V7mChip>(cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> i16 {
    execution_priority_with(cpu, scs, true)
}

/// Only FAULTMASK and the two fixed-priority handlers can lower priority below zero.
#[inline]
pub fn negative_priority<C: V7mChip>(cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> bool {
    let negative = cpu.faultmask || scs.active(2) || scs.active(3);
    debug_assert_eq!(negative, execution_priority(cpu, scs) < 0);
    negative
}

fn execution_priority_with<C: V7mChip>(
    cpu: &CpuState<C::Profile>,
    scs: &Scs<C>,
    honour_primask: bool,
) -> i16 {
    let mut priority = scs
        .active_exceptions()
        .map(|n| scs.group_priority(scs.priority(n)))
        .min()
        .unwrap_or(256);
    if honour_primask && cpu.primask {
        priority = priority.min(0);
    }
    if cpu.basepri != 0 {
        priority = priority.min(scs.group_priority(cpu.basepri as i16));
    }
    if cpu.faultmask {
        priority = priority.min(-1);
    }
    priority
}

/// Select the highest-priority exception eligible to preempt.
pub fn choose<C: V7mChip>(cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> Option<u16> {
    let execution = execution_priority(cpu, scs);
    scs.pending_exceptions()
        .filter(|&n| scs.group_priority(scs.priority(n)) < execution)
        .min_by_key(|&n| (scs.priority(n), n))
}

/// WFI wake ignores PRIMASK but retains BASEPRI and FAULTMASK (DDI 0403E B1.5.19).
pub fn choose_for_wake<C: V7mChip>(cpu: &CpuState<C::Profile>, scs: &Scs<C>) -> Option<u16> {
    let priority = execution_priority_with(cpu, scs, false);
    scs.pending_exceptions()
        .filter(|&n| scs.group_priority(scs.priority(n)) < priority)
        .min_by_key(|&n| (scs.priority(n), n))
}

// DDI 0403E B3.5.1: vector reads always use the default map.
fn vector<C: V7mChip, B: V7mBus<Chip = C>>(
    bus: &mut B,
    scs: &mut Scs<C>,
    n: u16,
) -> Result<(u16, u32), String> {
    let base = match scs.vtor() {
        0 => bus.zero_vectors(),
        base => base,
    };
    let address = base.wrapping_add(u32::from(n) * 4);
    match bus.cpu_load::<true>(address, AccessWidth::Word) {
        Ok(v) => Ok((n, v)),
        Err(error) => {
            scs.latch_vecttbl();
            if n == 3 {
                return Err(format!(
                    "lockup: HardFault vector at {address:#010x}: {error:?}"
                ));
            }
            let hf = base + 12;
            bus.cpu_load::<true>(hf, AccessWidth::Word)
                .map(|v| (3, v))
                .map_err(|e| format!("lockup: HardFault vector at {hf:#010x}: {e:?}"))
        }
    }
}

// Arm DDI0553B.n F1.2.6. Tail chaining exits one handler and enters the next.
fn trace<C: V7mChip, B: V7mBus<Chip = C>>(scs: &Scs<C>, bus: &mut B, event: u32, n: u16) {
    if scs.trace_exceptions() {
        bus.trace_data(0x0c, AccessWidth::HalfWord, event << 12 | u32::from(n));
    }
}

fn activate<C: V7mChip>(scs: &mut Scs<C>, n: u16) {
    scs.clear_pending(n);
    scs.set_system_active(n, true);
    if n >= 16 {
        scs.nvic.set_active((n - 16) as usize, true);
    }
    scs.set_vectactive(n);
}

/// Enter a pending exception at an instruction boundary.
pub fn take<C: V7mChip, B: V7mBus<Chip = C>>(
    cpu: &mut CpuState<C::Profile>,
    bus: &mut B,
    scs: &mut Scs<C>,
    n: u16,
) -> Result<(), String> {
    let requested = n;
    let (n, handler) = vector(bus, scs, n)?;
    let exec = execution_priority(cpu, scs);
    if n == 3 && requested != 3 && exec <= -1 {
        return Err(format!(
            "lockup: vector fault in exception {requested} at PC {:#010x}",
            cpu.pc()
        ));
    }
    let (lazy, capture) = C::Core::prepare_entry(cpu, scs, exec);
    // Entry and return sample CCR independently (DDI 0403E B1.5.6/B1.5.8).
    let stkalign = scs.stkalign();
    let execution = Execution::select(bus, scs);
    let result = if execution == Execution::Plain {
        let mut wrapper = CpuView::<_, false>::new(bus, scs, true);
        push_exception_frame(cpu, &mut wrapper, &(), n, handler, lazy, stkalign)
    } else {
        // DDI 0403E B1.5.6 PushStack uses the interrupted context.
        let privileged = cpu.mode() == ExecMode::Handler || cpu.control() & 1 == 0;
        let context = AccessContext::fixed(privileged, exec < 0);
        if execution == Execution::Flash {
            let mut wrapper = CpuView::<_, true, _, true>::new(bus, scs, context);
            push_exception_frame(cpu, &mut wrapper, &(), n, handler, lazy, stkalign)
        } else {
            let mut wrapper = CpuView::<_, true, _, false>::new(bus, scs, context);
            push_exception_frame(cpu, &mut wrapper, &(), n, handler, lazy, stkalign)
        }
    };
    match result {
        Ok(fpcar) => {
            C::Core::finish_entry(scs, capture, fpcar);
            activate(scs, n);
            trace(scs, bus, 1, n);
            Ok(())
        }
        Err(failure) => {
            let (primary, status) = if matches!(
                failure.fault,
                crate::v7m::exception::StackingFault::Bus(BusError::AccessViolation { .. })
            ) {
                (4, 1 << 4)
            } else {
                (5, 1 << 12)
            };
            // DDI 0403E B1.5.6: the interrupted context is still active while its
            // frame is saved, so the derived fault may be the very exception being
            // entered. A task stack overflow reports DACCVIOL and MSTKERR together.
            let target =
                if scs.fault_enabled(primary) && scs.group_priority(scs.priority(primary)) < exec {
                    primary
                } else {
                    3
                };
            scs.latch_fault(status, None, target == 3);
            if exec <= scs.group_priority(scs.priority(target)) {
                return Err(format!(
                    "lockup: stacking fault at PC {:#010x}: {:?}",
                    cpu.pc(),
                    failure.fault
                ));
            }
            let (target, vector) = vector(bus, scs, target)?;
            enter_after_failed_stacking(cpu, &failure, target, vector);
            activate(scs, target);
            trace(scs, bus, 1, target);
            Ok(())
        }
    }
}

/// Validate and complete an exception return or tail chain.
pub fn return_from<C: V7mChip, B: V7mBus<Chip = C>>(
    cpu: &mut CpuState<C::Profile>,
    bus: &mut B,
    scs: &mut Scs<C>,
    instruction_pc: u32,
) -> Result<(), String> {
    let value = cpu.pc();
    if !is_exc_return(value) || cpu.mode() != ExecMode::Handler {
        return Ok(());
    }
    let current = cpu.exception_number;
    if exc_return_integrity::<C::Profile>(value).is_err()
        || !scs.active(current)
        || (value & 8 != 0 && scs.active_count() > 1 && scs.ccr() & 1 == 0)
        || (value & 8 == 0 && scs.active_count() <= 1)
    {
        cpu.set_pc(instruction_pc);
        return fault(cpu, bus, scs, 6, 1 << 18, None);
    }
    scs.set_system_active(current, false);
    if current >= 16 {
        let irq = (current - 16) as usize;
        scs.nvic.set_active(irq, false);
        if scs.nvic.line_level(irq) {
            scs.nvic.set_pending(irq);
        }
    }
    if current != 2 {
        cpu.faultmask = false;
    }
    scs.set_vectactive(0);
    if let Some(next) = choose(cpu, scs) {
        let (next, handler) = vector(bus, scs, next)?;
        let frame_sp = if value & 4 != 0 {
            cpu.sp_process()
        } else {
            cpu.sp_main()
        };
        let return_pc = bus
            .peek(frame_sp.wrapping_add(24), 4)
            .unwrap_or(instruction_pc);
        enter_tail_chained(cpu, next, handler, value, return_pc, true);
        activate(scs, next);
        trace(scs, bus, 2, current);
        trace(scs, bus, 1, next);
        return Ok(());
    }
    let stkalign = scs.stkalign();
    let mut lazy = C::Core::begin_pop(scs);
    let before_pop_lazy = lazy;
    let retained_faultmask = cpu.faultmask;
    let before_pop = cpu.clone();
    let frame_sp = if value & 4 != 0 {
        cpu.sp_process()
    } else {
        cpu.sp_main()
    };
    let execution = Execution::select(bus, scs);
    let result = if execution == Execution::Plain {
        let mut wrapper = CpuView::<_, false>::new(bus, scs, true);
        exception_return(cpu, &mut wrapper, &(), &mut lazy, value, stkalign)
    } else {
        // DDI 0403E B1.5.8 PopStack samples the return context.
        let privileged = value & 8 == 0 || cpu.control() & 1 == 0;
        let negative = negative_priority(cpu, scs);
        let context = AccessContext::fixed(privileged, negative);
        if execution == Execution::Flash {
            let mut wrapper = CpuView::<_, true, _, true>::new(bus, scs, context);
            exception_return(cpu, &mut wrapper, &(), &mut lazy, value, stkalign)
        } else {
            let mut wrapper = CpuView::<_, true, _, false>::new(bus, scs, context);
            exception_return(cpu, &mut wrapper, &(), &mut lazy, value, stkalign)
        }
    };
    C::Core::finish_pop(scs, lazy);
    if current == 2 {
        cpu.faultmask = retained_faultmask;
    }
    match result {
        Ok(true) => {
            let stacked_ipsr = bus
                .cpu_load::<true>(frame_sp.wrapping_add(28), AccessWidth::Word)
                .map_err(|error| format!("stacked xPSR at {frame_sp:#010x}: {error:?}"))?
                & 0x1ff;
            // DDI 0403E B1.5.8 negates the pop and raises INVPC; as for the other
            // INVPC returns, the UsageFault frame carries the returning
            // instruction's PC (Cortex-M4 Devices Generic User Guide, UFSR.INVPC).
            if (value & 8 == 0 && stacked_ipsr == 0) || (value & 8 != 0 && stacked_ipsr != 0) {
                *cpu = before_pop;
                C::Core::finish_pop(scs, before_pop_lazy);
                cpu.set_pc(instruction_pc);
                cpu.set_lr(0xf000_0000 | (value & 0x0fff_ffff));
                scs.set_system_active(current, true);
                if current >= 16 {
                    scs.nvic.set_active((current - 16) as usize, true);
                }
                scs.set_vectactive(current);
                return fault(cpu, bus, scs, 6, 1 << 18, None);
            }
            scs.set_vectactive(cpu.exception_number);
            trace(scs, bus, 2, current);
            trace(scs, bus, 3, cpu.exception_number);
            Ok(())
        }
        Ok(false) => Ok(()),
        Err(error) => {
            let exec = execution_priority(cpu, scs);
            let (primary, status) = if matches!(error, BusError::AccessViolation { .. }) {
                (4, 1 << 3)
            } else {
                (5, 1 << 11)
            };
            let enabled =
                scs.fault_enabled(primary) && scs.group_priority(scs.priority(primary)) < exec;
            scs.latch_fault(status, None, !enabled);
            let target = if enabled { primary } else { 3 };
            if scs.group_priority(scs.priority(target)) >= exec {
                return Err(format!(
                    "lockup: unstacking fault at PC {instruction_pc:#010x}: {error:?}"
                ));
            }
            let (target, handler) = vector(bus, scs, target)?;
            let return_pc = bus
                .peek(frame_sp.wrapping_add(24), 4)
                .unwrap_or(instruction_pc);
            enter_tail_chained(cpu, target, handler, value, return_pc, false);
            activate(scs, target);
            trace(scs, bus, 2, current);
            trace(scs, bus, 1, target);
            Ok(())
        }
    }
}

/// Route a synchronous CPU fault through ARMv7-M escalation.
pub fn fault<C: V7mChip, B: V7mBus<Chip = C>>(
    cpu: &mut CpuState<C::Profile>,
    bus: &mut B,
    scs: &mut Scs<C>,
    primary: u16,
    bits: u32,
    fault_address: Option<u32>,
) -> Result<(), String> {
    let enabled = primary == 11 || scs.fault_enabled(primary);
    let forced =
        !enabled || scs.group_priority(scs.priority(primary)) >= execution_priority(cpu, scs);
    scs.latch_fault(bits, fault_address, forced);
    let target = if forced { 3 } else { primary };
    if scs.group_priority(scs.priority(target)) >= execution_priority(cpu, scs) {
        return Err(format!(
            "lockup: exception {primary} at PC {:#010x}",
            cpu.pc()
        ));
    }
    take(cpu, bus, scs, target)
}

/// Map CPU errors to configurable fault status and vectors.
pub fn classify<P: V7mProfile>(error: &CpuError<P>) -> Option<(u16, u32, Option<u32>)> {
    match error {
        CpuError::FetchError(BusError::Unmapped { address }) if default_map_xn(*address) => {
            Some((4, 1, None))
        }
        _ => classify_after_access_check(error),
    }
}

/// Once fetch permissions have been checked, an unmapped target is an
/// instruction bus fault even if the default map would have forbidden it.
pub fn classify_after_access_check<P: V7mProfile>(
    error: &CpuError<P>,
) -> Option<(u16, u32, Option<u32>)> {
    match error {
        CpuError::LazyFpSave(crate::v7m::execute::LazyFpFault::Bus(
            BusError::AccessViolation { .. },
        )) => Some((4, 1 << 5, None)),
        CpuError::BusError(BusError::AccessViolation { address }) => {
            Some((4, 0x82, Some(*address)))
        }
        CpuError::FetchError(BusError::AccessViolation { .. }) => Some((4, 1, None)),
        CpuError::SvcCall { .. } => Some((11, 0, None)),
        CpuError::UndefinedInstruction { .. } => Some((6, 1 << 16, None)),
        CpuError::InvalidState { .. } => Some((6, 1 << 17, None)),
        CpuError::NoCoprocessor => Some((6, 1 << 19, None)),
        CpuError::DivideByZero => Some((6, 1 << 25, None)),
        CpuError::BusError(BusError::Alignment { .. }) => Some((6, 1 << 24, None)),
        CpuError::BusError(BusError::PrivilegeViolation { address }) => {
            Some((5, 1 << 9, Some(*address)))
        }
        CpuError::BusError(BusError::Unmapped { address }) => Some((5, 1 << 9, Some(*address))),
        CpuError::FetchError(BusError::Unmapped { .. }) => Some((5, 1 << 8, None)),
        _ => None,
    }
}

/// Peripheral, Device and System regions are XN in the ARMv7-M default
/// memory map (DDI 0403E B3.1 Table B3-1), so fetches there are MemManage
/// IACCVIOL whether or not a slave decodes the address.
pub fn default_map_xn(address: u32) -> bool {
    crate::v7m::pmsav7::default_map_xn(address)
}
