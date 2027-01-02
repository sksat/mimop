//! Exception entry and return of a core with the Security Extension.
//!
//! These functions follow the pseudocode of the Armv8-M Architecture
//! Reference Manual (DDI0553, chapter E2.1) and carry its names, so that the
//! two can be compared. An exception belongs to a security state, its frame
//! goes to the stack of the interrupted state, and a fault on the way is a
//! derived exception. Priorities use the 8-bit scale of the manual, because
//! AIRCR.PRIS halves them.
//!
//! Where the architecture leaves a choice, mimop tail-chains, drops the lower
//! ranking of two faults found while stacking, and writes nothing of a frame
//! that violates the stack limit.

use super::*;
use crate::mpu::{Access, Mpu};
use crate::scs::NON_SECURE_EXCEPTION;
use crate::security::Attribute;
use mimop_cortex_m::v7m::execute::{CONTROL_FPCA, CONTROL_SFPA};
use mimop_cortex_m::v7m::security::SecureFaultCause;

/// Priority of Thread mode with no active exception (HighestPri).
const LOWEST: i16 = 256;
/// RestrictedNSPri: where AIRCR.PRIS moves the Non-secure priorities.
const RESTRICTED: i16 = 0x80;
const CONTROL_SPSEL: u8 = 2;
const XPSR_SPREALIGN: u32 = 1 << 9;
const XPSR_SFPA: u32 = 1 << 20;
const INTEGRITY_SIGNATURE: u32 = 0xFEFA_125A;

/// Fields of EXC_RETURN.
mod exc_return {
    pub const ES: u32 = 1 << 0;
    pub const SPSEL: u32 = 1 << 2;
    pub const MODE: u32 = 1 << 3;
    pub const FTYPE: u32 = 1 << 4;
    pub const DCRS: u32 = 1 << 5;
    pub const S: u32 = 1 << 6;
    /// Bits `[23:7]` are one and bit 1 is zero.
    pub const FIXED: u32 = 0x00FF_FF82;
    pub const FIXED_VALUE: u32 = 0x00FF_FF80;
}

/// An exception of one security state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Banked {
    pub exception: Exception,
    pub secure: bool,
}

impl Banked {
    pub(super) const fn new(exception: Exception, secure: bool) -> Self {
        Self { exception, secure }
    }

    fn from_active(entry: u16) -> Option<Self> {
        Some(Self {
            exception: Exception::from_number(entry & !NON_SECURE_EXCEPTION)?,
            secure: entry & NON_SECURE_EXCEPTION == 0,
        })
    }
}

/// A fault found during exception entry or return (ExcInfo).
#[derive(Debug, Clone)]
struct Fault {
    /// The exception to take, after any escalation.
    target: Banked,
    origin: Exception,
    cause: FaultCause,
    lockup: bool,
    /// The original exception cannot start (a failed vector fetch).
    terminal: bool,
    /// Found in ExceptionTaken, where the frame is already on the stack.
    in_taken: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ignore {
    Nothing,
    Stacking,
    All,
}

/// Who makes an access, for the checks of SAU, IDAU and MPU.
#[derive(Debug, Clone, Copy)]
struct Requester {
    secure: bool,
    privileged: bool,
    negative: bool,
}

/// What the bus fabric learns about the origin of an access (§10.6.2).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Origin {
    pub non_secure: bool,
    pub privileged: bool,
}

/// What an exception return did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Return {
    /// Back in the interrupted code; true when SCR.SLEEPONEXIT applies.
    Unstacked { sleep: bool },
    /// Another exception, or a fault of the return itself, was taken.
    Chained,
}

/// Whether the FP instruction that needed the registers can go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preserve {
    Done,
    /// A fault of the save comes first. The instruction runs again after it.
    Terminated,
}

// --- Priorities ------------------------------------------------------------

/// ExceptionTargetsSecure: the state an exception raised by `secure` code
/// belongs to.
fn targets_secure(scs: &Scs, nvic: &Nvic, exception: Exception, secure: bool) -> bool {
    match exception {
        Exception::Nmi | Exception::BusFault => !scs.bus_faults_are_non_secure(),
        Exception::HardFault => secure || !scs.bus_faults_are_non_secure(),
        Exception::SecureFault => true,
        Exception::DebugMonitor => false,
        Exception::Irq(n) => !nvic.targets_non_secure(n),
        _ => secure,
    }
}

/// ExceptionPriority.
pub(super) fn priority(scs: &Scs, nvic: &Nvic, e: Banked, group: bool) -> i16 {
    let byte = match e.exception {
        Exception::Nmi => return -2,
        Exception::HardFault if e.secure && scs.bus_faults_are_non_secure() => return -3,
        Exception::HardFault => return -1,
        Exception::SecureFault => scs.secure_fault_priority(),
        Exception::BusFault | Exception::DebugMonitor => {
            scs.system_handler_priority(e.exception.number()) << 4
        }
        Exception::Irq(n) => nvic.irq_priority(n) << 4,
        other => scs.bank(!e.secure).system_handler_priority(other.number()) << 4,
    };
    configurable_priority(scs, byte, e.secure, group)
}

fn configurable_priority(scs: &Scs, byte: u8, secure: bool, group: bool) -> i16 {
    let byte = if group {
        let bank = scs.bank(!secure);
        (bank.group_priority(i16::from(byte >> 4)) as u8) << 4
    } else {
        byte
    };
    if !secure && scs.prioritises_secure() {
        i16::from(byte >> 1) + RESTRICTED
    } else {
        i16::from(byte)
    }
}

/// RawExecutionPriority: the active exceptions alone.
fn raw_execution_priority(scs: &Scs, nvic: &Nvic) -> i16 {
    scs.active_stack()
        .iter()
        .filter_map(|&entry| Banked::from_active(entry))
        .map(|e| priority(scs, nvic, e, true))
        .min()
        .unwrap_or(LOWEST)
}

/// The masks of both states: Secure, then Non-secure.
pub(crate) fn masks_of(state: &CpuState) -> [IrqMask; 2] {
    [false, true].map(|non_secure| {
        let bank = state.security_bank(non_secure);
        IrqMask {
            primask: bank.primask,
            basepri: bank.basepri,
            faultmask: bank.faultmask,
        }
    })
}

