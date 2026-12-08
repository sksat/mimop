//! STM32F411 exception arbitration and delivery (DDI 0403E B1.5).
use crate::{bus::Stm32f411Bus, cpu::CpuState, cpu_bus::CpuBus, scs::Scs};
use essiun_core::bus::{BusAccessor, BusError};
use essiun_cortex_m::mainline::{
    CortexM4F,
    exc_return::{exc_return_integrity, is_exc_return},
    exception::{
        enter_after_failed_stacking, enter_tail_chained, exception_return, push_exception_frame,
    },
    execute::CpuError,
    state::ExecMode,
};
use essiun_cortex_m::observe_frame::ObserveState;

/// Compute the current preemption ceiling from active handlers and masks.
pub(crate) fn execution_priority(cpu: &CpuState, scs: &Scs) -> i16 {
    execution_priority_with(cpu, scs, true)
}

fn execution_priority_with(cpu: &CpuState, scs: &Scs, honour_primask: bool) -> i16 {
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
pub(crate) fn choose(cpu: &CpuState, scs: &Scs) -> Option<u16> {
    let execution = execution_priority(cpu, scs);
    scs.pending_exceptions()
        .filter(|&n| scs.group_priority(scs.priority(n)) < execution)
        .min_by_key(|&n| (scs.priority(n), n))
}

/// WFI wake ignores PRIMASK but retains BASEPRI and FAULTMASK (DDI 0403E B1.5.19).
pub(crate) fn choose_for_wake(cpu: &CpuState, scs: &Scs) -> Option<u16> {
    let priority = execution_priority_with(cpu, scs, false);
    scs.pending_exceptions()
        .filter(|&n| scs.group_priority(scs.priority(n)) < priority)
        .min_by_key(|&n| (scs.priority(n), n))
}

fn vector(bus: &mut Stm32f411Bus, scs: &mut Scs, n: u16) -> Result<(u16, u32), String> {
    let address = scs.vtor().wrapping_add(u32::from(n) * 4);
    match bus.read32(&(), address) {
        Ok(v) => Ok((n, v)),
        Err(error) => {
            scs.latch_vecttbl();
            if n == 3 {
                return Err(format!(
                    "lockup: HardFault vector at {address:#010x}: {error:?}"
                ));
            }
            let hf = scs.vtor() + 12;
            bus.read32(&(), hf)
                .map(|v| (3, v))
                .map_err(|e| format!("lockup: HardFault vector at {hf:#010x}: {e:?}"))
        }
    }
}

fn activate(scs: &mut Scs, n: u16) {
    scs.clear_pending(n);
    scs.set_system_active(n, true);
    if n >= 16 {
        scs.nvic.set_active((n - 16) as usize, true);
    }
    scs.set_vectactive(n);
}

/// Enter a pending exception at an instruction boundary.
pub(crate) fn take(
    cpu: &mut CpuState,
    bus: &mut Stm32f411Bus,
    scs: &mut Scs,
    observe: &mut Option<Box<ObserveState>>,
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
    let lazy = scs.fpccr() & (1 << 30) != 0;
    let fp_active = cpu.control() & 4 != 0;
    let mut capture = 0;
    if cpu.mode() == ExecMode::Thread {
        capture |= 1 << 3;
    }
    if cpu.mode() == ExecMode::Thread && cpu.control() & 1 != 0 {
        capture |= 1 << 1;
    }
    if exec > -1 {
        capture |= 1 << 4;
    }
    if scs.fault_enabled(5) && exec > scs.group_priority(scs.priority(5)) {
        capture |= 1 << 6;
    }
    if scs.fault_enabled(4) && exec > scs.group_priority(scs.priority(4)) {
        capture |= 1 << 5;
    }
    let return_pc = cpu.pc();
    let result = {
        let mut wrapper = CpuBus::new(bus, scs, true);
        push_exception_frame(cpu, &mut wrapper, &(), n, handler, lazy)
    };
    match result {
        Ok(fpcar) => {
            if lazy
                && fp_active
                && let Some(address) = fpcar
            {
                scs.record_lazy_fp(address, capture);
            }
            activate(scs, n);
            if let Some(record) = observe.as_deref_mut() {
                record.entry(n, return_pc, cpu.pc());
            }
            Ok(())
        }
        Err(failure) => {
            let target =
                if n != 5 && scs.fault_enabled(5) && scs.group_priority(scs.priority(5)) < exec {
                    5
                } else {
                    3
                };
            scs.latch_fault(1 << 12, None, target == 3);
            if target == n || exec <= scs.group_priority(scs.priority(target)) {
                return Err(format!(
                    "lockup: stacking fault at PC {:#010x}: {:?}",
                    cpu.pc(),
                    failure.fault
                ));
            }
            let (target, vector) = vector(bus, scs, target)?;
            enter_after_failed_stacking(cpu, &failure, target, vector);
            activate(scs, target);
            if let Some(record) = observe.as_deref_mut() {
                record.entry(target, return_pc, cpu.pc());
            }
            Ok(())
        }
    }
}

/// Validate and complete an exception return or tail chain.
pub(crate) fn return_from(
    cpu: &mut CpuState,
    bus: &mut Stm32f411Bus,
    scs: &mut Scs,
    observe: &mut Option<Box<ObserveState>>,
    instruction_pc: u32,
) -> Result<(), String> {
    let value = cpu.pc();
    if !is_exc_return(value) || cpu.mode() != ExecMode::Handler {
        return Ok(());
    }
    let current = cpu.exception_number;
    if exc_return_integrity::<CortexM4F>(value).is_err()
        || !scs.active(current)
        || (value & 8 != 0 && scs.active_count() > 1 && scs.ccr() & 1 == 0)
        || (value & 8 == 0 && scs.active_count() <= 1)
    {
        cpu.set_pc(instruction_pc);
        return fault(cpu, bus, scs, observe, 6, 1 << 18, None);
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
        enter_tail_chained(cpu, next, handler, value);
        // A tail chain leaves the frame stacked; peek its PC only when observed.
        if let Some(record) = observe.as_deref_mut() {
            let frame_sp = if value & 4 != 0 {
                cpu.sp_process()
            } else {
                cpu.sp_main()
            };
            let return_pc = bus
                .peek(frame_sp.wrapping_add(24), 4)
                .unwrap_or(instruction_pc);
            record.return_to(return_pc & !1);
            record.entry(next, return_pc, cpu.pc());
        }
        activate(scs, next);
        return Ok(());
    }
    let mut lazy = LazyFlag(scs.fpccr() & 1 != 0);
    let before_pop_lspact = lazy.0;
    let retained_faultmask = cpu.faultmask;
    let before_pop = cpu.clone();
    let frame_sp = if value & 4 != 0 {
        cpu.sp_process()
    } else {
        cpu.sp_main()
    };
    let result = {
        let mut wrapper = CpuBus::new(bus, scs, true);
        let result = exception_return(cpu, &mut wrapper, &(), &mut lazy, value);
        (result, lazy.0)
    };
    scs.set_lspact_local(result.1);
    if current == 2 {
        cpu.faultmask = retained_faultmask;
    }
    match result.0 {
        Ok(true) => {
            let stacked_ipsr = bus
                .read32(&(), frame_sp.wrapping_add(28))
                .map_err(|error| format!("stacked xPSR at {frame_sp:#010x}: {error:?}"))?
                & 0x1ff;
            // DDI 0403E B1.5.8 negates the pop and raises INVPC; as for the other
            // INVPC returns, the UsageFault frame carries the returning
            // instruction's PC (Cortex-M4 Devices Generic User Guide, UFSR.INVPC).
            if (value & 8 == 0 && stacked_ipsr == 0) || (value & 8 != 0 && stacked_ipsr != 0) {
                *cpu = before_pop;
                scs.set_lspact_local(before_pop_lspact);
                cpu.set_pc(instruction_pc);
                cpu.set_lr(0xf000_0000 | (value & 0x0fff_ffff));
                scs.set_system_active(current, true);
                if current >= 16 {
                    scs.nvic.set_active((current - 16) as usize, true);
                }
                scs.set_vectactive(current);
                return fault(cpu, bus, scs, observe, 6, 1 << 18, None);
            }
            scs.set_vectactive(cpu.exception_number);
            if let Some(record) = observe.as_deref_mut() {
                record.return_to(cpu.pc());
            }
            Ok(())
        }
        Ok(false) => Ok(()),
        Err(error) => {
            let exec = execution_priority(cpu, scs);
            let busfault = scs.fault_enabled(5) && scs.group_priority(scs.priority(5)) < exec;
            scs.latch_fault(1 << 11, None, !busfault);
            let target = if busfault { 5 } else { 3 };
            if scs.group_priority(scs.priority(target)) >= exec {
                return Err(format!(
                    "lockup: unstacking fault at PC {instruction_pc:#010x}: {error:?}"
                ));
            }
            let (target, handler) = vector(bus, scs, target)?;
            enter_tail_chained(cpu, target, handler, value);
            if let Some(record) = observe.as_deref_mut() {
                let return_pc = bus
                    .peek(frame_sp.wrapping_add(24), 4)
                    .unwrap_or(instruction_pc);
                record.entry(target, return_pc, cpu.pc());
            }
            activate(scs, target);
            Ok(())
        }
    }
}

struct LazyFlag(bool);
impl essiun_cortex_m::mainline::exception::LazyFpContext for LazyFlag {
    fn lspact(&self) -> bool {
        self.0
    }
    fn set_lspact(&mut self, value: bool) {
        self.0 = value;
    }
}

/// Route a synchronous CPU fault through ARMv7-M escalation.
pub(crate) fn fault(
    cpu: &mut CpuState,
    bus: &mut Stm32f411Bus,
    scs: &mut Scs,
    observe: &mut Option<Box<ObserveState>>,
    primary: u16,
    bits: u32,
    bfar: Option<u32>,
) -> Result<(), String> {
    let enabled = primary == 11 || scs.fault_enabled(primary);
    let forced =
        !enabled || scs.group_priority(scs.priority(primary)) >= execution_priority(cpu, scs);
    scs.latch_fault(bits, bfar, forced);
    let target = if forced { 3 } else { primary };
    if scs.group_priority(scs.priority(target)) >= execution_priority(cpu, scs) {
        return Err(format!(
            "lockup: exception {primary} at PC {:#010x}",
            cpu.pc()
        ));
    }
    take(cpu, bus, scs, observe, target)
}

/// Map CPU errors to configurable fault status and vectors.
pub(crate) fn classify(error: &CpuError<CortexM4F>) -> Option<(u16, u32, Option<u32>)> {
    match error {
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
        CpuError::FetchError(
            BusError::Unmapped { address } | BusError::AccessViolation { address },
        ) if default_map_xn(*address) => Some((4, 1, None)),
        CpuError::FetchError(BusError::Unmapped { .. }) => Some((5, 1 << 8, None)),
        _ => None,
    }
}

/// Peripheral, Device and System regions are XN in the ARMv7-M default
/// memory map (DDI 0403E B3.1 Table B3-1), so fetches there are MemManage
/// IACCVIOL whether or not a slave decodes the address.
pub(crate) fn default_map_xn(address: u32) -> bool {
    (0x4000_0000..=0x5fff_ffff).contains(&address) || address >= 0xa000_0000
}