/// The boost of PRIMASK, BASEPRI and FAULTMASK in ExecutionPriority.
fn boosted_priority(scs: &Scs, [secure, non_secure]: [IrqMask; 2]) -> i16 {
    let restricted = scs.prioritises_secure();
    let hard_faults_are_split = scs.bus_faults_are_non_secure();
    let mut level = LOWEST;
    if non_secure.basepri != 0 {
        level = configurable_priority(scs, non_secure.basepri, false, true);
    }
    if secure.basepri != 0 {
        level = level.min(configurable_priority(scs, secure.basepri, true, true));
    }
    let ns_masked = if restricted { RESTRICTED } else { 0 };
    if non_secure.primask {
        level = level.min(ns_masked);
    }
    if secure.primask {
        level = 0;
    }
    if non_secure.faultmask {
        level = if hard_faults_are_split {
            -1
        } else {
            level.min(ns_masked)
        };
    }
    if secure.faultmask {
        level = if hard_faults_are_split { -3 } else { -1 };
    }
    level
}

/// ExecutionPriority.
pub(crate) fn execution_priority(state: &CpuState, scs: &Scs, nvic: &Nvic) -> i16 {
    boosted_priority(scs, masks_of(state)).min(raw_execution_priority(scs, nvic))
}

/// IsReqExcPriNeg: what the MPU and CCR.STKOFHFNMIGN of one state look at.
pub(crate) fn requested_priority_is_negative(
    state: &CpuState,
    scs: &Scs,
    non_secure: bool,
) -> bool {
    state.security_bank(non_secure).faultmask
        || scs.is_active_for(Exception::Nmi.number(), non_secure)
        || scs.is_active_for(Exception::HardFault.number(), non_secure)
}

// --- Pending exceptions ----------------------------------------------------

/// The pending and enabled exceptions of both states.
fn for_each_pending(scs: &Scs, nvic: &Nvic, mut visit: impl FnMut(Banked)) {
    let split = scs.bus_faults_are_non_secure();
    if scs.nmi_pending() {
        visit(Banked::new(Exception::Nmi, !split));
    }
    if scs.shcsr_bit(shcsr::BUSFAULTPENDED) && scs.shcsr_bit(shcsr::BUSFAULTENA) {
        visit(Banked::new(Exception::BusFault, !split));
    }
    if scs.secure_fault_bit(shcsr::SECUREFAULTPENDED) && scs.secure_fault_bit(shcsr::SECUREFAULTENA)
    {
        visit(Banked::new(Exception::SecureFault, true));
    }
    for secure in [true, false] {
        let bank = scs.bank(!secure);
        if scs.hard_fault_pending(!secure) && (secure || split) {
            visit(Banked::new(Exception::HardFault, secure));
        }
        for exception in [
            Exception::MemManage,
            Exception::UsageFault,
            Exception::SvCall,
        ] {
            let (pended, enable) = shcsr_pend_bits(exception).expect("has SHCSR bits");
            if bank.shcsr_bit(pended) && enable.is_none_or(|e| bank.shcsr_bit(e)) {
                visit(Banked::new(exception, secure));
            }
        }
        if bank.pendsv_set() {
            visit(Banked::new(Exception::PendSv, secure));
        }
        if bank.pendst_set() {
            visit(Banked::new(Exception::SysTick, secure));
        }
    }
    nvic.for_each_pending_enabled(|irq| {
        visit(Banked::new(
            Exception::Irq(irq),
            !nvic.targets_non_secure(irq),
        ));
    });
}

/// The order of ComparePriorities.
fn rank(scs: &Scs, nvic: &Nvic, e: Banked) -> (i16, u16, bool) {
    (
        priority(scs, nvic, e, false),
        e.exception.number(),
        !e.secure,
    )
}

/// PendingExceptionDetails: the exception to take at execution priority
/// `limit`, of those that `wanted` admits.
fn highest_below(
    scs: &Scs,
    nvic: &Nvic,
    limit: i16,
    wanted: impl Fn(Banked) -> bool,
) -> Option<Banked> {
    let mut best: Option<Banked> = None;
    for_each_pending(scs, nvic, |e| {
        if wanted(e)
            && priority(scs, nvic, e, true) < limit
            && !matches!(e.exception, Exception::Irq(n) if nvic.is_active(n))
            && best.is_none_or(|b| rank(scs, nvic, e) < rank(scs, nvic, b))
        {
            best = Some(e);
        }
    });
    best
}

pub(crate) fn highest_pending(state: &CpuState, scs: &Scs, nvic: &Nvic) -> Option<Banked> {
    highest_below(scs, nvic, execution_priority(state, scs, nvic), |_| true)
}

/// See [`super::has_wfi_wake_event`]: PRIMASK of either state is ignored.
pub(crate) fn has_wfi_wake_event(state: &CpuState, scs: &Scs, nvic: &Nvic) -> bool {
    let masks = masks_of(state).map(|mask| IrqMask {
        primask: false,
        ..mask
    });
    let limit = boosted_priority(scs, masks).min(raw_execution_priority(scs, nvic));
    highest_below(scs, nvic, limit, |e| {
        matches!(
            e.exception,
            Exception::Nmi | Exception::PendSv | Exception::SysTick | Exception::Irq(_)
        )
    })
    .is_some()
}

/// See [`super::icsr_status`]. VECTPENDING shows both states to both.
pub(crate) fn icsr_status(scs: &Scs, nvic: &Nvic, masks: [IrqMask; 2]) -> u32 {
    let masks = masks.map(|mask| IrqMask {
        primask: false,
        ..mask
    });
    let limit = boosted_priority(scs, masks);
    let mut best: Option<Banked> = None;
    for_each_pending(scs, nvic, |e| {
        if priority(scs, nvic, e, true) < limit
            && best.is_none_or(|b| rank(scs, nvic, e) < rank(scs, nvic, b))
        {
            best = Some(e);
        }
    });
    let pending = best.map_or(0, |e| u32::from(e.exception.number()) << 12);
    let isr = if nvic.any_pending() {
        icsr::ISRPENDING
    } else {
        0
    };
    pending | isr
}

// --- Entry and return ------------------------------------------------------

/// One core during an exception entry or return. `bus` checks neither
/// security nor MPU: [`Self::check`] does, for the state that owns the
/// accessed stack or vector table.
pub(crate) struct SecureCore<'a, B> {
    pub core: u32,
    pub state: &'a mut CpuState,
    pub scs: &'a mut Scs,
    pub nvic: &'a mut Nvic,
    pub mpu: &'a mut Mpu,
    pub bus: &'a mut B,
    /// Report the first fault as a [`Lockup`] instead of delivering it
    /// (`FaultPolicy::HaltBeforeDelivery`).
    pub halt_on_fault: bool,
    /// A fault that must stop the emulator.
    pub stop: Option<Lockup>,
}

impl<B: BusAccessor<Origin>> SecureCore<'_, B> {
    fn is_secure(&self) -> bool {
        !self.state.is_non_secure()
    }

    /// Change CurrentState, and with it the banked registers and the MPU.
    fn set_secure(&mut self, secure: bool) {
        self.state.set_non_secure(!secure);
        self.scs
            .follow_security_state(self.state.security_context(), self.mpu);
    }

    fn lockup(&self, cause: FaultCause) -> Lockup {
        Lockup {
            core: self.core,
            active_exception: self.state.exception_number,
            cause,
            pc: self.state.pc(),
        }
    }

    fn finish<T>(&mut self, result: T) -> Result<T, Lockup> {
        self.scs
            .follow_security_state(self.state.security_context(), self.mpu);
        match self.stop.take() {
            Some(lockup) => Err(lockup),
            None => Ok(result),
        }
    }

    // CreateException, with the syndrome that the caller of the pseudocode
    // sets before it. `secure` is the state that caused the fault; `force`
    // makes it the target as well.
    fn raise(&mut self, cause: FaultCause, secure: bool, force: bool) -> Fault {
        let origin = cause.primary_exception();
        let mut target = Banked::new(
            origin,
            if force {
                secure
            } else {
                targets_secure(self.scs, self.nvic, origin, secure)
            },
        );
        if self.halt_on_fault {
            self.stop.get_or_insert(self.lockup(cause.clone()));
        }
        if self.stop.is_none() {
            self.latch_syndrome(&cause, target.secure);
        }
        let exec = execution_priority(self.state, self.scs, self.nvic);
        let escalates = |this: &Self, e: Banked| {
            priority(this.scs, this.nvic, e, true) >= exec || !this.can_pend(e)
        };
        let mut escalate = escalates(self, target);
        if escalate && target.exception != Exception::HardFault {
            target = Banked::new(
                Exception::HardFault,
                targets_secure(self.scs, self.nvic, Exception::HardFault, target.secure),
            );
            escalate = escalates(self, target);
        }
        Fault {
            target,
            origin,
            cause,
            lockup: escalate,
            terminal: false,
            in_taken: false,
        }
    }

    fn can_pend(&self, e: Banked) -> bool {
        match e.exception {
            Exception::SecureFault => self.scs.secure_fault_bit(shcsr::SECUREFAULTENA),
            Exception::BusFault => self.scs.shcsr_bit(shcsr::BUSFAULTENA),
            other => handler_enabled(self.scs.bank(!e.secure), other),
        }
    }

    fn latch_syndrome(&mut self, cause: &FaultCause, secure: bool) {
        match *cause {
            FaultCause::Secure(cause) => return self.scs.latch_secure_fault(cause),
            FaultCause::VectorRead { .. } => return self.scs.latch_hfsr(hfsr::VECTTBL),
            FaultCause::PreciseBus { address } => self.scs.latch_bfar(address),
            FaultCause::DAccViol { address } => self.scs.bank_mut(!secure).latch_mmfar(address),
            _ => {}
        }
        let bits = cause.cfsr_bits();
        self.scs.latch_cfsr(bits & cfsr::BFSR);
        self.scs.bank_mut(!secure).latch_cfsr(bits & !cfsr::BFSR);
    }

    /// SetPending.
    pub(super) fn set_pending(&mut self, e: Banked, value: bool) {
        match e.exception {
            Exception::Irq(n) if value => self.nvic.set_pending(n),
            Exception::Irq(n) => self.nvic.clear_pending(n),
            Exception::Nmi => self.scs.set_nmi_pending(value),
            Exception::HardFault => self.scs.set_hard_fault_pending(!e.secure, value),
            Exception::SecureFault => self.scs.set_secure_fault_pending(value),
            Exception::PendSv => self.scs.set_pendsv_for(!e.secure, value),
            Exception::SysTick => self.scs.set_pendst_for(!e.secure, value),
            Exception::BusFault => self.scs.set_shcsr_bit(shcsr::BUSFAULTPENDED, value),
            other => {
                if let Some((pended, _)) = shcsr_pend_bits(other) {
                    self.scs.bank_mut(!e.secure).set_shcsr_bit(pended, value);
                }
            }
        }
    }

    /// Pend the exception a fault turned into (HandleException).
    fn pend_fault(&mut self, fault: &Fault) {
        if fault.target.exception == Exception::HardFault && fault.origin != Exception::HardFault {
            self.scs.latch_hfsr(hfsr::FORCED);
        }
        self.set_pending(fault.target, true);
    }

    /// Deliver a fault of the instruction at PC, or an SVC.
    pub fn deliver_sync_fault(&mut self, cause: FaultCause) -> Result<(), Lockup> {
        let (secure, force) = match cause {
            FaultCause::NoCp => (self.coprocessor_fault_is_secure(), true),
            FaultCause::NonSecureStackOverflow { .. } => (false, true),
            _ => (self.is_secure(), false),
        };
        let fault = self.raise(cause, secure, force);
        if fault.lockup {
            return Err(self.lockup(fault.cause));
        }
        self.pend_fault(&fault);
        self.take_pending().map(|_| ())
    }

    /// The state a NOCP fault of the instruction at PC targets: Secure when
    /// NSACR denied an access that CPACR_NS grants.
    fn coprocessor_fault_is_secure(&mut self) -> bool {
        if self.is_secure() {
            return true;
        }
        let pc = self.state.pc();
        let origin = Origin {
            non_secure: true,
            privileged: is_privileged(self.state),
        };
        let Ok(half) = self.bus.read16(&origin, pc.wrapping_add(2)) else {
            return false;
        };
        let number = match (half >> 8 & 0xF) as u8 {
            11 => 10,
            number => number,
        };
        self.cp_enabled(number, is_privileged(self.state), false)
            .is_err_and(|secure| secure)
    }

    /// Take the highest pending exception if it can preempt. Returns whether
    /// one was taken.
    pub fn take_pending(&mut self) -> Result<bool, Lockup> {
        let Some(target) = highest_pending(self.state, self.scs, self.nvic) else {
            return Ok(false);
        };
        let return_pc = self.state.pc();
        // ExceptionEntry.
        let (fault, exc_return) = self.push_stack(target);
        let (fault, exc_return) = match fault {
            Some(fault) => (Some(fault), exc_return),
            None => self.exception_taken(target, false, Ignore::Nothing, exc_return, return_pc),
        };
        if let Some(fault) = fault {
            self.derived_late_arrival(fault, target, exc_return, return_pc)?;
        }
        self.finish(true)
    }

    fn derived_late_arrival(
        &mut self,
        derived: Fault,
        original: Banked,
        exc_return: u32,
        return_pc: u32,
    ) -> Result<(), Lockup> {
        self.finish(())?;
        let derived_first =
            rank(self.scs, self.nvic, derived.target) < rank(self.scs, self.nvic, original);
        if !derived_first && (derived.terminal || derived.lockup) {
            self.exception_taken(
                original,
                derived.in_taken,
                Ignore::All,
                exc_return,
                return_pc,
            );
            return Err(self.lockup(derived.cause));
        }
        let target = if derived_first {
            derived.target
        } else {
            original
        };
        self.pend_fault(&derived);
        let (fault, exc_return) = self.exception_taken(
            target,
            derived.in_taken,
            Ignore::Stacking,
            exc_return,
            return_pc,
        );
        match fault {
            Some(fault) => self.derived_late_arrival(fault, target, exc_return, return_pc),
            None => self.finish(()),
        }
    }

    /// PushStack, for the entry to `target`.
    fn push_stack(&mut self, target: Banked) -> (Option<Fault>, u32) {
        let exception = target.exception.number();
        let secure = self.is_secure();
        let mode = self.state.mode();
        let control = self.state.control();
        let fp = control & CONTROL_FPCA != 0;
        let callee = fp && secure && self.scs.fpccr() & fpccr::TS != 0;
        let fp_allowed = secure || self.scs.nsacr_grants(10);
        let mut size = 0x20;
        if fp && fp_allowed {
            size += if callee { 0x88 } else { 0x48 };
        }
        let sp = self.state.sp() & !3;
        let frame = sp.wrapping_sub(size) & !4;
        let on_main = self.state.sp_is_main();
        let mut xpsr = self.state.xpsr() & !(XPSR_SPREALIGN | XPSR_SFPA);
        if sp & 4 != 0 {
            xpsr |= XPSR_SPREALIGN;
        }
        if secure && control & CONTROL_SFPA != 0 {
            xpsr |= XPSR_SFPA;
        }
        let words = [
            self.state.r[0],
            self.state.r[1],
            self.state.r[2],
            self.state.r[3],
            self.state.read_reg(12),
            self.state.lr(),
            self.state.pc(),
            xpsr,
        ];
        let who = self.requester(secure, mode);
        let overflows = self.violates_limit(secure, on_main, frame);
        let mut fault = if overflows {
            None
        } else {
            self.store(frame, &words, who, Self::stacking_cause(exception))
                .err()
        };
        if self.stop.is_some() {
            return (fault, 0);
        }
        if fp {
            let owner_secure = self.scs.fpccr() & fpccr::S != 0;
            let fp_fault = if self.scs.bank(!owner_secure).fpccr() & fpccr::LSPACT != 0 {
                Some(self.raise(FaultCause::Secure(SecureFaultCause::LazyState), true, false))
            } else if !fp_allowed {
                Some(self.raise(FaultCause::NoCp, true, true))
            } else if self.scs.fpccr() & fpccr::LSPEN == 0 {
                if fault.is_none() {
                    fault = self.push_fp(target, frame.wrapping_add(0x20), callee, overflows, who);
                }
                None
            } else {
                self.update_fpccr(frame.wrapping_add(0x20), true);
                None
            };
            fault = self.merge(fault, fp_fault);
        }
        let limit_fault = self.move_sp_for_entry(target, secure, on_main, frame);
        fault = self.merge(fault, limit_fault);

        let mut exc_return = 0xFFFF_FFF8;
        if mode == ExecMode::Handler {
            exc_return &= !exc_return::MODE;
        }
        if fp {
            exc_return &= !exc_return::FTYPE;
        }
        if !secure {
            exc_return &= !exc_return::S;
        }
        (fault, exc_return)
    }

    /// Store the floating-point part of a frame at once (FPCCR.LSPEN clear).
    fn push_fp(
        &mut self,
        target: Banked,
        area: u32,
        callee: bool,
        overflows: bool,
        who: Requester,
    ) -> Option<Fault> {
        if let Err(secure) = self.cp_enabled(10, who.privileged, who.secure) {
            return Some(self.raise(FaultCause::NoCp, secure, true));
        }
        let words = self.fp_words();
        let words = if callee { &words[..] } else { &words[..18] };
        let fault = if overflows {
            None
        } else {
            let cause = Self::stacking_cause(target.exception.number());
            self.store(area, words, who, cause).err()
        };
        if callee {
            self.state.s.fill(0);
            self.state.fpscr = 0;
        }
        fault
    }

    /// S0-S15, FPSCR, a reserved word and S16-S31, as in a stack frame.
    fn fp_words(&self) -> [u32; 34] {
        let mut words = [0; 34];
        words[..16].copy_from_slice(&self.state.s[..16]);
        words[16] = self.state.fpscr;
        words[18..].copy_from_slice(&self.state.s[16..]);
        words
    }

    /// PushCalleeStack.
    fn push_callee_stack(
        &mut self,
        target: Banked,
        tail_chain: bool,
        exc_return: u32,
    ) -> Option<Fault> {
        let (mode, on_main) = if !tail_chain {
            (self.state.mode(), self.state.sp_is_main())
        } else if exc_return & exc_return::MODE == 0 {
            (ExecMode::Handler, true)
        } else {
            (ExecMode::Thread, exc_return & exc_return::SPSEL == 0)
        };
        let bank = self.state.security_bank(false);
        let sp = if on_main {
            bank.sp_main
        } else {
            bank.sp_process
        };
        let frame = (sp & !3).wrapping_sub(0x28);
        let mut words = [0; 10];
        words[0] = INTEGRITY_SIGNATURE | u32::from(exc_return & exc_return::FTYPE != 0);
        for (i, word) in words[2..].iter_mut().enumerate() {
            *word = self.state.read_reg(4 + i as u8);
        }
        let fault = if self.violates_limit(true, on_main, frame) {
            None
        } else {
            let who = self.requester(true, mode);
            let cause = Self::stacking_cause(target.exception.number());
            self.store(frame, &words, who, cause).err()
        };
        let limit_fault = self.move_sp_for_entry(target, true, on_main, frame);
        self.merge(fault, limit_fault)
    }

    /// ExceptionTaken.
    fn exception_taken(
        &mut self,
        target: Banked,
        tail_chain: bool,
        ignore: Ignore,
        mut exc_return: u32,
        return_pc: u32,
    ) -> (Option<Fault>, u32) {
        use exc_return::{DCRS, ES, S, SPSEL};
        let mut fault = None;
        let from_secure = exc_return & S != 0;
        if from_secure {
            let after_non_secure = tail_chain && exc_return & ES == 0;
            if target.secure {
                if after_non_secure {
                    exc_return &= !DCRS;
                }
            } else {
                if exc_return & DCRS != 0 && !after_non_secure {
                    fault = self.push_callee_stack(target, tail_chain, exc_return);
                }
                exc_return |= DCRS;
            }
        }
        exc_return &= !(ES | SPSEL);
        if self.state.security_bank(!target.secure).control & CONTROL_SPSEL != 0 {
            exc_return |= SPSEL;
        }
        if target.secure {
            exc_return |= ES;
        }
        self.state.set_lr(exc_return);
        if !target.secure {
            // Nothing of the interrupted code may reach a Non-secure handler.
            for register in 0..4 {
                self.state.write_reg(register, 0);
            }
            self.state.write_reg(12, 0);
            let xpsr = self.state.xpsr();
            self.state.restore_xpsr(xpsr & !0xF80F_0000);
            if from_secure {
                for register in 4..12 {
                    self.state.write_reg(register, 0);
                }
            }
        }
        if fault.is_none() || ignore != Ignore::Nothing {
            match self.read_vector(target) {
                Ok(vector) => {
                    fault = None;
                    self.activate(target, vector, return_pc);
                }
                Err(vector_fault) => {
                    fault = Some(vector_fault);
                    if ignore == Ignore::All {
                        self.activate(target, self.state.pc() | 1, return_pc);
                    }
                }
            }
        }
        if let Some(fault) = &mut fault {
            fault.in_taken = true;
        }
        (fault, exc_return)
    }

    fn read_vector(&mut self, target: Banked) -> Result<u32, Fault> {
        let bank = self.scs.bank(!target.secure);
        let address = vector_address(bank, target.exception.number());
        let cause = |error| FaultCause::VectorRead {
            exception: target.exception.number(),
            address,
            error,
        };
        let who = Requester {
            secure: target.secure,
            privileged: true,
            negative: false,
        };
        // The vector is read through the default memory map, without MPU.
        let mut fault = match self.attribution_check(address, who) {
            Err(error) => self.raise(cause(error), true, true),
            Ok(()) => match self.bus.read32(&self.origin(address, who), address) {
                Ok(vector) => return Ok(vector),
                Err(error) => self.raise(cause(error), target.secure, false),
            },
        };
        fault.terminal = true;
        Err(fault)
    }

    /// ActivateException, and the jump to the handler.
    fn activate(&mut self, target: Banked, vector: u32, return_pc: u32) {
        let number = target.exception.number();
        self.state.clear_control_bits(CONTROL_FPCA | CONTROL_SFPA);
        self.set_secure(target.secure);
        self.state.local_monitor = None;
        self.state.it_state = 0;
        self.state.set_mode(ExecMode::Handler);
        self.state.clear_control_bits(CONTROL_SPSEL);
        self.state.exception_number = number;
        self.set_pending(target, false);
        self.scs.push_active(
            number
                | if target.secure {
                    0
                } else {
                    NON_SECURE_EXCEPTION
                },
        );
        if let Exception::Irq(n) = target.exception {
            self.nvic.set_active(n);
        }
        self.state.set_pc(vector & !1);
        self.state.epsr_t = vector & 1 != 0;
        if let Some(observe) = self.state.observe.as_deref_mut() {
            observe.entry(number, return_pc, vector & !1);
        }
    }

    /// ExceptionReturn, and the handling of its faults in
    /// HandleExceptionTransitions.
    pub fn exception_return(&mut self, exc_return: u32) -> Result<Return, Lockup> {
        match self.try_return(exc_return) {
            Ok(outcome) => self.finish(outcome),
            Err((fault, exc_return)) => {
                self.finish(())?;
                if fault.lockup {
                    return Err(self.lockup(fault.cause));
                }
                self.pend_fault(&fault);
                self.chain(exc_return)?;
                Ok(Return::Chained)
            }
        }
    }

    /// FunctionReturn: PC holds FNC_RETURN. A fault belongs to the
    /// instruction at `return_pc`, which wrote it.
    pub fn function_return(&mut self, return_pc: u32) -> Result<(), Lockup> {
        let value = self.state.pc();
        let who = self.requester(true, self.state.mode());
        let mut frame = [0; 2];
        let loaded = self.load(
            self.state.function_return_frame(),
            &mut frame,
            who,
            |error| Self::unstacking_cause(value, error),
        );
        let fault = match loaded {
            Err(fault) => fault,
            Ok(()) if self.state.return_from_function(frame) => return self.finish(()),
            Ok(()) => self.raise(FaultCause::InvalidReturn, true, true),
        };
        self.finish(())?;
        if fault.lockup {
            return Err(self.lockup(fault.cause));
        }
        self.state.set_pc(return_pc);
        self.pend_fault(&fault);
        self.take_pending().map(|_| ())
    }

    /// TailChain to the highest pending exception, if it can preempt.
    fn chain(&mut self, exc_return: u32) -> Result<bool, Lockup> {
        let Some(target) = highest_pending(self.state, self.scs, self.nvic) else {
            return Ok(false);
        };
        let return_pc = self.stacked_pc(exc_return);
        if let Some(observe) = self.state.observe.as_deref_mut() {
            observe.return_to(return_pc);
        }
        let (fault, exc_return) =
            self.exception_taken(target, true, Ignore::Nothing, exc_return, return_pc);
        if let Some(fault) = fault {
            self.derived_late_arrival(fault, target, exc_return, return_pc)?;
        }
        self.finish(true)
    }

    /// The PC in the frame that `exc_return` describes, for the observer.
    fn stacked_pc(&mut self, exc_return: u32) -> u32 {
        if self.state.observe.is_none() {
            return self.state.pc();
        }
        let (frame, callee) = self.frame_of(exc_return);
        let offset = if callee { 0x28 + 24 } else { 24 };
        let address = frame.wrapping_add(offset);
        let who = Requester {
            secure: self.is_secure(),
            privileged: true,
            negative: false,
        };
        self.bus
            .read32(&self.origin(address, who), address)
            .unwrap_or(self.state.pc())
    }

    /// The stack pointer a return to `exc_return` uses, and whether the frame
    /// there begins with the callee registers.
    fn frame_of(&self, exc_return: u32) -> (u32, bool) {
        use exc_return::{DCRS, ES, MODE, S};
        let secure = exc_return & S != 0;
        let mode = if exc_return & MODE != 0 {
            ExecMode::Thread
        } else {
            ExecMode::Handler
        };
        let frame = self.state.security_bank(!secure).sp(mode) & !3;
        (frame, secure && exc_return & (ES | DCRS) != ES | DCRS)
    }

    fn try_return(&mut self, mut exc_return: u32) -> Result<Return, (Fault, u32)> {
        use exc_return::{ES, FTYPE, MODE, S, SPSEL};
        let number = self.state.exception_number;
        let validated = self.validate_return(&mut exc_return, number);
        let returning_secure = exc_return & ES != 0;
        self.state.update_security_bank(!returning_secure, |bank| {
            bank.control &= !CONTROL_SPSEL;
            if exc_return & SPSEL != 0 {
                bank.control |= CONTROL_SPSEL;
            }
        });
        self.deactivate(number, returning_secure);
        if let Err((cause, secure)) = validated {
            return Err((self.raise(cause, secure, false), exc_return));
        }
        if self.scs.fpccr() & fpccr::CLRONRET != 0 && self.state.control() & CONTROL_FPCA != 0 {
            if self.scs.fpccr() & fpccr::LSPACT != 0 {
                let cause = FaultCause::Secure(SecureFaultCause::LazyState);
                return Err((self.raise(cause, true, false), exc_return));
            }
            self.state.s[..16].fill(0);
            self.state.fpscr = 0;
        }
        match self.chain(exc_return) {
            Ok(false) => {}
            Ok(true) => return Ok(Return::Chained),
            Err(lockup) => {
                self.stop = Some(lockup);
                return Ok(Return::Chained);
            }
        }
        self.set_secure(exc_return & S != 0);
        let fp = exc_return & FTYPE == 0;
        self.pop_stack(exc_return, fp)
            .map_err(|fault| (fault, exc_return))?;
        self.state.local_monitor = None;
        if let Some(observe) = self.state.observe.as_deref_mut() {
            observe.return_to(self.state.reg.pc());
        }
        Ok(Return::Unstacked {
            sleep: exc_return & MODE != 0
                && self.scs.active_stack().is_empty()
                && self.scs.sleeps_on_exit(),
        })
    }

    /// ValidateExceptionReturn. The error is the cause and the state that
    /// raised it.
    fn validate_return(&self, exc_return: &mut u32, number: u16) -> Result<(), (FaultCause, bool)> {
        use exc_return::{DCRS, ES, FIXED, FIXED_VALUE};
        let secure = self.is_secure();
        let wrong_state = !secure && *exc_return & ES != 0;
        if wrong_state {
            *exc_return &= !ES;
        }
        let was_secure = *exc_return & ES != 0;
        if wrong_state || !was_secure && *exc_return & DCRS == 0 {
            return Err((FaultCause::Secure(SecureFaultCause::InvalidReturn), secure));
        }
        if *exc_return & FIXED != FIXED_VALUE || !self.scs.is_active_for(number, !was_secure) {
            return Err((FaultCause::InvalidReturn, secure));
        }
        Ok(())
    }

    /// DeActivate.
    fn deactivate(&mut self, number: u16, secure: bool) {
        let split = self.scs.bus_faults_are_non_secure();
        let (number, secure) = match raw_execution_priority(self.scs, self.nvic) {
            -1 => (Exception::HardFault.number(), !split),
            -2 => (Exception::Nmi.number(), !split),
            -3 => (Exception::HardFault.number(), true),
            _ => {
                self.state
                    .update_security_bank(!secure, |bank| bank.faultmask = false);
                (number, secure)
            }
        };
        self.scs.deactivate(number, !secure);
        if let Some(Exception::Irq(n)) = Exception::from_number(number) {
            self.nvic.clear_active(n);
        }
    }

    /// PopStack. Registers change only if the whole frame could be read.
    fn pop_stack(&mut self, exc_return: u32, fp: bool) -> Result<(), Fault> {
        let to_secure = self.is_secure();
        let mode = if exc_return & exc_return::MODE != 0 {
            ExecMode::Thread
        } else {
            ExecMode::Handler
        };
        let who = self.requester(to_secure, mode);
        let (start, callee) = self.frame_of(exc_return);
        let mut frame = start;
        let cause = |error| Self::unstacking_cause(exc_return, error);
        let mut callee_words = [0; 10];
        if callee {
            self.load(frame, &mut callee_words[..1], who, cause)?;
            if callee_words[0] != INTEGRITY_SIGNATURE | u32::from(!fp) {
                let cause = FaultCause::Secure(SecureFaultCause::InvalidSignature);
                return Err(self.raise(cause, to_secure, false));
            }
            self.load(frame.wrapping_add(8), &mut callee_words[2..], who, cause)?;
            frame = frame.wrapping_add(0x28);
        }
        let mut words = [0; 8];
        self.load(frame, &mut words, who, cause)?;
        let xpsr = words[7];
        let number = (xpsr & 0x1FF) as u16;
        if (mode == ExecMode::Handler) == (number == 0) {
            return Err(self.raise(FaultCause::InvalidReturn, to_secure, false));
        }
        let fp_callee = to_secure && self.scs.fpccr() & fpccr::TS != 0;
        let mut size = 0x20;
        if fp {
            self.pop_fp(frame.wrapping_add(0x20), fp_callee, who, cause)?;
            size += if fp_callee { 0x88 } else { 0x48 };
        }

        if callee {
            for (i, &word) in callee_words[2..].iter().enumerate() {
                self.state.write_reg(4 + i as u8, word);
            }
        }
        for (register, &word) in words[..4].iter().enumerate() {
            self.state.write_reg(register as u8, word);
        }
        self.state.write_reg(12, words[4]);
        self.state.set_lr(words[5]);
        self.state.restore_xpsr(xpsr);
        self.state.set_mode(mode);
        self.state.exception_number = number;
        let sp = frame.wrapping_add(size) | (xpsr & XPSR_SPREALIGN) >> 7;
        self.state.update_security_bank(!to_secure, |bank| {
            *bank.sp_mut(mode) = sp;
        });
        self.state.clear_control_bits(CONTROL_FPCA | CONTROL_SFPA);
        if fp {
            self.state.set_control_bits(CONTROL_FPCA);
        }
        if to_secure && xpsr & XPSR_SFPA != 0 {
            self.state.set_control_bits(CONTROL_SFPA);
        }
        self.state.set_pc(words[6] & !1);
        Ok(())
    }

    /// The floating-point part of PopStack.
    fn pop_fp(
        &mut self,
        area: u32,
        callee: bool,
        who: Requester,
        cause: impl Fn(BusError) -> FaultCause,
    ) -> Result<(), Fault> {
        if !who.secure && self.scs.fpccr() & fpccr::LSPACT != 0 {
            let cause = FaultCause::Secure(SecureFaultCause::LazyState);
            return Err(self.raise(cause, true, false));
        }
        let bank = self.scs.bank_mut(!who.secure);
        if bank.fpccr() & fpccr::LSPACT != 0 {
            bank.set_lspact(false);
            return Ok(());
        }
        if let Err(secure) = self.cp_enabled(10, who.privileged, who.secure) {
            return Err(self.raise(FaultCause::NoCp, secure, true));
        }
        let mut words = [0; 34];
        let count = if callee { 34 } else { 17 };
        if let Err(fault) = self.load(area, &mut words[..count], who, cause) {
            self.state.s[..16].fill(0);
            if callee {
                self.state.s.fill(0);
            }
            self.state.fpscr = 0;
            return Err(fault);
        }
        self.state.s[..16].copy_from_slice(&words[..16]);
        self.state.fpscr = words[16] & crate::cpu::softfp::FPSCR_MASK;
        if callee {
            self.state.s[16..].copy_from_slice(&words[18..]);
        }
        Ok(())
    }

    // --- Lazy floating-point state -----------------------------------------

    /// UpdateFPCCR for a frame of the current context.
    fn update_fpccr(&mut self, area: u32, apply_limit: bool) {
        let secure = self.is_secure();
        let overflows = apply_limit && self.violates_limit(secure, self.state.sp_is_main(), area);
        let exec = execution_priority(self.state, self.scs, self.nvic);
        let owner = LazyOwner {
            secure,
            privileged: is_privileged(self.state),
            thread: self.state.mode() == ExecMode::Thread,
        };
        record_lazy_state(self.scs, self.nvic, area, overflows, exec, owner);
    }

    /// PreserveFPState and the change of FPCCR.S in ExecuteFPCheck, for the
    /// FP instruction at PC.
    pub fn preserve_fp_state(&mut self) -> Result<Preserve, Lockup> {
        let secure = self.scs.fpccr() & fpccr::S != 0;
        let bank = self.scs.bank(!secure);
        let flags = bank.fpccr();
        if flags & fpccr::LSPACT != 0 {
            let area = bank.fpcar();
            let who = Requester {
                secure,
                privileged: flags & fpccr::USER == 0,
                negative: self.scs.fpccr() & fpccr::HFRDY == 0,
            };
            let callee = secure && flags & fpccr::TS != 0;
            let fault = if let Err(secure) = self.cp_enabled(10, who.privileged, secure) {
                Some(self.raise(FaultCause::LazyFpNoCp, secure, true))
            } else if flags & fpccr::SPLIMVIOL != 0 {
                None
            } else {
                let words = self.fp_words();
                let words = if callee { &words[..] } else { &words[..17] };
                self.store(area, words, who, Self::lazy_cause).err()
            };
            if let Some(fault) = fault {
                self.finish(())?;
                if self.take_preserve_fault(fault)? {
                    return Ok(Preserve::Terminated);
                }
            }
            self.scs.bank_mut(!secure).set_lspact(false);
            if callee {
                self.state.s.fill(0);
                self.state.fpscr = 0;
            }
        }
        let current = self.is_secure();
        self.scs.set_fp_owner(current);
        Ok(Preserve::Done)
    }

    /// TakePreserveFPException. The *RDY bits that the frame recorded decide
    /// about the escalation, not the present priority.
    fn take_preserve_fault(&mut self, fault: Fault) -> Result<bool, Lockup> {
        let shared = self.scs.fpccr();
        let secure = match fault.origin {
            Exception::SecureFault => true,
            Exception::BusFault => !self.scs.bus_faults_are_non_secure(),
            _ => {
                // An escalation may have moved the target to Secure state.
                match fault.cause {
                    FaultCause::LazyFpNoCp => self
                        .cp_enabled(
                            10,
                            self.scs.bank(shared & fpccr::S == 0).fpccr() & fpccr::USER == 0,
                            shared & fpccr::S != 0,
                        )
                        .err()
                        .unwrap_or(true),
                    _ => shared & fpccr::S != 0,
                }
            }
        };
        let banked = self.scs.bank(!secure).fpccr();
        let escalate = match fault.origin {
            Exception::MemManage => banked & fpccr::MMRDY == 0,
            Exception::UsageFault => banked & fpccr::UFRDY == 0,
            Exception::BusFault => shared & fpccr::BFRDY == 0,
            _ => shared & fpccr::SFRDY == 0,
        };
        let target = if escalate {
            Banked::new(
                Exception::HardFault,
                targets_secure(self.scs, self.nvic, Exception::HardFault, secure),
            )
        } else {
            Banked::new(fault.origin, secure)
        };
        let exec = execution_priority(self.state, self.scs, self.nvic);
        let preempts = priority(self.scs, self.nvic, target, true) < exec && self.can_pend(target);
        if !preempts && shared & fpccr::HFRDY == 0 {
            return Err(self.lockup(fault.cause));
        }
        if escalate {
            self.scs.latch_hfsr(hfsr::FORCED);
        }
        self.set_pending(target, true);
        Ok(preempts)
    }

    // --- Accesses and checks -----------------------------------------------

    fn requester(&self, secure: bool, mode: ExecMode) -> Requester {
        Requester {
            secure,
            privileged: self.state.security_bank(!secure).is_privileged(mode),
            negative: requested_priority_is_negative(self.state, self.scs, !secure),
        }
    }

    /// Secure code reaches Non-secure memory with Non-secure accesses.
    fn origin(&self, address: u32, who: Requester) -> Origin {
        let non_secure = !who.secure
            || self.scs.security.as_ref().is_some_and(|s| {
                s.sau.has_non_secure_code()
                    && s.sau.attribute_for(address, false, false).attribute == Attribute::NonSecure
            });
        Origin {
            non_secure,
            privileged: who.privileged,
        }
    }

    fn attribution_check(&self, address: u32, who: Requester) -> Result<(), BusError> {
        if who.secure {
            return Ok(());
        }
        let security = self.scs.security.as_ref().expect("security is enabled");
        match security.sau.attribute_for(address, false, true).attribute {
            Attribute::NonSecure => Ok(()),
            _ => Err(BusError::SecurityViolation { address }),
        }
    }

    /// ValidateAddress for the words of a frame.
    fn check(
        &self,
        address: u32,
        count: usize,
        access: Access,
        who: Requester,
    ) -> Result<(), BusError> {
        let mpu = if who.secure == self.is_secure() {
            &*self.mpu
        } else {
            &self.scs.ns_mpu
        };
        for i in 0..count as u32 {
            let address = address.wrapping_add(4 * i);
            self.attribution_check(address, who)?;
            if mpu.enabled() {
                mpu.check(address, 4, access, who.privileged, who.negative)?;
            }
        }
        Ok(())
    }

    /// Turn a failed access into a fault. An address that silicon answers
    /// and mimop does not stops the emulator.
    fn access_fault(
        &mut self,
        error: BusError,
        secure: bool,
        cause: impl Fn(BusError) -> FaultCause,
    ) -> Fault {
        let architectural = bus_error_is_architectural(&error);
        let cause = cause(error);
        if !architectural {
            self.stop.get_or_insert(self.lockup(cause.clone()));
        }
        self.raise(cause, secure, false)
    }

    fn store(
        &mut self,
        address: u32,
        words: &[u32],
        who: Requester,
        cause: impl Fn(BusError) -> FaultCause,
    ) -> Result<(), Fault> {
        let result = self
            .check(address, words.len(), Access::Write, who)
            .and_then(|()| {
                for (i, &word) in words.iter().enumerate() {
                    let address = address.wrapping_add(4 * i as u32);
                    self.bus
                        .write32(&self.origin(address, who), address, word)?;
                }
                Ok(())
            });
        result.map_err(|error| self.access_fault(error, who.secure, cause))
    }

    fn load(
        &mut self,
        address: u32,
        words: &mut [u32],
        who: Requester,
        cause: impl Fn(BusError) -> FaultCause,
    ) -> Result<(), Fault> {
        let result = self
            .check(address, words.len(), Access::Read, who)
            .and_then(|()| {
                for (i, word) in words.iter_mut().enumerate() {
                    let address = address.wrapping_add(4 * i as u32);
                    *word = self.bus.read32(&self.origin(address, who), address)?;
                }
                Ok(())
            });
        result.map_err(|error| self.access_fault(error, who.secure, cause))
    }

    /// The cause of a failed push during the entry to `exception`.
    fn stacking_cause(exception: u16) -> impl Fn(BusError) -> FaultCause {
        move |error| match error {
            BusError::SecurityViolation { address } => {
                FaultCause::Secure(SecureFaultCause::Attribution { address })
            }
            BusError::AccessViolation { address } => FaultCause::StackingMem { exception, address },
            error => FaultCause::StackingBus { exception, error },
        }
    }

    fn unstacking_cause(exc_return: u32, error: BusError) -> FaultCause {
        match error {
            BusError::SecurityViolation { address } => {
                FaultCause::Secure(SecureFaultCause::Attribution { address })
            }
            BusError::AccessViolation { address } => FaultCause::UnstackingMem {
                exc_return,
                address,
            },
            error => FaultCause::Unstacking { exc_return, error },
        }
    }

    fn lazy_cause(error: BusError) -> FaultCause {
        match error {
            BusError::SecurityViolation { address } => {
                FaultCause::Secure(SecureFaultCause::LazySave { address })
            }
            BusError::AccessViolation { address } => FaultCause::LazyFpMem { address },
            error => FaultCause::LazyFpBus { error },
        }
    }

    /// ViolatesSPLim.
    fn violates_limit(&self, secure: bool, on_main: bool, value: u32) -> bool {
        let bank = self.state.security_bank(!secure);
        let limit = if on_main { bank.msplim } else { bank.psplim };
        let ignored = self.scs.bank(!secure).ccr() & crate::scs::ccr::STKOFHFNMIGN != 0
            && requested_priority_is_negative(self.state, self.scs, !secure);
        value < limit && !ignored
    }

    /// Move a stack pointer down for a frame. Below its limit it stops there,
    /// which is a UsageFault.
    fn move_sp_for_entry(
        &mut self,
        target: Banked,
        secure: bool,
        on_main: bool,
        value: u32,
    ) -> Option<Fault> {
        let overflows = self.violates_limit(secure, on_main, value);
        let limit = self.state.update_security_bank(!secure, |bank| {
            let (sp, limit) = if on_main {
                (&mut bank.sp_main, bank.msplim)
            } else {
                (&mut bank.sp_process, bank.psplim)
            };
            *sp = if overflows { limit } else { value };
            limit
        });
        overflows.then(|| {
            let cause = FaultCause::StackingLimit {
                exception: target.exception.number(),
                limit,
            };
            self.raise(cause, secure, true)
        })
    }

    /// IsCPEnabled. The error is the state the NOCP UsageFault targets.
    fn cp_enabled(&self, number: u8, privileged: bool, secure: bool) -> Result<(), bool> {
        let cpacr = self.scs.bank(!secure).cpacr();
        if !crate::cpu::coproc::cp_enabled(cpacr, number, privileged) {
            return Err(secure);
        }
        if !secure && !self.scs.nsacr_grants(number) {
            return Err(true);
        }
        Ok(())
    }

    /// MergeExcInfo.
    fn merge(&self, a: Option<Fault>, b: Option<Fault>) -> Option<Fault> {
        match (a, b) {
            (Some(a), Some(b)) => {
                if a.terminal != b.terminal {
                    return Some(if a.terminal { a } else { b });
                }
                let first =
                    rank(self.scs, self.nvic, a.target) <= rank(self.scs, self.nvic, b.target);
                Some(if first { a } else { b })
            }
            (a, b) => a.or(b),
        }
    }
}

/// The context whose floating-point registers a lazy frame is for.
#[derive(Clone, Copy)]
struct LazyOwner {
    secure: bool,
    privileged: bool,
    thread: bool,
}

/// The register writes of UpdateFPCCR.
fn record_lazy_state(
    scs: &mut Scs,
    nvic: &Nvic,
    area: u32,
    overflows: bool,
    exec: i16,
    owner: LazyOwner,
) {
    let ready = |e: Banked, enabled: bool| enabled && exec > priority(scs, nvic, e, false);
    let usage = |secure: bool| {
        ready(
            Banked::new(Exception::UsageFault, secure),
            scs.bank(!secure).shcsr_bit(shcsr::USGFAULTENA),
        )
    };
    let [secure_usage, non_secure_usage] = [usage(true), usage(false)];
    let bus = Banked::new(Exception::BusFault, !scs.bus_faults_are_non_secure());
    let bit = |set: bool, bit: u32| if set { bit } else { 0 };
    let shared = bit(exec > -1, fpccr::HFRDY)
        | bit(ready(bus, scs.shcsr_bit(shcsr::BUSFAULTENA)), fpccr::BFRDY)
        | bit(
            ready(
                Banked::new(Exception::SecureFault, true),
                scs.secure_fault_bit(shcsr::SECUREFAULTENA),
            ),
            fpccr::SFRDY,
        )
        | bit(owner.secure, fpccr::S);
    let memory = Banked::new(Exception::MemManage, owner.secure);
    let memory_enabled = scs.bank(!owner.secure).shcsr_bit(shcsr::MEMFAULTENA);
    let banked = fpccr::LSPACT
        | bit(!owner.privileged, fpccr::USER)
        | bit(owner.thread, fpccr::THREAD)
        | bit(ready(memory, memory_enabled), fpccr::MMRDY)
        | bit(overflows, fpccr::SPLIMVIOL);
    scs.record_lazy_fp(
        owner.secure,
        area,
        shared,
        banked,
        [secure_usage, non_secure_usage],
    );
}

/// VLSTM with FPCCR.LSPEN: defer the store to `address`.
pub(super) fn activate_vlstm(
    scs: &mut Scs,
    nvic: &Nvic,
    address: u32,
    masks: [IrqMask; 2],
    owner: mimop::bus::LazyFpOwner,
) {
    let exec = boosted_priority(scs, masks).min(raw_execution_priority(scs, nvic));
    record_lazy_state(
        scs,
        nvic,
        address,
        false,
        exec,
        LazyOwner {
            secure: true,
            privileged: owner.privileged,
            thread: owner.thread,
        },
    );
}
