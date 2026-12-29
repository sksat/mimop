//! System-exception arbiter and synchronous fault delivery for the RP2350
//! Cortex-M33 (fault steps F1 / F2 / F3).
//!
//! One exception type ([`Exception`]) covers both the system exceptions
//! (NMI, HardFault, MemManage, BusFault, UsageFault, SVCall, DebugMonitor,
//! PendSV, SysTick) and the external IRQs, so a single priority / mask rule
//! decides whether anything can be taken:
//!
//! - priority: NMI = -2 and HardFault = -1 are fixed; the configurable
//!   system handlers take their level from SHPR1-3 ([`Scs`]) and IRQs from
//!   the NVIC IPR bytes. Lower value = higher priority.
//! - the *base* priority is the minimum over the per-core active-exception
//!   stack (kept in [`Scs`], the same source as ICSR.VECTACTIVE and
//!   SHCSR.*ACT); PRIMASK boosts it to 0, BASEPRI to its level, FAULTMASK
//!   to -1 ([`crate::nvic::IrqMask::boost`]). FAULTMASK therefore blocks
//!   everything but NMI; PRIMASK/BASEPRI only block the configurable
//!   priorities (>= 0).
//! - an exception preempts iff its priority is strictly lower than the
//!   boosted execution priority. Ties between pending candidates go to the
//!   lower exception number.
//! - AIRCR.PRIGROUP (F3): the execution priority is built from *group*
//!   priorities ([`Scs::group_priority`]; active exceptions and BASEPRI are
//!   reduced to their group), so only a lower group priority preempts;
//!   the subpriority only orders pending candidates (full priority, then
//!   exception number).
//! - pending sources (F3): NVIC IRQs, NMI (ICSR.PENDNMISET, RCP fault,
//!   EPPB NMI_MASK routing — see `Rp2350System`), the SHCSR-pended faults
//!   / SVCall, PendSV (ICSR.PENDSVSET) and SysTick (ICSR.PENDSTSET, set by
//!   the per-core [`crate::systick::SysTick`]). Entry clears the pending
//!   state.
//!
//! Synchronous faults ([`deliver_sync_fault`]) come from the executor's
//! [`CpuError`] via [`classify`]: `UndefinedInstruction` → UsageFault
//! UNDEFINSTR, `InvalidState` → INVSTATE, `NoCoprocessor` → NOCP,
//! `SvcCall` → SVCall (F1); F2 adds `BusError(Alignment)` → UsageFault
//! UNALIGNED, `DivideByZero` → DIVBYZERO, `StackLimit` → STKOF, and a data
//! / fetch `BusError(Unmapped)` at an address with no bus slave on the
//! RP2350 ([`address_has_no_slave`]) → precise BusFault PRECISERR (+ BFAR,
//! BFARVALID) / IBUSERR. A bus error at an address where silicon *does*
//! respond but the emulator has no model (unmodelled peripherals, XIP
//! beyond the flash image, SIO aliases), and `ReadOnly`, stay emulator
//! stops, as do `Breakpoint`, `Unimplemented`, `UnmodelledInstruction` and
//! `DecodeError`. F3 adds `ExecuteNever` (instruction fetch from an XN
//! region of the default memory map) → MemManage IACCVIOL (no MMFAR);
//! `RcpFault` is not a synchronous fault — the system layer turns it into
//! NMI on both cores (`Rp2350System`). The CFSR cause bit is latched
//! first; if the primary handler is disabled (SHCSR.*ENA = 0) or cannot
//! preempt, the fault escalates to HardFault with HFSR.FORCED = 1 (the
//! CFSR cause is kept); a fault that cannot even take HardFault (execution
//! priority <= -1: already in HardFault / NMI, or FAULTMASK set) is a
//! *lockup* — the system halts with a structured [`Lockup`] reason.
//!
//! Vector fetch failures latch HFSR.VECTTBL and fall back to HardFault
//! (lockup when that fails too). Stacking is atomic
//! ([`crate::cpu::exception::push_exception_frame`]); a failed push is a
//! *derived* exception (F2, [`take_exception`]): STKERR (BusFault) or STKOF
//! (UsageFault) is latched, escalated like any fault against the pre-entry
//! execution priority, and then either the derived exception (if it
//! outranks the original: priority, then exception number) or the original
//! one is entered **without stacking** while the other is left pending
//! (IRQ: NVIC pending, configurable system exception: SHCSR.*PENDED). When
//! the one to be left pending is HardFault (no pending state is modelled)
//! the core locks up. A failed exception return ([`deliver_unstacking_fault`])
//! deactivates the returning exception, latches UNSTKERR and tail-chains
//! into BusFault / HardFault with the unread frame left in place.
//!
//! Lazy FP context preservation: an entry that allocates an extended frame
//! with FPCCR.LSPEN = 1 records the deferred save ([`take_exception`] →
//! ARMv8-M `UpdateFPCCR`: FPCAR, LSPACT and the USER / THREAD / HFRDY /
//! BFRDY / MMRDY / UFRDY / SPLIMVIOL capture of the *interrupted* context).
//! A fault during the save itself (`PreserveFPState`, run by the executor
//! for the first FP instruction while LSPACT = 1) goes through
//! [`deliver_lazy_fp_fault`], which escalates against those captured *RDY
//! bits instead of the current priority (`TakePreserveFPException`).

use std::fmt;

use mimop_core::bus::{BusAccessor, BusError, CpuAccessMode};

use crate::cpu::CpuState;
use crate::cpu::coproc::is_privileged;
use crate::cpu::exception::{
    StackingFailure, StackingFault, enter_after_failed_stacking, enter_tail_chained,
    push_exception_frame_with_ts, vector_address,
};
use crate::cpu::execute::{CpuError, LazyFpFault};
use crate::cpu::state::ExecMode;
use crate::nvic::{IrqMask, Nvic, THREAD_EXECUTION_PRIORITY};
use crate::scs::{Scs, cfsr, fpccr, hfsr, icsr, shcsr};

/// An ARMv8-M exception (system exception or external IRQ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exception {
    Nmi,
    HardFault,
    MemManage,
    BusFault,
    UsageFault,
    SvCall,
    DebugMonitor,
    PendSv,
    SysTick,
    /// External interrupt N (exception number N + 16).
    Irq(u8),
}

impl Exception {
    /// Architectural exception number (IPSR / ICSR.VECTACTIVE value).
    pub const fn number(self) -> u16 {
        match self {
            Exception::Nmi => 2,
            Exception::HardFault => 3,
            Exception::MemManage => 4,
            Exception::BusFault => 5,
            Exception::UsageFault => 6,
            Exception::SvCall => 11,
            Exception::DebugMonitor => 12,
            Exception::PendSv => 14,
            Exception::SysTick => 15,
            Exception::Irq(n) => 16 + n as u16,
        }
    }

    /// Inverse of [`Self::number`]; `None` for reserved numbers (0, 1, 7-10,
    /// 13) and numbers beyond IRQ 255.
    pub const fn from_number(n: u16) -> Option<Self> {
        Some(match n {
            2 => Exception::Nmi,
            3 => Exception::HardFault,
            4 => Exception::MemManage,
            5 => Exception::BusFault,
            6 => Exception::UsageFault,
            11 => Exception::SvCall,
            12 => Exception::DebugMonitor,
            14 => Exception::PendSv,
            15 => Exception::SysTick,
            16..=271 => Exception::Irq((n - 16) as u8),
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Exception::Nmi => "NMI",
            Exception::HardFault => "HardFault",
            Exception::MemManage => "MemManage",
            Exception::BusFault => "BusFault",
            Exception::UsageFault => "UsageFault",
            Exception::SvCall => "SVCall",
            Exception::DebugMonitor => "DebugMonitor",
            Exception::PendSv => "PendSV",
            Exception::SysTick => "SysTick",
            Exception::Irq(_) => "IRQ",
        }
    }
}

/// Priority of `exc`: -2 / -1 for NMI / HardFault, the SHPR level for the
/// configurable system handlers, the NVIC IPR level for IRQs.
pub fn exception_priority(exc: Exception, scs: &Scs, nvic: &Nvic) -> i16 {
    match exc {
        Exception::Nmi => -2,
        Exception::HardFault => -1,
        Exception::Irq(n) => nvic.irq_priority(n) as i16,
        other => scs.system_handler_priority(other.number()) as i16,
    }
}

/// Group priority of the active exceptions (minimum over the active
/// stack, each reduced to its AIRCR.PRIGROUP group priority —
/// [`Scs::group_priority`]), or [`THREAD_EXECUTION_PRIORITY`] when none
/// is active. No mask boost.
pub fn base_priority(scs: &Scs, nvic: &Nvic) -> i16 {
    scs.active_stack()
        .iter()
        .filter_map(|&n| Exception::from_number(n))
        .map(|e| scs.group_priority(exception_priority(e, scs, nvic)))
        .min()
        .unwrap_or(THREAD_EXECUTION_PRIORITY as i16)
}

pub(crate) fn mask_of(state: &CpuState) -> IrqMask {
    IrqMask {
        primask: state.primask,
        basepri: state.basepri,
        faultmask: state.faultmask,
    }
}

/// The part of the mask [`icsr_status`] depends on: BASEPRI and FAULTMASK,
/// with PRIMASK left clear (VECTPENDING ignores it). Taken by the CPU bus
/// once per instruction, so it copies only what an ICSR read needs.
#[inline(always)]
pub(crate) fn icsr_mask_of(state: &CpuState) -> IrqMask {
    IrqMask {
        primask: false,
        basepri: state.basepri,
        faultmask: state.faultmask,
    }
}

/// Apply the PRIMASK / BASEPRI / FAULTMASK boosts to `base`, with BASEPRI
/// reduced to its group priority (ARMv8-M ExecutionPriority: `boostedpri =
/// BASEPRI - (BASEPRI MOD groupvalue)`).
fn boost(state: &CpuState, scs: &Scs, base: i16) -> i16 {
    boost_mask(mask_of(state), scs, base)
}

fn boost_mask(mut mask: IrqMask, scs: &Scs, base: i16) -> i16 {
    // `IrqMask::boost` applies BASEPRI only for a non-zero level; fold the
    // group reduction in first (a non-zero BASEPRI whose group priority is
    // 0 still boosts to 0).
    let basepri_level = (mask.basepri >> 4) as i16;
    let mut eff = base;
    if basepri_level != 0 {
        eff = eff.min(scs.group_priority(basepri_level));
    }
    mask.basepri = 0;
    mask.boost(eff)
}

/// Current execution priority: [`base_priority`] boosted by PRIMASK /
/// BASEPRI / FAULTMASK (all in group-priority terms, AIRCR.PRIGROUP). An
/// exception can preempt iff its priority is strictly lower than this —
/// which, the execution priority being a group-aligned value, is the same
/// as its *group* priority being lower (subpriority never preempts).
pub fn execution_priority(state: &CpuState, scs: &Scs, nvic: &Nvic) -> i16 {
    boost(state, scs, base_priority(scs, nvic))
}

/// `execution_priority(state, scs, nvic) < 0`, without walking the active
/// stack's priorities. In [`exception_priority`] only NMI (-2) and
/// HardFault (-1) are negative (group reduction keeps them unchanged, and
/// keeps every configurable priority >= 0), and of the boosts only
/// FAULTMASK goes below 0 (PRIMASK boosts to 0, BASEPRI to a group
/// priority >= 0). `step_core` uses it for the MPU's HFNMIENA input on
/// every instruction with the MPU on, where it must stay call-free.
#[inline(always)]
pub(crate) fn execution_priority_is_negative(state: &CpuState, scs: &Scs) -> bool {
    const NMI: u16 = Exception::Nmi.number();
    const HARD_FAULT: u16 = Exception::HardFault.number();
    state.faultmask
        || scs
            .active_stack()
            .iter()
            .any(|&n| n == NMI || n == HARD_FAULT)
}

/// Why a synchronous exception (or a lockup) happened.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FaultCause {
    /// UsageFault UNDEFINSTR (architecturally undefined encoding / UDF).
    UndefInstr,
    /// UsageFault INVSTATE (interworking to bit 0 = 0, or EPSR.T = 0).
    InvState,
    /// UsageFault NOCP (coprocessor / FPU access denied by CPACR).
    NoCp,
    /// SVC instruction (SVCall).
    Svc,
    /// Precise data BusFault (PRECISERR + BFAR / BFARVALID): a load or
    /// store to an address with no bus slave.
    PreciseBus { address: u32 },
    /// Instruction-fetch BusFault (IBUSERR, no BFAR).
    InstrBus { address: u32 },
    /// MemManage IACCVIOL: an instruction fetch the MPU (or, with the MPU
    /// off, the default memory map's execute-never regions) does not
    /// allow ([`crate::mpu`]). MMFAR is not written (MMARVALID stays
    /// clear).
    IAccViol { address: u32 },
    /// MemManage DACCVIOL: a load / store the MPU does not allow
    /// (DACCVIOL + MMARVALID, MMFAR = `address`).
    DAccViol { address: u32 },
    /// UsageFault UNALIGNED: an always-aligned access (LDM / LDRD /
    /// exclusive / VLDR ...) or any unaligned access with CCR.UNALIGN_TRP.
    Unaligned { address: u32 },
    /// UsageFault DIVBYZERO (SDIV / UDIV by 0 with CCR.DIV_0_TRP).
    DivByZero,
    /// UsageFault STKOF raised by an instruction writing SP below its
    /// MSPLIM / PSPLIM.
    StackOverflow { sp: u32, limit: u32 },
    /// Vector-table fetch for `exception` failed (HFSR.VECTTBL).
    VectorRead {
        exception: u16,
        address: u32,
        error: BusError,
    },
    /// Pushing the exception frame for `exception` failed on the bus
    /// (derived BusFault STKERR, no BFAR).
    StackingBus { exception: u16, error: BusError },
    /// The MPU did not allow pushing the exception frame for `exception`
    /// (derived MemManage MSTKERR, no MMFAR).
    StackingMem { exception: u16, address: u32 },
    /// The exception frame for `exception` would go below the stack limit
    /// (derived UsageFault STKOF).
    StackingLimit { exception: u16, limit: u32 },
    /// Exception return (`exc_return`) could not read the frame (BusFault
    /// UNSTKERR).
    Unstacking { exc_return: u32, error: BusError },
    /// The MPU did not allow exception return `exc_return` to read the
    /// frame (MemManage MUNSTKERR, no MMFAR).
    UnstackingMem { exc_return: u32, address: u32 },
    /// Lazy FP state preservation found that the context owning the FP
    /// state (FPCCR.USER) had no CP10 access (UsageFault NOCP, delivered
    /// through FPCCR.UFRDY — [`deliver_lazy_fp_fault`]).
    LazyFpNoCp,
    /// Lazy FP state preservation could not write the reserved FP area at
    /// FPCAR (BusFault LSPERR, no BFAR; delivered through FPCCR.BFRDY).
    LazyFpBus { error: BusError },
    /// The MPU did not allow lazy FP state preservation to write the
    /// reserved FP area (MemManage MLSPERR, no MMFAR; delivered through
    /// FPCCR.MMRDY).
    LazyFpMem { address: u32 },
}

impl FaultCause {
    /// CFSR bits latched when this cause is detected.
    pub fn cfsr_bits(&self) -> u32 {
        match self {
            FaultCause::UndefInstr => cfsr::UNDEFINSTR,
            FaultCause::InvState => cfsr::INVSTATE,
            FaultCause::NoCp => cfsr::NOCP,
            FaultCause::PreciseBus { .. } => cfsr::PRECISERR | cfsr::BFARVALID,
            FaultCause::InstrBus { .. } => cfsr::IBUSERR,
            FaultCause::IAccViol { .. } => cfsr::IACCVIOL,
            FaultCause::DAccViol { .. } => cfsr::DACCVIOL | cfsr::MMARVALID,
            FaultCause::StackingMem { .. } => cfsr::MSTKERR,
            FaultCause::UnstackingMem { .. } => cfsr::MUNSTKERR,
            FaultCause::LazyFpMem { .. } => cfsr::MLSPERR,
            FaultCause::Unaligned { .. } => cfsr::UNALIGNED,
            FaultCause::DivByZero => cfsr::DIVBYZERO,
            FaultCause::StackOverflow { .. } | FaultCause::StackingLimit { .. } => cfsr::STKOF,
            FaultCause::StackingBus { .. } => cfsr::STKERR,
            FaultCause::Unstacking { .. } => cfsr::UNSTKERR,
            FaultCause::LazyFpNoCp => cfsr::NOCP,
            FaultCause::LazyFpBus { .. } => cfsr::LSPERR,
            FaultCause::Svc | FaultCause::VectorRead { .. } => 0,
        }
    }

    /// The exception this cause is delivered to before any escalation.
    pub fn primary_exception(&self) -> Exception {
        match self {
            FaultCause::UndefInstr
            | FaultCause::InvState
            | FaultCause::NoCp
            | FaultCause::Unaligned { .. }
            | FaultCause::DivByZero
            | FaultCause::StackOverflow { .. }
            | FaultCause::StackingLimit { .. }
            | FaultCause::LazyFpNoCp => Exception::UsageFault,
            FaultCause::PreciseBus { .. }
            | FaultCause::InstrBus { .. }
            | FaultCause::StackingBus { .. }
            | FaultCause::Unstacking { .. }
            | FaultCause::LazyFpBus { .. } => Exception::BusFault,
            FaultCause::Svc => Exception::SvCall,
            FaultCause::IAccViol { .. }
            | FaultCause::DAccViol { .. }
            | FaultCause::StackingMem { .. }
            | FaultCause::UnstackingMem { .. }
            | FaultCause::LazyFpMem { .. } => Exception::MemManage,
            FaultCause::VectorRead { .. } => Exception::HardFault,
        }
    }
}

impl fmt::Display for FaultCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FaultCause::UndefInstr => write!(f, "UsageFault(UNDEFINSTR)"),
            FaultCause::InvState => write!(f, "UsageFault(INVSTATE)"),
            FaultCause::NoCp => write!(f, "UsageFault(NOCP)"),
            FaultCause::Svc => write!(f, "SVCall"),
            FaultCause::PreciseBus { address } => {
                write!(f, "BusFault(PRECISERR, BFAR={address:#010x})")
            }
            FaultCause::InstrBus { address } => write!(f, "BusFault(IBUSERR at {address:#010x})"),
            FaultCause::IAccViol { address } => {
                write!(
                    f,
                    "MemManage(IACCVIOL: instruction access violation at {address:#010x})"
                )
            }
            FaultCause::DAccViol { address } => {
                write!(f, "MemManage(DACCVIOL, MMFAR={address:#010x})")
            }
            FaultCause::StackingMem { exception, address } => write!(
                f,
                "MemManage(MSTKERR: stacking for exception {exception} denied at {address:#010x})"
            ),
            FaultCause::UnstackingMem {
                exc_return,
                address,
            } => write!(
                f,
                "MemManage(MUNSTKERR: return {exc_return:#010x} denied at {address:#010x})"
            ),
            FaultCause::LazyFpMem { address } => write!(
                f,
                "MemManage(MLSPERR: lazy FP save denied at {address:#010x})"
            ),
            FaultCause::Unaligned { address } => {
                write!(f, "UsageFault(UNALIGNED at {address:#010x})")
            }
            FaultCause::DivByZero => write!(f, "UsageFault(DIVBYZERO)"),
            FaultCause::StackOverflow { sp, limit } => write!(
                f,
                "UsageFault(STKOF: SP {sp:#010x} below limit {limit:#010x})"
            ),
            FaultCause::VectorRead {
                exception,
                address,
                error,
            } => write!(
                f,
                "vector fetch for exception {exception} at {address:#010x} failed ({error:?})"
            ),
            FaultCause::StackingBus { exception, error } => write!(
                f,
                "BusFault(STKERR: stacking for exception {exception} failed, {error:?})"
            ),
            FaultCause::StackingLimit { exception, limit } => write!(
                f,
                "UsageFault(STKOF: frame for exception {exception} below limit {limit:#010x})"
            ),
            FaultCause::Unstacking { exc_return, error } => write!(
                f,
                "BusFault(UNSTKERR: return {exc_return:#010x} could not unstack, {error:?})"
            ),
            FaultCause::LazyFpNoCp => write!(
                f,
                "UsageFault(NOCP: lazy FP save for a context without FPU access)"
            ),
            FaultCause::LazyFpBus { error } => {
                write!(f, "BusFault(LSPERR: lazy FP save failed, {error:?})")
            }
        }
    }
}

/// True when `address` has no bus slave on the RP2350, so an access there
/// gets an AHB error response on silicon (precise BusFault). Regions where
/// silicon *does* respond are excluded even when the emulator does not
/// model them — a bus error there is an emulator gap, not a firmware
/// fault, and stays a halt:
///
/// - `0x0000_0000..0x0000_8000` boot ROM (modelled; writes → `ReadOnly`)
/// - `0x1000_0000..0x2000_0000` XIP / QMI / XIP SRAM windows (partly
///   modelled: only the flash image)
/// - `0x2000_0000..0x2008_2000` SRAM0-9 (modelled)
/// - `0x4000_0000..0x6000_0000` APB / AHB peripherals (partly modelled)
/// - `0xD000_0000..0xE000_0000` SIO and its aliases (partly modelled)
/// - `0xE000_0000..` PPB / vendor system space (never a bus error in the
///   emulator; XN / MemManage is step F3)
///
/// Everything else — ROM space above 32 KiB, SRAM space above 520 KiB,
/// `0x3xxx_xxxx`, `0x6000_0000..0xD000_0000` — is unmapped on silicon.
pub fn address_has_no_slave(address: u32) -> bool {
    !matches!(
        address,
        0x0000_0000..=0x0000_7FFF
            | 0x1000_0000..=0x1FFF_FFFF
            | 0x2000_0000..=0x2008_1FFF
            | 0x4000_0000..=0x5FFF_FFFF
            | 0xD000_0000..=0xFFFF_FFFF
    )
}

/// Map an executor error to an architectural exception cause. `None` means
/// the error is an emulator/debug stop (halt as before): `Breakpoint`,
/// `Unimplemented` (incl. DCP ops the emulator does not model),
/// `UnmodelledInstruction` (defined encodings the emulator does not
/// implement, currently the LDRH/LDRSH Rt=PC memory hints — never
/// UNDEFINSTR), `DecodeError` (decoder-internal), `RcpFault` (delivered as
/// NMI on both cores by the system layer, not through this function), and
/// bus errors the emulator cannot attribute to the firmware (an
/// address silicon would answer — see [`address_has_no_slave`] — or
/// `ReadOnly`).
pub fn classify(err: &CpuError) -> Option<FaultCause> {
    match *err {
        CpuError::UndefinedInstruction { .. } => Some(FaultCause::UndefInstr),
        CpuError::InvalidState { .. } => Some(FaultCause::InvState),
        CpuError::NoCoprocessor => Some(FaultCause::NoCp),
        CpuError::SvcCall { .. } => Some(FaultCause::Svc),
        CpuError::DivideByZero => Some(FaultCause::DivByZero),
        CpuError::StackLimit { sp, limit } => Some(FaultCause::StackOverflow { sp, limit }),
        CpuError::BusError(BusError::Alignment { address, .. }) => {
            Some(FaultCause::Unaligned { address })
        }
        CpuError::BusError(ref e @ BusError::Unmapped { address })
            if bus_error_is_architectural(e) =>
        {
            Some(FaultCause::PreciseBus { address })
        }
        CpuError::BusError(BusError::AccessViolation { address }) => {
            Some(FaultCause::DAccViol { address })
        }
        CpuError::BusError(BusError::PrivilegeViolation { address }) => {
            Some(FaultCause::PreciseBus { address })
        }
        CpuError::FetchError(BusError::AccessViolation { address }) => {
            Some(FaultCause::IAccViol { address })
        }
        CpuError::LazyFpSave(LazyFpFault::NoCp) => Some(FaultCause::LazyFpNoCp),
        CpuError::LazyFpSave(LazyFpFault::Bus(BusError::AccessViolation { address })) => {
            Some(FaultCause::LazyFpMem { address })
        }
        CpuError::LazyFpSave(LazyFpFault::Bus(ref error)) if bus_error_is_architectural(error) => {
            Some(FaultCause::LazyFpBus {
                error: error.clone(),
            })
        }
        CpuError::FetchError(ref e @ BusError::Unmapped { address })
            if bus_error_is_architectural(e) =>
        {
            Some(FaultCause::InstrBus { address })
        }
        CpuError::BusError(_)
        | CpuError::LazyFpSave(LazyFpFault::Bus(_))
        | CpuError::FetchError(_)
        | CpuError::DecodeError(_)
        | CpuError::Unimplemented(_)
        | CpuError::UnmodelledInstruction { .. }
        | CpuError::Breakpoint { .. }
        | CpuError::CoprocessorFault { .. }
        | CpuError::SecureFaultLSERR
        | CpuError::NonSecureExecution { .. } => None,
    }
}

/// A core locked up: a fault occurred that could not be taken (execution
/// priority already <= -1) or the exception entry itself failed. The
/// emulator halts with this as the structured reason.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Lockup {
    pub core: u32,
    /// ICSR.VECTACTIVE at the time of the lockup (0 = Thread mode).
    pub active_exception: u16,
    pub cause: FaultCause,
    /// PC of the faulting context (the faulting instruction, the next
    /// instruction for SVC, or the EXC_RETURN value for an unstacking
    /// fault).
    pub pc: u32,
}

impl fmt::Display for Lockup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let context = match Exception::from_number(self.active_exception) {
            None => "Thread mode".to_string(),
            Some(e) => format!("{} (exception {})", e.name(), self.active_exception),
        };
        write!(
            f,
            "core{} lockup: {} at pc={:#010x} while in {}",
            self.core, self.cause, self.pc, context
        )
    }
}

fn lockup(core: u32, state: &CpuState, scs: &Scs, cause: FaultCause) -> Lockup {
    Lockup {
        core,
        active_exception: scs.vectactive(),
        cause,
        pc: state.pc(),
    }
}

/// SHCSR pended / enable bits of the configurable system exceptions that
/// software can pend through SHCSR.
fn shcsr_pend_bits(exc: Exception) -> Option<(u32, Option<u32>)> {
    match exc {
        Exception::MemManage => Some((shcsr::MEMFAULTPENDED, Some(shcsr::MEMFAULTENA))),
        Exception::BusFault => Some((shcsr::BUSFAULTPENDED, Some(shcsr::BUSFAULTENA))),
        Exception::UsageFault => Some((shcsr::USGFAULTPENDED, Some(shcsr::USGFAULTENA))),
        Exception::SvCall => Some((shcsr::SVCALLPENDED, None)),
        _ => None,
    }
}

/// SHCSR enable state of a configurable fault handler (always "enabled"
/// for exceptions without an enable bit).
fn handler_enabled(scs: &Scs, exc: Exception) -> bool {
    match exc {
        Exception::UsageFault => scs.shcsr_bit(shcsr::USGFAULTENA),
        Exception::BusFault => scs.shcsr_bit(shcsr::BUSFAULTENA),
        Exception::MemManage => scs.shcsr_bit(shcsr::MEMFAULTENA),
        _ => true,
    }
}

/// Where a fault whose primary handler is `primary` goes when the
/// execution priority is `exec`: `primary` if enabled and able to
/// preempt, else HardFault (latching HFSR.FORCED) if HardFault can
/// preempt, else `None` (lockup).
fn escalate(scs: &mut Scs, nvic: &Nvic, primary: Exception, exec: i16) -> Option<Exception> {
    if handler_enabled(scs, primary) && exception_priority(primary, scs, nvic) < exec {
        Some(primary)
    } else if exception_priority(Exception::HardFault, scs, nvic) < exec {
        if primary != Exception::HardFault {
            scs.latch_hfsr(hfsr::FORCED);
        }
        Some(Exception::HardFault)
    } else {
        None
    }
}

/// Record `exc` active and clear its pending state (entry bookkeeping).
fn activate(scs: &mut Scs, nvic: &mut Nvic, exc: Exception) {
    scs.push_active(exc.number());
    match exc {
        Exception::Irq(n) => {
            nvic.clear_pending(n);
            nvic.set_active(n);
        }
        Exception::Nmi => scs.set_nmi_pending(false),
        Exception::PendSv => scs.set_pendsv(false),
        Exception::SysTick => scs.set_pendst(false),
        other => {
            if let Some((pended, _)) = shcsr_pend_bits(other) {
                scs.set_shcsr_bit(pended, false);
            }
        }
    }
}

/// Leave `exc` pending (derived-exception arbitration). `false` when it
/// has no modelled pending state (HardFault, DebugMonitor).
fn set_pending(scs: &mut Scs, nvic: &mut Nvic, exc: Exception) -> bool {
    match exc {
        Exception::Irq(n) => {
            nvic.set_pending(n);
            true
        }
        Exception::Nmi => {
            scs.set_nmi_pending(true);
            true
        }
        Exception::PendSv => {
            scs.set_pendsv(true);
            true
        }
        Exception::SysTick => {
            scs.set_pendst(true);
            true
        }
        other => match shcsr_pend_bits(other) {
            Some((pended, _)) => {
                scs.set_shcsr_bit(pended, true);
                true
            }
            None => false,
        },
    }
}

/// Vector-table read: always through the default memory map, never
/// checked against MPU regions ([`CpuAccessMode::VectorTable`]).
fn read_vector<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
) -> Result<u32, BusError> {
    let prev = bus.set_access_mode(CpuAccessMode::VectorTable);
    let result = bus.read32(ctx, addr);
    bus.set_access_mode(prev);
    result
}

/// Fetch the vector of `exc`; on failure latch HFSR.VECTTBL and fall back
/// to HardFault (if HardFault can still be taken at `exec`), else lock up.
fn fetch_vector<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &CpuState,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs,
    exc: Exception,
    exec: i16,
) -> Result<(Exception, u32), Lockup> {
    let addr = vector_address(scs, exc.number());
    let error = match read_vector(bus, ctx, addr) {
        Ok(v) => return Ok((exc, v)),
        Err(error) => error,
    };
    scs.latch_hfsr(hfsr::VECTTBL);
    let cause = FaultCause::VectorRead {
        exception: exc.number(),
        address: addr,
        error,
    };
    if exc == Exception::HardFault || exec <= -1 {
        return Err(lockup(core, state, scs, cause));
    }
    let hf_addr = vector_address(scs, Exception::HardFault.number());
    match read_vector(bus, ctx, hf_addr) {
        Ok(v) => Ok((Exception::HardFault, v)),
        Err(error) => Err(lockup(
            core,
            state,
            scs,
            FaultCause::VectorRead {
                exception: Exception::HardFault.number(),
                address: hf_addr,
                error,
            },
        )),
    }
}

/// Take exception `exc` now (the caller has already decided it preempts):
/// fetch its vector, push the frame, record it active and clear its pending
/// state. Returns the exception actually entered — HardFault when the
/// vector fetch failed (HFSR.VECTTBL), or the derived exception when
/// stacking failed — or a [`Lockup`].
pub fn take_exception<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &mut Scs,
    exc: Exception,
) -> Result<Exception, Lockup> {
    take_exception_inner(core, state, bus, ctx, nvic, scs, exc, true)
}

/// [`take_exception`] without derived-exception delivery: a failed frame
/// push is reported as a [`Lockup`] carrying the stacking cause, with no
/// CFSR bit latched and nothing committed (the F1 behaviour).
/// `FaultPolicy::HaltBeforeDelivery` uses it so the STKERR / STKOF of an
/// interrupt entry halts *before* being delivered, like every other
/// architectural fault under that policy.
pub fn take_exception_halting_on_stacking_fault<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &mut Scs,
    exc: Exception,
) -> Result<Exception, Lockup> {
    take_exception_inner(core, state, bus, ctx, nvic, scs, exc, false)
}

#[allow(clippy::too_many_arguments)]
fn take_exception_inner<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &mut Scs,
    exc: Exception,
    derive: bool,
) -> Result<Exception, Lockup> {
    let exec = execution_priority(state, scs, nvic);
    let (target, vector) = fetch_vector(core, state, bus, ctx, scs, exc, exec)?;
    let lspen = scs.fpccr() & fpccr::LSPEN != 0;
    // UpdateFPCCR describes the context being interrupted: capture it
    // before the push commits the handler state.
    let capture =
        (lspen && state.control() & FPCA_BIT != 0).then(|| lazy_fp_capture(state, scs, nvic, exec));
    match push_exception_frame_with_ts(
        state,
        bus,
        ctx,
        target.number(),
        vector,
        lspen,
        true,
        scs.fpccr() & fpccr::TS != 0,
    ) {
        Ok(lazy) => {
            if let (Some(fpcar), Some(capture)) = (lazy, capture) {
                record_lazy_fp(scs, fpcar, capture);
            }
            activate(scs, nvic, target);
            Ok(target)
        }
        Err(failure) if derive && stacking_failure_is_architectural(&failure) => {
            // ARMv8-M PushStack updates FPCCR whatever the integer
            // stacking did.
            if let (Some(fpcar), Some(capture)) = (failure.lazy_fp, capture) {
                record_lazy_fp(scs, fpcar, capture);
            }
            derived_stacking_fault(
                core, state, bus, ctx, nvic, scs, exec, target, vector, failure,
            )
        }
        Err(failure) => Err(lockup(core, state, scs, stacking_cause(target, &failure))),
    }
}

/// CONTROL.FPCA (bit 2).
const FPCA_BIT: u8 = 0x04;

/// What a lazy entry records about the interrupted context (ARMv8-M
/// `UpdateFPCCR`, minus FPCAR / LSPACT / SPLIMVIOL which depend on the
/// frame): FPCCR.USER / THREAD from its privilege and mode, HFRDY when its
/// execution priority `exec` admits HardFault, and BFRDY / MMRDY / UFRDY
/// when the fault is enabled and could preempt it. MONRDY stays 0 (no
/// DebugMonitor model). The stack limit of the stack the frame goes on is
/// returned for the SPLIMVIOL check.
fn lazy_fp_capture(state: &CpuState, scs: &Scs, nvic: &Nvic, exec: i16) -> (u32, u32) {
    let bits = capture_fp_flags(
        scs,
        nvic,
        exec,
        is_privileged(state),
        state.mode() == ExecMode::Thread,
    );
    (bits, state.sp_limit(state.sp_is_main()))
}

/// VLSTM uses ExecutionPriority but ignores stack limits even with Rn = SP.
pub(crate) fn activate_vlstm(
    scs: &mut Scs,
    nvic: &Nvic,
    address: u32,
    owner: mimop_core::bus::LazyFpOwner,
) {
    let mask = IrqMask {
        primask: owner.primask,
        basepri: owner.basepri,
        faultmask: owner.faultmask,
    };
    let exec = boost_mask(mask, scs, base_priority(scs, nvic));
    let flags = capture_fp_flags(scs, nvic, exec, owner.privileged, owner.thread);
    scs.activate_lazy_fp(address, flags);
}
fn capture_fp_flags(scs: &Scs, nvic: &Nvic, exec: i16, privileged: bool, thread: bool) -> u32 {
    let ready = |exc: Exception, enable: u32| {
        scs.shcsr_bit(enable) && exec > exception_priority(exc, scs, nvic)
    };
    let mut bits = 0;
    if !privileged {
        bits |= fpccr::USER;
    }
    if thread {
        bits |= fpccr::THREAD;
    }
    if exec > -1 {
        bits |= fpccr::HFRDY;
    }
    if ready(Exception::BusFault, shcsr::BUSFAULTENA) {
        bits |= fpccr::BFRDY;
    }
    if ready(Exception::MemManage, shcsr::MEMFAULTENA) {
        bits |= fpccr::MMRDY;
    }
    if ready(Exception::UsageFault, shcsr::USGFAULTENA) {
        bits |= fpccr::UFRDY;
    }
    bits
}

/// Record the lazy save of the FP area at `fpcar` (ARMv8-M `UpdateFPCCR`
/// with `applySpLim`): SPLIMVIOL when the area starts below the limit of
/// its stack, so `PreserveFPState` will not write it.
fn record_lazy_fp(scs: &mut Scs, fpcar: u32, (bits, limit): (u32, u32)) {
    let splimviol = if fpcar < limit { fpccr::SPLIMVIOL } else { 0 };
    scs.activate_lazy_fp(fpcar, bits | splimviol);
}

/// What a lazy-FP-save fault ([`deliver_lazy_fp_fault`]) left the FP
/// instruction that triggered the save to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LazyFpOutcome {
    /// The fault (or the HardFault it escalated to) preempts: it was pended
    /// (HardFault, which has no modelled pending state, was entered at
    /// once) and the instruction is abandoned with FPCCR.LSPACT still set,
    /// so it retries the save when it runs again.
    Terminated,
    /// The fault cannot preempt yet and stays pended; LSPACT was cleared
    /// and the instruction runs (on its next execution) without the save.
    Continue,
}

/// Deliver a fault raised by lazy FP state preservation (ARMv8-M
/// `TakePreserveFPException`). The CFSR cause is latched; the fault
/// escalates to HardFault (HFSR.FORCED) when its FPCCR.*RDY capture bit
/// (BFRDY / UFRDY) is clear — the decision belongs to the context that
/// owns the FP state, not the current priority. If the resulting exception
/// is enabled and can preempt the current execution priority it is pended
/// and the instruction terminated ([`LazyFpOutcome::Terminated`]);
/// otherwise a HardFault with FPCCR.HFRDY clear means lockup, and any
/// other fault stays pended for later with LSPACT cleared
/// ([`LazyFpOutcome::Continue`]). A HardFault that cannot be taken now
/// also locks up when HFRDY is set: HardFault has no modelled pending
/// state.
pub fn deliver_lazy_fp_fault<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &mut Scs,
    cause: FaultCause,
) -> Result<LazyFpOutcome, Lockup> {
    scs.latch_cfsr(cause.cfsr_bits());
    let captured = scs.fpccr();
    let primary = cause.primary_exception();
    let rdy = match primary {
        Exception::BusFault => fpccr::BFRDY,
        Exception::MemManage => fpccr::MMRDY,
        _ => fpccr::UFRDY,
    };
    let escalated = captured & rdy == 0;
    let target = if escalated {
        Exception::HardFault
    } else {
        primary
    };
    let exec = execution_priority(state, scs, nvic);
    let take_now = handler_enabled(scs, target) && exception_priority(target, scs, nvic) < exec;
    // Only a HardFault that cannot be taken locks up; a ready, enabled
    // fault blocked by the current priority is pended whatever HFRDY says.
    if !take_now && target == Exception::HardFault && captured & fpccr::HFRDY == 0 {
        return Err(lockup(core, state, scs, cause));
    }
    if escalated {
        scs.latch_hfsr(hfsr::FORCED);
    }
    if take_now {
        if target == Exception::HardFault {
            take_exception(core, state, bus, ctx, nvic, scs, target)?;
        } else {
            set_pending(scs, nvic, target);
        }
        return Ok(LazyFpOutcome::Terminated);
    }
    if !set_pending(scs, nvic, target) {
        return Err(lockup(core, state, scs, cause));
    }
    scs.set_lspact(false);
    Ok(LazyFpOutcome::Continue)
}

/// True when the emulator attributes bus error `error` to the firmware:
/// an unmapped access to an address where RP2350 has no bus slave
/// ([`address_has_no_slave`]). Anything else (`ReadOnly`, or an address
/// silicon would answer but the emulator does not model) is an emulator
/// gap and must stop the emulator instead of becoming a firmware-visible
/// BusFault. Applied alike to data accesses ([`classify`]), exception
/// stacking and exception unstacking.
pub fn bus_error_is_architectural(error: &BusError) -> bool {
    match *error {
        BusError::Unmapped { address } => address_has_no_slave(address),
        // Access-policy denials (MPU, privileged-only registers) are
        // always the firmware's.
        BusError::AccessViolation { .. } | BusError::PrivilegeViolation { .. } => true,
        BusError::Alignment { .. } | BusError::ReadOnly { .. } => false,
    }
}

/// A failed frame push that is delivered as a derived exception: every
/// stack-limit violation, and bus errors the emulator attributes to the
/// firmware ([`bus_error_is_architectural`]).
fn stacking_failure_is_architectural(failure: &StackingFailure) -> bool {
    match failure.fault {
        StackingFault::Limit { .. } => true,
        StackingFault::Bus(ref error) => bus_error_is_architectural(error),
    }
}

fn stacking_cause(original: Exception, failure: &StackingFailure) -> FaultCause {
    match failure.fault {
        StackingFault::Limit { limit } => FaultCause::StackingLimit {
            exception: original.number(),
            limit,
        },
        StackingFault::Bus(BusError::AccessViolation { address }) => FaultCause::StackingMem {
            exception: original.number(),
            address,
        },
        StackingFault::Bus(ref error) => FaultCause::StackingBus {
            exception: original.number(),
            error: error.clone(),
        },
    }
}

/// A failed frame push while entering `original` (ARMv8-M
/// DerivedLateArrival, simplified): latch STKERR / STKOF, escalate the
/// derived fault against the pre-entry execution priority `exec`, then
/// enter whichever of the derived / original exception ranks higher
/// (priority, then exception number) *without stacking* and leave the
/// other one pending. Leaving HardFault pending is impossible (no pending
/// state is modelled) and locks up — e.g. HardFault's own stacking failing
/// with BusFault disabled.
#[allow(clippy::too_many_arguments)]
fn derived_stacking_fault<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &mut Scs,
    exec: i16,
    original: Exception,
    original_vector: u32,
    failure: StackingFailure,
) -> Result<Exception, Lockup> {
    let cause = stacking_cause(original, &failure);
    scs.latch_cfsr(cause.cfsr_bits());
    let Some(derived) = escalate(scs, nvic, cause.primary_exception(), exec) else {
        return Err(lockup(core, state, scs, cause));
    };
    let rank = |e: Exception, scs: &Scs| (exception_priority(e, scs, nvic), e.number());
    let (enter, pend) = if rank(derived, scs) < rank(original, scs) {
        (derived, original)
    } else {
        (original, derived)
    };
    if !set_pending(scs, nvic, pend) {
        return Err(lockup(core, state, scs, cause));
    }
    let (enter, vector) = if enter == original {
        (original, original_vector)
    } else {
        fetch_vector(core, state, bus, ctx, scs, enter, exec)?
    };
    enter_after_failed_stacking(state, &failure, enter.number(), vector);
    activate(scs, nvic, enter);
    Ok(enter)
}

/// Deliver a synchronous fault / SVC raised by the instruction at
/// `state.pc` (for SVC, `state.pc` already points at the next instruction —
/// see [`CpuError::SvcCall`]). Latches the CFSR cause (and BFAR for a
/// precise data BusFault), then takes the primary exception if it is
/// enabled and can preempt, otherwise escalates to HardFault
/// (HFSR.FORCED), otherwise locks up.
pub fn deliver_sync_fault<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &mut Scs,
    cause: FaultCause,
) -> Result<Exception, Lockup> {
    let exec = execution_priority(state, scs, nvic);
    scs.latch_cfsr(cause.cfsr_bits());
    match cause {
        FaultCause::PreciseBus { address } => scs.latch_bfar(address),
        FaultCause::DAccViol { address } => scs.latch_mmfar(address),
        _ => {}
    }
    let Some(target) = escalate(scs, nvic, cause.primary_exception(), exec) else {
        return Err(lockup(core, state, scs, cause));
    };
    take_exception(core, state, bus, ctx, nvic, scs, target)
}

/// Deliver an unstacking failure (BusFault UNSTKERR) for the exception
/// return `exc_return` whose frame read failed with `error`
/// ([`crate::cpu::exception::exception_return`] committed nothing). As in
/// ARMv8-M ExceptionReturn, the returning exception is deactivated first
/// (active stack popped, NVIC active cleared, FAULTMASK cleared unless the
/// returning exception is NMI); the fault is then escalated against the priority of the
/// context being returned to and taken by tail-chaining: no frame is
/// pushed, the unread frame stays on the stack and the handler's LR is the
/// same `exc_return`.
#[allow(clippy::too_many_arguments)]
pub fn deliver_unstacking_fault<Ctx, B: BusAccessor<Ctx>>(
    core: u32,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &mut Scs,
    exc_return: u32,
    error: BusError,
) -> Result<Exception, Lockup> {
    let returning = scs.pop_active();
    if let Some(n) = returning
        && n >= 16
    {
        nvic.clear_active((n - 16) as u8);
    }
    // FAULTMASK is cleared on return from every exception except NMI.
    if returning != Some(Exception::Nmi.number()) {
        state.faultmask = false;
    }
    let cause = match error {
        BusError::AccessViolation { address } => FaultCause::UnstackingMem {
            exc_return,
            address,
        },
        error => FaultCause::Unstacking { exc_return, error },
    };
    scs.latch_cfsr(cause.cfsr_bits());
    let exec = execution_priority(state, scs, nvic);
    let Some(target) = escalate(scs, nvic, cause.primary_exception(), exec) else {
        return Err(lockup(core, state, scs, cause));
    };
    let (target, vector) = fetch_vector(core, state, bus, ctx, scs, target, exec)?;
    let frame_sp = if exc_return & 4 != 0 {
        state.sp_process()
    } else {
        state.sp_main()
    };
    // The frame stays stacked; read its PC only when observed so plain
    // execution makes no extra bus access.
    let return_pc = if state.observe.is_some() {
        bus.read32(ctx, frame_sp.wrapping_add(24))
            .unwrap_or(state.pc())
    } else {
        state.pc()
    };
    enter_tail_chained(state, target.number(), vector, exc_return, return_pc, false);
    activate(scs, nvic, target);
    Ok(target)
}

/// Whether the execution priority after the active exception returns
/// (deactivated, FAULTMASK cleared unless it is NMI) is negative — the
/// priority an exception return's unstacking is checked at
/// (`MPU_CTRL.HFNMIENA`, [`crate::mpu`]).
pub fn priority_after_return_is_negative(state: &CpuState, scs: &Scs, nvic: &Nvic) -> bool {
    let stack = scs.active_stack();
    let (returning, rest) = match stack.split_last() {
        Some((&n, rest)) => (Some(n), rest),
        None => (None, stack),
    };
    let base = rest
        .iter()
        .filter_map(|&n| Exception::from_number(n))
        .map(|e| scs.group_priority(exception_priority(e, scs, nvic)))
        .min()
        .unwrap_or(THREAD_EXECUTION_PRIORITY as i16);
    let mut mask = mask_of(state);
    if returning != Some(Exception::Nmi.number()) {
        mask.faultmask = false;
    }
    boost_mask(mask, scs, base) < 0
}

/// System exceptions that have a modelled pending state, with that
/// state: NMI (ICSR.PENDNMISET), the SHCSR-pended MemManage / BusFault /
/// UsageFault (only while their SHCSR enable bit is set) and SVCall, and
/// PendSV / SysTick (ICSR.PENDSVSET / PENDSTSET).
fn pending_system_exceptions(scs: &Scs) -> impl Iterator<Item = Exception> + '_ {
    [
        Exception::Nmi,
        Exception::MemManage,
        Exception::BusFault,
        Exception::UsageFault,
        Exception::SvCall,
        Exception::PendSv,
        Exception::SysTick,
    ]
    .into_iter()
    .filter(|&exc| match exc {
        Exception::Nmi => scs.nmi_pending(),
        Exception::PendSv => scs.pendsv_set(),
        Exception::SysTick => scs.pendst_set(),
        other => shcsr_pend_bits(other).is_some_and(|(pended, enable)| {
            scs.shcsr_bit(pended) && enable.is_none_or(|e| scs.shcsr_bit(e))
        }),
    })
}

/// Highest-priority pending exception that can preempt now: NVIC IRQs
/// (pending, enabled, not active) and the pending system exceptions
/// (`pending_system_exceptions`: NMI, SHCSR-pended faults / SVCall,
/// PendSV, SysTick). Candidates are ranked by full priority (group, then
/// subpriority) and then exception number; the winner preempts iff its
/// priority is below the (group-aligned) [`execution_priority`].
pub fn highest_pending(state: &CpuState, scs: &Scs, nvic: &Nvic) -> Option<Exception> {
    let exec = execution_priority(state, scs, nvic);
    let mut best: Option<(i16, u16, Exception)> = None;
    let mut consider = |prio: i16, exc: Exception| {
        let key = (prio, exc.number());
        if prio < exec && best.is_none_or(|(p, n, _)| key < (p, n)) {
            best = Some((prio, exc.number(), exc));
        }
    };
    for exc in pending_system_exceptions(scs) {
        consider(exception_priority(exc, scs, nvic), exc);
    }
    if exec > 0
        && let Some((irq, prio)) = nvic.highest_pending_irq_below(exec)
    {
        consider(prio as i16, Exception::Irq(irq));
    }
    best.map(|(_, _, e)| e)
}

/// WFI wakeup test (ARMv8-M B2.1.2 RHRMJ): an *asynchronous* exception
/// (NMI, PendSV, SysTick, IRQ — not a pended SVCall or fault) at a
/// priority that, ignoring PRIMASK, would preempt — i.e. against the
/// execution priority built from the active exceptions, BASEPRI and
/// FAULTMASK with PRIMASK treated as 0. WFE has no such test: it resumes
/// on an event or when [`highest_pending`] is taken.
pub fn has_wfi_wake_event(state: &CpuState, scs: &Scs, nvic: &Nvic) -> bool {
    let mut mask = mask_of(state);
    mask.primask = false;
    let exec = boost_mask(mask, scs, base_priority(scs, nvic));
    let async_sys = (scs.nmi_pending() && -2 < exec)
        || (scs.pendsv_set() && exception_priority(Exception::PendSv, scs, nvic) < exec)
        || (scs.pendst_set() && exception_priority(Exception::SysTick, scs, nvic) < exec);
    async_sys || (exec > 0 && nvic.highest_pending_irq_below(exec).is_some())
}

/// ICSR fields that need the NVIC (ARMv8-M D1.2 ICSR): VECTPENDING = the
/// highest-priority pending and enabled exception (NMI, SHCSR-pended
/// faults / SVCall, PendSV, SysTick, enabled IRQs — ranked by priority,
/// then exception number) and ISRPENDING = any external interrupt pending
/// in the NVIC (enabled or not). ISRPREEMPT stays 0 (Debug state only).
/// OR-ed onto [`Scs::read`] by the CPU bus.
///
/// VECTPENDING "includes the effect of the BASEPRI and FAULTMASK
/// registers, but not any effect of the PRIMASK register" (Arm Cortex-M
/// Devices Generic User Guides, ICSR; ARMv7-M ARM B3.2.4): a candidate
/// whose group priority is not below the BASEPRI / FAULTMASK boost level
/// is filtered out. The active-exception priority is *not* applied — a
/// pending exception that cannot preempt the running handler still shows.
pub fn icsr_status(scs: &Scs, nvic: &Nvic, mut mask: IrqMask) -> u32 {
    mask.primask = false;
    let level = boost_mask(mask, scs, THREAD_EXECUTION_PRIORITY as i16);
    let visible = |prio: i16| scs.group_priority(prio) < level;
    let mut best: Option<(i16, u16)> = None;
    for exc in pending_system_exceptions(scs) {
        let prio = exception_priority(exc, scs, nvic);
        let key = (prio, exc.number());
        if visible(prio) && best.is_none_or(|b| key < b) {
            best = Some(key);
        }
    }
    // The NVIC winner has the lowest priority value of all pending enabled
    // IRQs, so if it is masked every other IRQ is too.
    if let Some((irq, prio)) = nvic.highest_pending_enabled_irq() {
        let key = (prio as i16, Exception::Irq(irq).number());
        if visible(prio as i16) && best.is_none_or(|b| key < b) {
            best = Some(key);
        }
    }
    let mut v =
        best.map_or(0, |(_, n)| (n as u32) << icsr::VECTPENDING_SHIFT) & icsr::VECTPENDING_MASK;
    if nvic.any_pending() {
        v |= icsr::ISRPENDING;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::exception::{EXC_RETURN_HANDLER_MSP, EXC_RETURN_THREAD_MSP};
    use crate::cpu::state::{ExecMode, Registers};
    use mimop_core::bus::MockBus;

    const VTOR: u32 = 0x2000_0000;
    const SP: u32 = 0x2004_0000;
    const PC: u32 = 0x2000_1000;

    fn handler(exc: u16) -> u32 {
        0x2000_2000 + (exc as u32) * 0x10
    }

    /// Bus with a full vector table (every handler odd = Thumb), core in
    /// Thread mode at PC, SP = SP.
    fn setup() -> (CpuState, MockBus, Nvic, Scs) {
        // SRAM-sized so a frame crossing its end hits an address with no
        // slave on RP2350 (an architectural bus error, see
        // `address_has_no_slave`).
        let mut bus = MockBus::new(0x2000_0000, 0x8_2000);
        for n in 1..64u16 {
            bus.load(VTOR + 4 * n as u32, &(handler(n) | 1).to_le_bytes());
        }
        let state = CpuState {
            reg: {
                let mut reg = Registers::default();
                reg.set_sp_main(SP);
                reg.set_lr(0x1234_5679);
                reg.set_pc(PC);
                reg
            },
            ..Default::default()
        };
        let mut scs = Scs::new();
        scs.write(0xD08, VTOR);
        (state, bus, Nvic::new(), scs)
    }

    fn stacked(bus: &mut MockBus, sp: u32, word: u32) -> u32 {
        bus.read32(&(), sp + 4 * word).unwrap()
    }

    #[test]
    fn exception_numbers_round_trip() {
        for e in [
            Exception::Nmi,
            Exception::HardFault,
            Exception::MemManage,
            Exception::BusFault,
            Exception::UsageFault,
            Exception::SvCall,
            Exception::DebugMonitor,
            Exception::PendSv,
            Exception::SysTick,
            Exception::Irq(0),
            Exception::Irq(51),
        ] {
            assert_eq!(Exception::from_number(e.number()), Some(e));
        }
        for reserved in [0u16, 1, 7, 8, 9, 10, 13] {
            assert_eq!(Exception::from_number(reserved), None);
        }
    }

    #[test]
    fn fixed_and_configurable_priorities() {
        let (_, _, mut nvic, mut scs) = setup();
        scs.write(0xD18, 0x0030_2010); // MemManage=1 BusFault=2 UsageFault=3
        scs.write(0xD1C, 0x4000_0000); // SVCall=4
        nvic.write_reg(0x400, 0x0000_0050); // IRQ0 = 5
        assert_eq!(exception_priority(Exception::Nmi, &scs, &nvic), -2);
        assert_eq!(exception_priority(Exception::HardFault, &scs, &nvic), -1);
        assert_eq!(exception_priority(Exception::MemManage, &scs, &nvic), 1);
        assert_eq!(exception_priority(Exception::BusFault, &scs, &nvic), 2);
        assert_eq!(exception_priority(Exception::UsageFault, &scs, &nvic), 3);
        assert_eq!(exception_priority(Exception::SvCall, &scs, &nvic), 4);
        assert_eq!(exception_priority(Exception::Irq(0), &scs, &nvic), 5);
    }

    #[test]
    fn execution_priority_tracks_active_stack_and_masks() {
        let (mut state, _, nvic, mut scs) = setup();
        scs.write(0xD1C, 0x8000_0000); // SVCall = 8
        assert_eq!(
            execution_priority(&state, &scs, &nvic),
            THREAD_EXECUTION_PRIORITY as i16
        );
        scs.push_active(11);
        assert_eq!(execution_priority(&state, &scs, &nvic), 8);
        state.basepri = 0x40;
        assert_eq!(execution_priority(&state, &scs, &nvic), 4);
        state.primask = true;
        assert_eq!(execution_priority(&state, &scs, &nvic), 0);
        state.faultmask = true;
        assert_eq!(execution_priority(&state, &scs, &nvic), -1);
        scs.push_active(3);
        state.faultmask = false;
        state.primask = false;
        state.basepri = 0;
        assert_eq!(execution_priority(&state, &scs, &nvic), -1);
    }

    #[test]
    fn classify_splits_architectural_faults_from_emulator_stops() {
        assert_eq!(
            classify(&CpuError::UndefinedInstruction { halfword: 0xDE00 }),
            Some(FaultCause::UndefInstr)
        );
        assert_eq!(
            classify(&CpuError::InvalidState { target: 0x100 }),
            Some(FaultCause::InvState)
        );
        assert_eq!(classify(&CpuError::NoCoprocessor), Some(FaultCause::NoCp));
        assert_eq!(
            classify(&CpuError::SvcCall { imm8: 3 }),
            Some(FaultCause::Svc)
        );
        assert_eq!(classify(&CpuError::Breakpoint { imm8: 0 }), None);
        assert_eq!(
            classify(&CpuError::BusError(BusError::Unmapped { address: 0 })),
            None
        );
        assert_eq!(
            classify(&CpuError::DecodeError(
                crate::cpu::decode::DecodeError::Need32BitHalfword
            )),
            None
        );
        assert_eq!(
            classify(&CpuError::Unimplemented(
                crate::cpu::decode::DecodedInsn::Nop
            )),
            None
        );
        assert_eq!(
            classify(&CpuError::UnmodelledInstruction {
                hw1: 0xFA90,
                hw2: 0xF000
            }),
            None
        );
    }

    #[test]
    fn enabled_usage_fault_is_taken_directly() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        state.r[0] = 0xAAAA_0000;
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap();
        assert_eq!(taken, Exception::UsageFault);
        assert_eq!(state.pc(), handler(6));
        assert!(state.epsr_t);
        assert_eq!(state.mode(), ExecMode::Handler);
        assert_eq!(state.exception_number, 6);
        assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP);
        let sp = state.sp_main();
        assert_eq!(sp, SP - 32);
        assert_eq!(stacked(&mut bus, sp, 0), 0xAAAA_0000);
        assert_eq!(stacked(&mut bus, sp, 5), 0x1234_5679);
        assert_eq!(stacked(&mut bus, sp, 6), PC, "stacked PC = faulting insn");
        assert_eq!(stacked(&mut bus, sp, 7) & (1 << 24), 1 << 24, "T bit");
        assert_eq!(scs.cfsr(), cfsr::UNDEFINSTR);
        assert_eq!(scs.hfsr(), 0);
        assert_eq!(scs.vectactive(), 6);
        assert!(scs.shcsr() & shcsr::USGFAULTACT != 0);
    }

    #[test]
    fn disabled_usage_fault_escalates_to_hardfault_keeping_cfsr() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::NoCp,
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(state.pc(), handler(3));
        assert_eq!(state.exception_number, 3);
        assert_eq!(scs.cfsr(), cfsr::NOCP);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        assert!(scs.shcsr() & shcsr::HARDFAULTACT != 0);
        assert!(scs.shcsr() & shcsr::USGFAULTACT == 0);
    }

    #[test]
    fn usage_fault_that_cannot_preempt_escalates() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        scs.write(0xD18, 0x0080_0000); // UsageFault = 8
        // Already in an IRQ handler at priority 4.
        nvic.write_reg(0x400, 0x40);
        scs.push_active(16);
        nvic.set_active(0);
        state.set_mode(ExecMode::Handler);
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::InvState,
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(state.lr(), EXC_RETURN_HANDLER_MSP);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        assert_eq!(scs.cfsr(), cfsr::INVSTATE);
        assert_eq!(scs.active_stack(), &[16, 3]);
    }

    #[test]
    fn primask_escalates_usage_fault_to_hardfault() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        state.primask = true;
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
    }

    #[test]
    fn faultmask_turns_a_fault_into_lockup() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        state.faultmask = true;
        let before_sp = state.sp_main();
        let err = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap_err();
        assert_eq!(
            err,
            Lockup {
                core: 0,
                active_exception: 0,
                cause: FaultCause::UndefInstr,
                pc: PC,
            }
        );
        assert_eq!(state.sp_main(), before_sp, "nothing stacked");
        assert_eq!(scs.cfsr(), cfsr::UNDEFINSTR, "cause still latched");
    }

    #[test]
    fn fault_inside_hardfault_locks_up() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.push_active(3);
        state.set_mode(ExecMode::Handler);
        let err = deliver_sync_fault(
            1,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::InvState,
        )
        .unwrap_err();
        assert_eq!(err.core, 1);
        assert_eq!(err.active_exception, 3);
        assert_eq!(err.cause, FaultCause::InvState);
        assert!(err.to_string().contains("lockup"), "{err}");
        assert!(err.to_string().contains("HardFault"), "{err}");
    }

    #[test]
    fn svc_uses_shpr2_priority_and_escalates_when_insufficient() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD1C, 0x4000_0000); // SVCall = 4
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::Svc,
        )
        .unwrap();
        assert_eq!(taken, Exception::SvCall);
        assert_eq!(scs.cfsr(), 0);
        // SVC again from within the SVCall handler (priority 4 == 4): cannot
        // preempt itself → HardFault FORCED.
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::Svc,
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        assert_eq!(scs.active_stack(), &[11, 3]);
    }

    #[test]
    fn even_vector_enters_with_t_clear() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        bus.load(VTOR + 4 * 3, &0x2000_3000u32.to_le_bytes());
        deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap();
        assert_eq!(state.pc(), 0x2000_3000);
        assert!(!state.epsr_t, "EPSR.T follows vector bit 0");
    }

    #[test]
    fn vector_fetch_failure_falls_back_to_hardfault_with_vecttbl() {
        let (mut state, _, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        // A bus that ends right after the HardFault slot: the UsageFault
        // slot (VTOR + 24) is unmapped, HardFault's (VTOR + 12) is not.
        let vtor = 0x2004_1F80;
        scs.write(0xD08, vtor);
        let mut small = MockBus::new(0x2000_0000, (vtor + 16 - 0x2000_0000) as usize);
        small.load(vtor + 12, &(handler(3) | 1).to_le_bytes());
        state.set_sp_main(vtor - 0x100);
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut small,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(scs.hfsr(), hfsr::VECTTBL);
        assert_eq!(state.pc(), handler(3));
    }

    #[test]
    fn hardfault_stacking_failure_with_busfault_disabled_locks_up_without_committing() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        state.set_sp_main(0x3000_0000); // no slave
        let err = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap_err();
        assert!(matches!(
            err.cause,
            FaultCause::StackingBus { exception: 3, .. }
        ));
        assert_eq!(state.pc(), PC);
        assert_eq!(state.sp_main(), 0x3000_0000);
        assert_eq!(state.mode(), ExecMode::Thread);
        assert!(scs.active_stack().is_empty());
        assert_eq!(scs.cfsr(), cfsr::UNDEFINSTR | cfsr::STKERR);
    }

    // ----- fault step F2 -----------------------------------------------

    #[test]
    fn classify_maps_f2_errors() {
        use mimop_core::bus::AccessWidth;
        let unmapped = |address| BusError::Unmapped { address };
        assert_eq!(
            classify(&CpuError::BusError(BusError::Alignment {
                address: 0x2000_0002,
                width: AccessWidth::Word
            })),
            Some(FaultCause::Unaligned {
                address: 0x2000_0002
            })
        );
        assert_eq!(
            classify(&CpuError::BusError(unmapped(0x3000_0000))),
            Some(FaultCause::PreciseBus {
                address: 0x3000_0000
            })
        );
        assert_eq!(
            classify(&CpuError::FetchError(unmapped(0x2008_2000))),
            Some(FaultCause::InstrBus {
                address: 0x2008_2000
            })
        );
        // Silicon answers there; the emulator just has no model: halt.
        for addr in [0x400a_0000, 0x1040_0000, 0xD002_0000, 0x4008_0000] {
            assert_eq!(
                classify(&CpuError::BusError(unmapped(addr))),
                None,
                "{addr:#x}"
            );
            assert_eq!(
                classify(&CpuError::FetchError(unmapped(addr))),
                None,
                "{addr:#x}"
            );
        }
        assert_eq!(
            classify(&CpuError::BusError(BusError::ReadOnly { address: 0 })),
            None
        );
        assert_eq!(
            classify(&CpuError::DivideByZero),
            Some(FaultCause::DivByZero)
        );
        assert_eq!(
            classify(&CpuError::StackLimit {
                sp: 0x2000_0FF8,
                limit: 0x2000_1000
            }),
            Some(FaultCause::StackOverflow {
                sp: 0x2000_0FF8,
                limit: 0x2000_1000
            })
        );
    }

    #[test]
    fn rp2350_address_map_edges() {
        for (addr, no_slave) in [
            (0x0000_7FFF, false),
            (0x0000_8000, true),
            (0x0FFF_FFFF, true),
            (0x1000_0000, false),
            (0x1FFF_FFFF, false),
            (0x2008_1FFF, false),
            (0x2008_2000, true),
            (0x3000_0000, true),
            (0x3FFF_FFFF, true),
            (0x4000_0000, false),
            (0x5FFF_FFFF, false),
            (0x6000_0000, true),
            (0xCFFF_FFFF, true),
            (0xD000_0000, false),
            (0xE000_ED28, false),
            (0xFFFF_FFFF, false),
        ] {
            assert_eq!(address_has_no_slave(addr), no_slave, "{addr:#x}");
        }
    }

    #[test]
    fn precise_busfault_is_taken_with_bfar_when_enabled() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::PreciseBus {
                address: 0x3000_0010,
            },
        )
        .unwrap();
        assert_eq!(taken, Exception::BusFault);
        assert_eq!(state.pc(), handler(5));
        assert_eq!(scs.cfsr(), cfsr::PRECISERR | cfsr::BFARVALID);
        assert_eq!(scs.bfar(), 0x3000_0010);
        assert_eq!(scs.hfsr(), 0);
        assert!(scs.shcsr() & shcsr::BUSFAULTACT != 0);
        assert_eq!(stacked(&mut bus, state.sp_main(), 6), PC);
    }

    #[test]
    fn disabled_busfault_escalates_keeping_bfar() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::PreciseBus {
                address: 0x6000_0000,
            },
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        assert_eq!(scs.cfsr(), cfsr::PRECISERR | cfsr::BFARVALID);
        assert_eq!(scs.bfar(), 0x6000_0000);
    }

    #[test]
    fn busfault_that_cannot_preempt_escalates() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        scs.write(0xD18, 0x0000_8000); // BusFault = 8
        state.basepri = 0x40;
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::InstrBus {
                address: 0x3000_0000,
            },
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(scs.cfsr(), cfsr::IBUSERR, "IBUSERR has no BFAR");
        assert_eq!(scs.hfsr(), hfsr::FORCED);
    }

    #[test]
    fn f2_usage_fault_causes_latch_their_ufsr_bits() {
        for (cause, bit) in [
            (
                FaultCause::Unaligned {
                    address: 0x2000_0001,
                },
                cfsr::UNALIGNED,
            ),
            (FaultCause::DivByZero, cfsr::DIVBYZERO),
            (
                FaultCause::StackOverflow {
                    sp: 0x2003_FFF8,
                    limit: 0x2004_0000,
                },
                cfsr::STKOF,
            ),
        ] {
            let (mut state, mut bus, mut nvic, mut scs) = setup();
            scs.write(0xD24, shcsr::USGFAULTENA);
            let taken = deliver_sync_fault(
                0,
                &mut state,
                &mut bus,
                &(),
                &mut nvic,
                &mut scs,
                cause.clone(),
            )
            .unwrap();
            assert_eq!(taken, Exception::UsageFault, "{cause}");
            assert_eq!(scs.cfsr(), bit, "{cause}");
        }
    }

    /// Bus with the vector table at VTOR and memory ending at
    /// `0x2004_2000`; an SP just above that makes the top frame words
    /// unmapped while the lower ones are mapped.
    const MEM_END: u32 = 0x2008_2000;

    #[test]
    fn irq_stacking_bus_error_takes_busfault_and_leaves_the_irq_pending() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        nvic.write_reg(0x100, 1);
        nvic.write_reg(0x400, 0x80); // IRQ0 = 8, BusFault = 0
        nvic.set_pending(0);
        state.set_sp_main(MEM_END + 8); // frame = MEM_END - 24 .. MEM_END + 8
        let taken = take_exception(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            Exception::Irq(0),
        )
        .unwrap();
        assert_eq!(taken, Exception::BusFault);
        assert_eq!(scs.cfsr(), cfsr::STKERR, "no BFARVALID for STKERR");
        assert_eq!(scs.hfsr(), 0);
        assert!(nvic.is_pending(0), "the original IRQ stays pending");
        assert!(!nvic.is_active(0));
        assert_eq!(scs.active_stack(), &[5]);
        assert_eq!(state.pc(), handler(5));
        assert_eq!(state.mode(), ExecMode::Handler);
        assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP);
        assert_eq!(state.sp_main(), MEM_END - 24, "frame allocated");
        for a in (MEM_END - 24..MEM_END).step_by(4) {
            assert_eq!(bus.peek_u32(a), 0, "no frame word written at {a:#x}");
        }
    }

    #[test]
    fn stacking_error_with_low_priority_busfault_enters_the_original_and_pends_busfault() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        scs.write(0xD18, 0x0000_F000); // BusFault = 15
        nvic.write_reg(0x100, 1);
        nvic.set_pending(0); // IRQ0 = 0
        state.set_sp_main(MEM_END + 8);
        let taken = take_exception(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            Exception::Irq(0),
        )
        .unwrap();
        assert_eq!(taken, Exception::Irq(0));
        assert!(nvic.is_active(0));
        assert!(!nvic.is_pending(0));
        assert!(
            scs.shcsr_bit(shcsr::BUSFAULTPENDED),
            "derived BusFault pended"
        );
        assert_eq!(state.pc(), handler(16));
        assert_eq!(scs.cfsr(), cfsr::STKERR);
        // BusFault (15) cannot preempt IRQ0 (0); after it returns it can.
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
    }

    #[test]
    fn extended_frame_stacking_error_in_the_fp_area_writes_nothing() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        nvic.write_reg(0x100, 1);
        nvic.write_reg(0x400, 0x80); // IRQ0 = 8, BusFault = 0
        nvic.set_pending(0);
        scs.write(crate::scs::OFFSET_FPCCR, fpccr::ASPEN); // eager (LSPEN = 0)
        state.set_control_bits(0x04); // FPCA: 104-byte extended frame
        state.set_sp_main(MEM_END + 0x40); // only the FP words cross MEM_END
        let taken = take_exception(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            Exception::Irq(0),
        )
        .unwrap();
        assert_eq!(taken, Exception::BusFault);
        assert_eq!(scs.cfsr(), cfsr::STKERR);
        assert!(nvic.is_pending(0));
        assert_eq!(state.sp_main(), MEM_END - 0x28, "extended frame allocated");
        assert_eq!(state.lr(), 0xFFFF_FFE9, "EXC_RETURN keeps FType = 0");
        for a in (MEM_END - 0x28..MEM_END).step_by(4) {
            assert_eq!(bus.peek_u32(a), 0, "no frame word written at {a:#x}");
        }
    }

    #[test]
    fn extended_frame_below_msplim_is_a_derived_stkof() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        state.set_control_bits(0x04);
        state.msplim = SP - 64; // a basic frame fits, the extended one not
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::Svc,
        )
        .unwrap();
        assert_eq!(taken, Exception::UsageFault);
        assert_eq!(scs.cfsr(), cfsr::STKOF);
        assert_eq!(state.sp_main(), SP - 64, "SP set to the limit");
        for a in (SP - 104..SP).step_by(4) {
            assert_eq!(bus.peek_u32(a), 0, "nothing stacked at {a:#x}");
        }
    }

    #[test]
    fn stacking_error_at_an_address_silicon_answers_halts_without_delivery() {
        // XIP (0x1xxx_xxxx) has a slave on RP2350: a stacking error there is
        // an emulator gap, reported like the F1 stacking stop (Lockup with
        // the stacking cause) with no CFSR bit and nothing committed.
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        nvic.write_reg(0x100, 1);
        nvic.set_pending(0);
        state.set_sp_main(0x1000_0100);
        let err = take_exception(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            Exception::Irq(0),
        )
        .unwrap_err();
        assert!(matches!(
            err.cause,
            FaultCause::StackingBus { exception: 16, .. }
        ));
        assert_eq!(scs.cfsr(), 0, "no STKERR for an emulator gap");
        assert!(nvic.is_pending(0));
        assert_eq!(state.sp_main(), 0x1000_0100);
        assert_eq!(state.pc(), PC);
        assert!(scs.active_stack().is_empty());
    }

    #[test]
    fn frame_below_msplim_is_a_derived_stkof_with_sp_at_the_limit() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        state.msplim = SP - 16;
        state.r[0] = 0xAAAA_0000;
        // SVC (priority 0) from Thread: its frame (SP - 32) violates MSPLIM.
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::Svc,
        )
        .unwrap();
        assert_eq!(
            taken,
            Exception::UsageFault,
            "UsageFault(6) outranks SVCall(11)"
        );
        assert_eq!(scs.cfsr(), cfsr::STKOF);
        assert!(scs.shcsr_bit(shcsr::SVCALLPENDED), "SVCall left pending");
        assert_eq!(state.sp_main(), SP - 16, "SP set to the limit");
        assert_eq!(state.pc(), handler(6));
        for a in (SP - 32..SP).step_by(4) {
            assert_eq!(bus.peek_u32(a), 0, "nothing stacked at {a:#x}");
        }
    }

    #[test]
    fn psp_frame_uses_psplim() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        state.set_control(0x02); // Thread on PSP
        state.set_sp_process(0x2003_0000);
        state.psplim = 0x2003_0000;
        state.msplim = 0x2004_0000; // not consulted for a PSP frame
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        );
        // UsageFault disabled → HardFault FORCED; the HardFault frame on
        // PSP violates PSPLIM → derived UsageFault (disabled) → HardFault,
        // which cannot be left pending → lockup.
        let err = taken.unwrap_err();
        assert!(matches!(
            err.cause,
            FaultCause::StackingLimit {
                exception: 3,
                limit: 0x2003_0000
            }
        ));
        assert_eq!(scs.cfsr(), cfsr::UNDEFINSTR | cfsr::STKOF);
        assert_eq!(state.sp_process(), 0x2003_0000, "nothing committed");
        let _ = bus;
    }

    #[test]
    fn unstacking_failure_tail_chains_into_hardfault_with_unstkerr() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 1);
        nvic.set_pending(0);
        take_exception(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            Exception::Irq(0),
        )
        .unwrap();
        // The handler moved MSP onto unmapped memory before returning.
        state.set_sp_main(0x3000_0000);
        state.faultmask = true;
        let exc_return = state.lr();
        let err = crate::cpu::exception::exception_return(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            exc_return,
            true,
        )
        .unwrap_err();
        assert_eq!(state.sp_main(), 0x3000_0000, "nothing unstacked");
        let taken = deliver_unstacking_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            exc_return,
            err,
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(scs.cfsr(), cfsr::UNSTKERR);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        assert_eq!(
            scs.active_stack(),
            &[3],
            "IRQ0 deactivated, HardFault active"
        );
        assert!(!nvic.is_active(0));
        assert!(!state.faultmask, "the return cleared FAULTMASK");
        assert_eq!(state.lr(), exc_return, "tail-chained: same EXC_RETURN");
        assert_eq!(state.sp_main(), 0x3000_0000, "frame left in place");
        assert_eq!(state.pc(), handler(3));
        assert_eq!(state.exception_number, 3);
    }

    #[test]
    fn unstacking_failure_with_busfault_enabled_takes_busfault() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        scs.push_active(11);
        state.set_mode(ExecMode::Handler);
        state.exception_number = 11;
        let taken = deliver_unstacking_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            EXC_RETURN_THREAD_MSP,
            BusError::Unmapped {
                address: 0x3000_0000,
            },
        )
        .unwrap();
        assert_eq!(taken, Exception::BusFault);
        assert_eq!(scs.active_stack(), &[5]);
        assert_eq!(scs.cfsr(), cfsr::UNSTKERR);
        assert_eq!(scs.hfsr(), 0);
    }

    #[test]
    fn unstacking_failure_inside_hardfault_locks_up() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.push_active(3);
        scs.push_active(16);
        nvic.set_active(0);
        state.set_mode(ExecMode::Handler);
        let err = deliver_unstacking_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            EXC_RETURN_HANDLER_MSP,
            BusError::Unmapped {
                address: 0x3000_0000,
            },
        )
        .unwrap_err();
        assert!(matches!(err.cause, FaultCause::Unstacking { .. }));
        assert_eq!(err.active_exception, 3);
        assert!(err.to_string().contains("UNSTKERR"), "{err}");
    }

    #[test]
    fn pended_svcall_is_arbitrated_against_irqs() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD1C, 0x4000_0000); // SVCall = 4
        nvic.write_reg(0x100, 1); // enable IRQ0
        nvic.write_reg(0x400, 0x20); // IRQ0 = 2
        nvic.set_pending(0);
        scs.set_shcsr_bit(shcsr::SVCALLPENDED, true);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(0))
        );
        let e = take_exception(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            Exception::Irq(0),
        )
        .unwrap();
        assert_eq!(e, Exception::Irq(0));
        // IRQ0 (2) active: SVCall (4) cannot preempt.
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        scs.pop_active();
        nvic.clear_active(0);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::SvCall)
        );
        take_exception(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            Exception::SvCall,
        )
        .unwrap();
        assert!(!scs.shcsr_bit(shcsr::SVCALLPENDED), "entry clears PENDED");
        // A pended UsageFault is only taken while enabled.
        let (state, _, nvic, mut scs) = setup();
        scs.set_shcsr_bit(shcsr::USGFAULTPENDED, true);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        scs.set_shcsr_bit(shcsr::USGFAULTENA, true);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::UsageFault)
        );
    }

    #[test]
    fn shcsr_pended_system_exception_requires_enable_and_preemption() {
        let (state, _, _, mut scs) = setup();
        let nvic = Nvic::new();
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        scs.set_shcsr_bit(shcsr::SVCALLPENDED, true);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::SvCall)
        );
        // Not above the active-exception priority: no preemption.
        scs.write(0xD1C, 0x4000_0000); // SVCall priority 0x40
        scs.push_active(11);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        scs.pop_active();
        scs.set_shcsr_bit(shcsr::SVCALLPENDED, false);
        // A pended UsageFault can only preempt while enabled.
        scs.set_shcsr_bit(shcsr::USGFAULTPENDED, true);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        scs.set_shcsr_bit(shcsr::USGFAULTENA, true);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::UsageFault)
        );
    }

    #[test]
    fn disabled_pending_irq_cannot_preempt_or_wake_wfi() {
        let (state, _, mut nvic, mut scs) = setup();
        scs.write(0xD10, 1 << 4);
        assert_eq!(scs.read(0xD10), 1 << 4);
        nvic.set_pending(25);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        assert!(!has_wfi_wake_event(&state, &scs, &nvic));
        nvic.write_reg(0x100, 1 << 25);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(25))
        );
        assert!(has_wfi_wake_event(&state, &scs, &nvic));
    }

    #[test]
    fn hardfault_blocks_irq_dispatch_and_wfi_wake() {
        let (mut state, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 1);
        nvic.set_pending(0);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(0))
        );
        state.primask = true;
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        assert!(
            has_wfi_wake_event(&state, &scs, &nvic),
            "PRIMASK does not block wake"
        );
        state.primask = false;
        scs.push_active(3);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        assert!(!has_wfi_wake_event(&state, &scs, &nvic));
    }

    // --- Fault step F3: NMI / PendSV / SysTick / IACCVIOL / PRIGROUP ---

    fn take(
        state: &mut CpuState,
        bus: &mut MockBus,
        nvic: &mut Nvic,
        scs: &mut Scs,
        exc: Exception,
    ) -> Exception {
        take_exception(0, state, bus, &(), nvic, scs, exc).unwrap()
    }

    #[test]
    fn nmi_preempts_primask_faultmask_and_hardfault() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        state.primask = true;
        state.faultmask = true;
        scs.push_active(3); // in HardFault
        scs.set_nmi_pending(true);
        assert_eq!(highest_pending(&state, &scs, &nvic), Some(Exception::Nmi));
        assert!(has_wfi_wake_event(&state, &scs, &nvic));
        assert_eq!(
            take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::Nmi),
            Exception::Nmi
        );
        assert!(!scs.nmi_pending(), "entry clears PENDNMISET");
        assert_eq!(state.pc(), handler(2));
        assert_eq!(scs.vectactive(), 2);
        assert!(scs.shcsr() & shcsr::NMIACT != 0);
        assert_eq!(execution_priority(&state, &scs, &nvic), -2);
        // NMI cannot preempt itself.
        scs.set_nmi_pending(true);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        assert!(!has_wfi_wake_event(&state, &scs, &nvic));
    }

    #[test]
    fn fault_inside_nmi_locks_up_at_minus_two() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        scs.push_active(2);
        state.set_mode(ExecMode::Handler);
        let err = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap_err();
        assert_eq!(err.active_exception, 2);
        assert!(err.to_string().contains("NMI"), "{err}");
        assert_eq!(scs.hfsr(), 0, "no HardFault escalation from NMI");
    }

    #[test]
    fn unstacking_fault_from_nmi_keeps_faultmask() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        scs.push_active(2);
        state.set_mode(ExecMode::Handler);
        state.faultmask = true;
        deliver_unstacking_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            EXC_RETURN_THREAD_MSP,
            BusError::Unmapped {
                address: 0x2008_2000,
            },
        )
        .unwrap_err(); // FAULTMASK still set: BusFault / HardFault blocked
        assert!(state.faultmask, "NMI return does not clear FAULTMASK");
    }

    #[test]
    fn pendsv_and_systick_are_taken_at_shpr3_priority() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD20, 0x4080_0000); // SysTick = 4, PendSV = 8
        scs.write(0xD04, 1 << 28); // PENDSVSET
        scs.write(0xD04, 1 << 26); // PENDSTSET
        assert!(has_wfi_wake_event(&state, &scs, &nvic));
        // SysTick (4) outranks PendSV (8).
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::SysTick)
        );
        take(
            &mut state,
            &mut bus,
            &mut nvic,
            &mut scs,
            Exception::SysTick,
        );
        assert!(!scs.pendst_set(), "entry clears PENDSTSET");
        assert_eq!(state.pc(), handler(15));
        assert!(scs.shcsr() & shcsr::SYSTICKACT != 0);
        // PendSV (8) cannot preempt SysTick (4).
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        scs.pop_active();
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::PendSv)
        );
        take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::PendSv);
        assert!(!scs.pendsv_set());
        assert_eq!(scs.vectactive(), 14);
        assert!(scs.shcsr() & shcsr::PENDSVACT != 0);
        // PRIMASK blocks PendSV / SysTick dispatch but permits WFI wake.
        scs.pop_active();
        state.primask = true;
        scs.write(0xD04, 1 << 28);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        assert!(has_wfi_wake_event(&state, &scs, &nvic));
    }

    #[test]
    fn equal_priority_pendsv_and_systick_tie_break_by_number() {
        let (state, _, nvic, mut scs) = setup();
        scs.write(0xD20, 0xF0F0_0000);
        scs.write(0xD04, (1 << 28) | (1 << 26));
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::PendSv),
            "PendSV (14) before SysTick (15) at equal priority"
        );
    }

    #[test]
    fn prigroup_subpriority_does_not_preempt() {
        let (mut state, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 0b11);
        nvic.write_reg(0x400, 0x0000_2030); // IRQ0 = 3, IRQ1 = 2
        scs.push_active(16); // IRQ0 active (priority 3)
        nvic.set_active(0);
        nvic.set_pending(1);
        // PRIGROUP 0: priority 2 < 3 preempts.
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(1))
        );
        assert!(has_wfi_wake_event(&state, &scs, &nvic));
        // PRIGROUP 4: group = bits [7:5] -> 3 and 2 share group 2.
        scs.write(0xD0C, 0x05FA_0400);
        assert_eq!(execution_priority(&state, &scs, &nvic), 2);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        assert!(!has_wfi_wake_event(&state, &scs, &nvic));
        // Priority 1 is group 0: preempts.
        nvic.write_reg(0x400, 0x0000_1030);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(1))
        );
        // PRIGROUP 7: no group bits, nothing configurable preempts a
        // configurable handler ...
        scs.write(0xD0C, 0x05FA_0700);
        nvic.write_reg(0x400, 0x0000_0030); // IRQ1 = 0
        assert_eq!(execution_priority(&state, &scs, &nvic), 0);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        // ... but Thread mode is still preempted.
        scs.pop_active();
        nvic.clear_active(0);
        state.set_mode(ExecMode::Thread);
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(1))
        );
    }

    #[test]
    fn prigroup_subpriority_orders_pending_selection() {
        let (state, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 0b11);
        nvic.write_reg(0x400, 0x0000_2030); // IRQ0 = 3, IRQ1 = 2
        nvic.set_pending(0);
        nvic.set_pending(1);
        scs.write(0xD0C, 0x05FA_0400); // same group, IRQ1 lower subpriority
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(1))
        );
    }

    #[test]
    fn prigroup_subpriority_ranks_an_irq_against_a_system_exception() {
        // PRIGROUP 5: group = prio[3:2], sub = prio[1:0] (4-bit levels).
        for (irq_prio, expect) in [
            (6u32, Exception::SysTick), // same group 1, SysTick sub 1 < 2
            (5, Exception::SysTick),    // full tie: lower number (15) wins
            (4, Exception::Irq(0)),     // same group, IRQ sub 0 < 1
        ] {
            let (state, _, mut nvic, mut scs) = setup();
            nvic.write_reg(0x100, 1);
            nvic.write_reg(0x400, irq_prio << 4);
            nvic.set_pending(0);
            scs.write(0xD20, 0x5000_0000); // SysTick = 5
            scs.set_pendst(true);
            scs.write(0xD0C, 0x05FA_0500);
            assert_eq!(
                highest_pending(&state, &scs, &nvic),
                Some(expect),
                "IRQ prio {irq_prio}"
            );
        }
    }

    #[test]
    fn basepri_is_reduced_to_its_group_priority() {
        let (mut state, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 1);
        nvic.write_reg(0x400, 0x20); // IRQ0 = 2
        nvic.set_pending(0);
        state.basepri = 0x30; // level 3: blocks >= 3 only
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::Irq(0))
        );
        scs.write(0xD0C, 0x05FA_0400); // BASEPRI group = 2
        assert_eq!(execution_priority(&state, &scs, &nvic), 2);
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
        scs.write(0xD0C, 0x05FA_0700); // BASEPRI group = 0
        assert_eq!(execution_priority(&state, &scs, &nvic), 0);
    }

    #[test]
    fn prigroup_applies_to_fault_escalation() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::USGFAULTENA);
        scs.write(0xD18, 0x0020_0000); // UsageFault = 2
        nvic.write_reg(0x400, 0x30); // IRQ0 = 3
        scs.push_active(16);
        nvic.set_active(0);
        state.set_mode(ExecMode::Handler);
        scs.write(0xD0C, 0x05FA_0400); // 2 and 3 share group 2
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::UndefInstr,
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault, "same group: escalate");
        assert_eq!(scs.hfsr(), hfsr::FORCED);
    }

    #[test]
    fn mpu_denials_classify_by_access_class() {
        let a = 0x2003_0000;
        let denied = BusError::AccessViolation { address: a };
        assert_eq!(
            classify(&CpuError::BusError(denied.clone())),
            Some(FaultCause::DAccViol { address: a })
        );
        assert_eq!(
            classify(&CpuError::LazyFpSave(LazyFpFault::Bus(denied.clone()))),
            Some(FaultCause::LazyFpMem { address: a })
        );
        assert_eq!(
            classify(&CpuError::BusError(BusError::PrivilegeViolation {
                address: 0xE000_ED94
            })),
            Some(FaultCause::PreciseBus {
                address: 0xE000_ED94
            })
        );
        for (cause, bits) in [
            (
                FaultCause::DAccViol { address: a },
                cfsr::DACCVIOL | cfsr::MMARVALID,
            ),
            (
                FaultCause::StackingMem {
                    exception: 15,
                    address: a,
                },
                cfsr::MSTKERR,
            ),
            (
                FaultCause::UnstackingMem {
                    exc_return: 0xFFFF_FFFD,
                    address: a,
                },
                cfsr::MUNSTKERR,
            ),
            (FaultCause::LazyFpMem { address: a }, cfsr::MLSPERR),
        ] {
            assert_eq!(cause.cfsr_bits(), bits, "{cause}");
            assert_eq!(cause.primary_exception(), Exception::MemManage);
        }
        assert!(bus_error_is_architectural(&denied));
    }

    #[test]
    fn daccviol_latches_mmfar() {
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::MEMFAULTENA);
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            FaultCause::DAccViol {
                address: 0x2003_0004,
            },
        )
        .unwrap();
        assert_eq!(taken, Exception::MemManage);
        assert_eq!(scs.cfsr(), cfsr::DACCVIOL | cfsr::MMARVALID);
        assert_eq!(scs.mmfar(), 0x2003_0004);
    }

    #[test]
    fn priority_after_return_drops_the_returning_exception() {
        let (mut state, _bus, nvic, mut scs) = setup();
        scs.push_active(Exception::HardFault.number());
        assert!(!priority_after_return_is_negative(&state, &scs, &nvic));
        scs.push_active(Exception::Nmi.number());
        assert!(priority_after_return_is_negative(&state, &scs, &nvic));
        // FAULTMASK survives only an NMI return.
        let mut scs2 = Scs::new();
        scs2.push_active(Exception::SvCall.number());
        state.faultmask = true;
        assert!(!priority_after_return_is_negative(&state, &scs2, &nvic));
        scs2.push_active(Exception::Nmi.number());
        assert!(priority_after_return_is_negative(&state, &scs2, &nvic));
    }

    #[test]
    fn iaccviol_is_memmanage_or_escalates() {
        assert_eq!(
            classify(&CpuError::FetchError(BusError::AccessViolation {
                address: 0xE000_0000
            })),
            Some(FaultCause::IAccViol {
                address: 0xE000_0000
            })
        );
        let cause = FaultCause::IAccViol {
            address: 0x4000_0000,
        };
        assert_eq!(cause.cfsr_bits(), cfsr::IACCVIOL);
        assert_eq!(cause.primary_exception(), Exception::MemManage);
        // MEMFAULTENA = 0: HardFault FORCED, no MMARVALID.
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        let taken = deliver_sync_fault(
            0,
            &mut state,
            &mut bus,
            &(),
            &mut nvic,
            &mut scs,
            cause.clone(),
        )
        .unwrap();
        assert_eq!(taken, Exception::HardFault);
        assert_eq!(scs.cfsr(), cfsr::IACCVIOL);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        // MEMFAULTENA = 1: MemManage directly.
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::MEMFAULTENA);
        scs.write(0xD34, 0x1234_5678);
        let taken =
            deliver_sync_fault(0, &mut state, &mut bus, &(), &mut nvic, &mut scs, cause).unwrap();
        assert_eq!(taken, Exception::MemManage);
        assert_eq!(state.pc(), handler(4));
        assert_eq!(scs.cfsr(), cfsr::IACCVIOL, "MMARVALID clear");
        assert_eq!(scs.mmfar(), 0x1234_5678, "MMFAR untouched");
        assert!(scs.shcsr() & shcsr::MEMFAULTACT != 0);
        let sp = state.sp_main();
        assert_eq!(stacked(&mut bus, sp, 6), PC);
    }

    #[test]
    fn derived_stacking_fault_can_leave_pendsv_pending() {
        // PendSV's stacking fails; the derived BusFault (priority 0)
        // outranks PendSV (priority 15), which stays pending.
        let (mut state, mut bus, mut nvic, mut scs) = setup();
        scs.write(0xD24, shcsr::BUSFAULTENA);
        scs.write(0xD20, 0x00F0_0000);
        state.set_sp_main(0x2008_2010); // frame entirely past the end of SRAM
        scs.set_pendsv(true);
        let taken = take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::PendSv);
        assert_eq!(taken, Exception::BusFault);
        assert!(scs.pendsv_set(), "PendSV left pending");
        assert_eq!(scs.cfsr(), cfsr::STKERR);
    }

    // ----- F3 residual: ICSR pending fields / WFI wake ---------------------

    #[test]
    fn icsr_status_is_zero_with_nothing_pending() {
        let (_, _, nvic, scs) = setup();
        assert_eq!(icsr_status(&scs, &nvic, IrqMask::default()), 0);
    }

    #[test]
    fn icsr_isrpending_counts_any_nvic_pending_irq() {
        let (_, _, mut nvic, scs) = setup();
        nvic.set_pending(3); // not enabled
        assert_eq!(
            icsr_status(&scs, &nvic, IrqMask::default()) & icsr::ISRPENDING,
            icsr::ISRPENDING
        );
        assert_eq!(
            icsr_status(&scs, &nvic, IrqMask::default()) & icsr::VECTPENDING_MASK,
            0,
            "VECTPENDING needs the IRQ enabled"
        );
        // System exceptions are not external interrupts.
        let (_, _, nvic, mut scs) = setup();
        scs.set_pendsv(true);
        scs.set_nmi_pending(true);
        assert_eq!(
            icsr_status(&scs, &nvic, IrqMask::default()) & icsr::ISRPENDING,
            0
        );
    }

    fn vectpending(scs: &Scs, nvic: &Nvic) -> u32 {
        (icsr_status(scs, nvic, IrqMask::default()) & icsr::VECTPENDING_MASK)
            >> icsr::VECTPENDING_SHIFT
    }

    #[test]
    fn icsr_vectpending_is_the_highest_priority_pending_enabled_exception() {
        let (_, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 1 << 3); // enable IRQ3
        nvic.write_reg(0x400, 0x2000_0000); // IRQ3 = 2
        nvic.set_pending(3);
        assert_eq!(vectpending(&scs, &nvic), 19);
        // PendSV at priority 0 outranks IRQ3 ...
        scs.set_pendsv(true);
        assert_eq!(vectpending(&scs, &nvic), 14);
        // ... and at priority 15 it does not.
        scs.write(0xD20, 0x00F0_0000);
        assert_eq!(vectpending(&scs, &nvic), 19);
        // Equal priority: lower exception number (SysTick 15 < IRQ3 19).
        scs.write(0xD20, 0x20F0_0000); // SysTick = 2, PendSV = 15
        scs.set_pendst(true);
        assert_eq!(vectpending(&scs, &nvic), 15);
        // NMI is always the highest.
        scs.set_nmi_pending(true);
        assert_eq!(vectpending(&scs, &nvic), 2);
    }

    #[test]
    fn icsr_vectpending_ignores_active_priority() {
        // A pending IRQ that cannot preempt the active handler still shows:
        // only BASEPRI / FAULTMASK filter VECTPENDING, not the active stack.
        let (_, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 0b11);
        nvic.write_reg(0x400, 0x0000_F000); // IRQ1 = 15
        scs.push_active(16);
        nvic.set_active(0);
        nvic.set_pending(1);
        assert_eq!(vectpending(&scs, &nvic), 17);
    }

    fn vectpending_masked(scs: &Scs, nvic: &Nvic, mask: IrqMask) -> u32 {
        (icsr_status(scs, nvic, mask) & icsr::VECTPENDING_MASK) >> icsr::VECTPENDING_SHIFT
    }

    #[test]
    fn icsr_vectpending_includes_basepri_and_faultmask_but_not_primask() {
        // "The value indicated by this field includes the effect of the
        // BASEPRI and FAULTMASK registers, but not any effect of the
        // PRIMASK register."
        let (_, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 1 << 3);
        nvic.write_reg(0x400, 0x8000_0000); // IRQ3 = 8
        nvic.set_pending(3);
        let m = |primask, basepri, faultmask| IrqMask {
            primask,
            basepri,
            faultmask,
        };
        assert_eq!(vectpending_masked(&scs, &nvic, m(true, 0, false)), 19);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0x40, false)), 0);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0x80, false)), 0);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0x90, false)), 19);
        // A masked winner falls through to the next unmasked candidate.
        scs.write(0xD20, 0x0020_0000); // PendSV = 2, SysTick = 0
        scs.set_pendsv(true);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0, false)), 14);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0x20, false)), 0);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0x30, false)), 14);
        // BASEPRI compares group priorities (PRIGROUP = 5: 2 group bits,
        // so 0x90 has group 8 and IRQ3 (8) is masked).
        scs.write(0xD0C, 0x05FA_0000 | (5 << 8));
        scs.set_pendsv(false);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0x90, false)), 0);
        scs.write(0xD0C, 0x05FA_0000);
        // FAULTMASK hides every configurable exception; NMI still shows.
        scs.set_pendsv(true);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0, true)), 0);
        scs.set_nmi_pending(true);
        assert_eq!(vectpending_masked(&scs, &nvic, m(false, 0, true)), 2);
    }

    #[test]
    fn icsr_rettobase_reports_a_single_active_exception() {
        let (_, _, nvic, mut scs) = setup();
        assert_eq!(scs.read(0xD04) & icsr::RETTOBASE, 0, "Thread mode: 0");
        scs.push_active(16);
        assert_ne!(scs.read(0xD04) & icsr::RETTOBASE, 0, "only one active");
        scs.push_active(15);
        assert_eq!(scs.read(0xD04) & icsr::RETTOBASE, 0, "nested");
        scs.pop_active();
        assert_ne!(scs.read(0xD04) & icsr::RETTOBASE, 0);
        // ISRPREEMPT (Debug-state only) reads 0.
        assert_eq!(
            icsr_status(&scs, &nvic, IrqMask::default()) & icsr::ISRPREEMPT,
            0
        );
    }

    #[test]
    fn wfi_wake_ignores_primask_only() {
        let (mut state, _, mut nvic, scs) = setup();
        nvic.write_reg(0x100, 1);
        nvic.write_reg(0x400, 0x80); // IRQ0 = 8
        assert!(!has_wfi_wake_event(&state, &scs, &nvic), "nothing pending");
        nvic.set_pending(0);
        state.primask = true;
        assert!(has_wfi_wake_event(&state, &scs, &nvic), "PRIMASK ignored");
        // BASEPRI and FAULTMASK still decide whether it would preempt.
        state.basepri = 0x80;
        assert!(!has_wfi_wake_event(&state, &scs, &nvic), "BASEPRI = 8");
        state.basepri = 0x90;
        assert!(has_wfi_wake_event(&state, &scs, &nvic), "BASEPRI = 9");
        state.faultmask = true;
        assert!(!has_wfi_wake_event(&state, &scs, &nvic), "FAULTMASK");
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
    }

    #[test]
    fn wfi_wake_needs_a_priority_above_the_active_exceptions() {
        let (state, _, mut nvic, mut scs) = setup();
        nvic.write_reg(0x100, 0b11);
        nvic.write_reg(0x400, 0x0000_8040); // IRQ0 = 4, IRQ1 = 8
        scs.push_active(16);
        nvic.set_active(0);
        nvic.set_pending(1);
        assert!(!has_wfi_wake_event(&state, &scs, &nvic));
        // NMI / SysTick (priority 0) beat the active IRQ0.
        scs.set_pendst(true);
        assert!(has_wfi_wake_event(&state, &scs, &nvic));
    }

    #[test]
    fn wfi_wake_counts_only_asynchronous_exceptions() {
        let (state, _, nvic, mut scs) = setup();
        // A pended SVCall / UsageFault is synchronous: not a WFI wakeup.
        scs.write(
            0xD24,
            shcsr::SVCALLPENDED | shcsr::USGFAULTENA | shcsr::USGFAULTPENDED,
        );
        assert!(!has_wfi_wake_event(&state, &scs, &nvic));
        for pend in [Scs::set_nmi_pending, Scs::set_pendsv, Scs::set_pendst] {
            let (state, _, nvic, mut scs) = setup();
            pend(&mut scs, true);
            assert!(has_wfi_wake_event(&state, &scs, &nvic));
        }
        let _ = state;
    }

    // ----- Lazy FP context preservation (FPCCR.LSPEN = 1) ------------------

    use crate::scs::fpccr;

    const FPCA: u8 = 0x04;

    /// Thread mode with an active FP context; BusFault / UsageFault
    /// enabled (MemManage not).
    fn setup_fp() -> (CpuState, MockBus, Nvic, Scs) {
        let (mut state, bus, nvic, mut scs) = setup();
        state.set_control_bits(FPCA);
        state.s[0] = 0x3F80_0000;
        scs.write(0xD24, shcsr::BUSFAULTENA | shcsr::USGFAULTENA);
        (state, bus, nvic, scs)
    }

    /// ARMv8-M UpdateFPCCR at a lazy entry from privileged Thread mode:
    /// FPCAR = S0 slot of the reserved area, LSPACT, THREAD, HFRDY and the
    /// *RDY bits of the enabled faults that could preempt Thread mode.
    #[test]
    fn lazy_entry_records_fpcar_and_the_capture_bits() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        let taken = take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::SvCall);
        assert_eq!(taken, Exception::SvCall);
        let frame = SP - 104;
        assert_eq!(state.sp_main(), frame);
        assert_eq!(scs.fpcar(), frame + 0x20);
        assert_eq!(
            scs.fpccr(),
            fpccr::RESET
                | fpccr::LSPACT
                | fpccr::THREAD
                | fpccr::HFRDY
                | fpccr::BFRDY
                | fpccr::UFRDY,
            "USER = 0 (privileged), MMRDY = 0 (MemManage disabled)"
        );
        assert_eq!(stacked(&mut bus, frame, 8), 0, "S0 slot not written yet");
    }

    /// The capture describes the *interrupted* context: unprivileged
    /// Thread → USER; a handler at the BusFault priority → BFRDY = 0;
    /// FAULTMASK → HFRDY = 0 (and no fault ready).
    #[test]
    fn lazy_entry_capture_follows_the_interrupted_context() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        state.set_control_bits(0x01); // nPRIV
        take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::SvCall);
        assert_ne!(scs.fpccr() & fpccr::USER, 0, "unprivileged Thread");

        // Handler (IRQ0, priority 2) with BusFault at 2 and UsageFault at 1.
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.write(0xD18, 0x0010_2000); // BusFault = 2, UsageFault = 1
        nvic.write_reg(0x400, 0x20);
        scs.push_active(16);
        nvic.set_active(0);
        state.set_mode(ExecMode::Handler);
        take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::Nmi);
        let f = scs.fpccr();
        assert_eq!(f & (fpccr::THREAD | fpccr::USER), 0, "privileged Handler");
        assert_ne!(f & fpccr::HFRDY, 0);
        assert_eq!(f & fpccr::BFRDY, 0, "BusFault cannot preempt priority 2");
        assert_ne!(f & fpccr::UFRDY, 0, "UsageFault (1) can");

        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        state.faultmask = true;
        take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::Nmi);
        assert_eq!(
            scs.fpccr() & (fpccr::HFRDY | fpccr::BFRDY | fpccr::UFRDY),
            0,
            "FAULTMASK: execution priority -1"
        );
        assert_ne!(scs.fpccr() & fpccr::LSPACT, 0);
    }

    /// LSPEN = 0: eager stacking, FPCCR / FPCAR untouched.
    #[test]
    fn lspen_clear_stacks_eagerly_and_records_nothing() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.write(crate::scs::OFFSET_FPCCR, fpccr::ASPEN);
        take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::SvCall);
        assert_eq!(scs.fpccr(), fpccr::ASPEN);
        assert_eq!(scs.fpcar(), 0);
        assert_eq!(stacked(&mut bus, SP - 104, 8), 0x3F80_0000, "S0 stacked");
    }

    /// A basic frame (FPCA = 0) never activates a lazy save.
    #[test]
    fn basic_frame_entry_leaves_fpccr_alone() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        state.clear_control_bits(FPCA);
        take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::SvCall);
        assert_eq!(scs.fpccr(), fpccr::RESET);
    }

    /// A lazy entry whose frame violates MSPLIM still records the save,
    /// with SPLIMVIOL so `PreserveFPState` will not write below the limit.
    #[test]
    fn lazy_entry_over_the_stack_limit_records_splimviol() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        state.msplim = SP - 64;
        let taken = take(&mut state, &mut bus, &mut nvic, &mut scs, Exception::SvCall);
        assert_eq!(taken, Exception::UsageFault, "derived STKOF");
        assert_eq!(scs.fpcar(), SP - 104 + 0x20);
        assert_ne!(scs.fpccr() & fpccr::LSPACT, 0);
        assert_ne!(scs.fpccr() & fpccr::SPLIMVIOL, 0);
    }

    fn lazy_bus_cause() -> FaultCause {
        FaultCause::LazyFpBus {
            error: BusError::Unmapped {
                address: 0x3000_0000,
            },
        }
    }

    fn deliver_lazy(
        state: &mut CpuState,
        bus: &mut MockBus,
        nvic: &mut Nvic,
        scs: &mut Scs,
        cause: FaultCause,
    ) -> Result<LazyFpOutcome, Lockup> {
        deliver_lazy_fp_fault(0, state, bus, &(), nvic, scs, cause)
    }

    /// The fault is ready (BFRDY) and can preempt now: it is pended and
    /// the FP instruction is abandoned with LSPACT still set, so it
    /// retries the save after the handler (ARMv8-M
    /// TakePreserveFPException → SetPending + EndOfInstruction).
    #[test]
    fn lazy_bus_fault_that_can_preempt_is_pended_and_terminates() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.activate_lazy_fp(0x3000_0000, fpccr::HFRDY | fpccr::BFRDY);
        state.clear_control_bits(FPCA);
        let out = deliver_lazy(&mut state, &mut bus, &mut nvic, &mut scs, lazy_bus_cause());
        assert_eq!(out, Ok(LazyFpOutcome::Terminated));
        assert_eq!(scs.cfsr(), cfsr::LSPERR, "no BFARVALID");
        assert_eq!(scs.hfsr(), 0);
        assert!(scs.shcsr_bit(shcsr::BUSFAULTPENDED));
        assert_ne!(scs.fpccr() & fpccr::LSPACT, 0, "LSPACT kept");
        assert_eq!(state.pc(), PC, "nothing entered yet");
        assert_eq!(
            highest_pending(&state, &scs, &nvic),
            Some(Exception::BusFault)
        );
    }

    /// BFRDY = 0 escalates to HardFault (HFSR.FORCED); HardFault can
    /// preempt now, so it is entered at once.
    #[test]
    fn lazy_fault_without_its_rdy_bit_escalates_to_hardfault() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.activate_lazy_fp(0x3000_0000, fpccr::HFRDY);
        state.clear_control_bits(FPCA);
        let out = deliver_lazy(&mut state, &mut bus, &mut nvic, &mut scs, lazy_bus_cause());
        assert_eq!(out, Ok(LazyFpOutcome::Terminated));
        assert_eq!(state.exception_number, 3, "HardFault entered");
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        assert_eq!(scs.cfsr(), cfsr::LSPERR);
        assert!(!scs.shcsr_bit(shcsr::BUSFAULTPENDED));
        assert_ne!(scs.fpccr() & fpccr::LSPACT, 0);
    }

    /// Ready (BFRDY) but blocked by the current priority: pended for after
    /// the current handler, LSPACT cleared and the FP instruction
    /// continues (without the save).
    #[test]
    fn lazy_fault_blocked_by_the_current_priority_is_pended_and_continues() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.activate_lazy_fp(0x3000_0000, fpccr::HFRDY | fpccr::BFRDY);
        // Now in IRQ0 at priority 0 = the BusFault priority.
        scs.push_active(16);
        nvic.set_active(0);
        state.set_mode(ExecMode::Handler);
        state.clear_control_bits(FPCA);
        let out = deliver_lazy(&mut state, &mut bus, &mut nvic, &mut scs, lazy_bus_cause());
        assert_eq!(out, Ok(LazyFpOutcome::Continue));
        assert!(scs.shcsr_bit(shcsr::BUSFAULTPENDED));
        assert_eq!(scs.fpccr() & fpccr::LSPACT, 0, "LSPACT cleared");
        assert_eq!(highest_pending(&state, &scs, &nvic), None);
    }

    /// HFRDY = 0 only matters when the fault ends up as HardFault: a
    /// ready (BFRDY) BusFault blocked by the current priority is pended
    /// and the instruction continues, whatever HFRDY says (FPCCR is
    /// software-writable, so this combination is reachable).
    #[test]
    fn lazy_fault_ready_but_blocked_pends_even_with_hfrdy_clear() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.activate_lazy_fp(0x3000_0000, fpccr::BFRDY);
        scs.push_active(16);
        nvic.set_active(0);
        state.set_mode(ExecMode::Handler);
        state.clear_control_bits(FPCA);
        let out = deliver_lazy(&mut state, &mut bus, &mut nvic, &mut scs, lazy_bus_cause());
        assert_eq!(out, Ok(LazyFpOutcome::Continue));
        assert!(scs.shcsr_bit(shcsr::BUSFAULTPENDED));
        assert_eq!(scs.hfsr(), 0);
        assert_eq!(scs.fpccr() & fpccr::LSPACT, 0);
    }

    /// Not takeable now and HFRDY = 0: lockup (ARMv8-M
    /// TakePreserveFPException → Lockup).
    #[test]
    fn lazy_fault_with_hfrdy_clear_that_cannot_preempt_locks_up() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.activate_lazy_fp(0x3000_0000, 0);
        state.faultmask = true;
        let err =
            deliver_lazy(&mut state, &mut bus, &mut nvic, &mut scs, lazy_bus_cause()).unwrap_err();
        assert_eq!(err.cause, lazy_bus_cause());
        assert_ne!(scs.fpccr() & fpccr::LSPACT, 0);
    }

    /// The background context had no FPU access (CPACR checked with
    /// FPCCR.USER): NOCP UsageFault through UFRDY.
    #[test]
    fn lazy_nocp_is_a_usage_fault_through_ufrdy() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_fp();
        scs.activate_lazy_fp(0x2000_0000, fpccr::HFRDY | fpccr::UFRDY);
        let out = deliver_lazy(
            &mut state,
            &mut bus,
            &mut nvic,
            &mut scs,
            FaultCause::LazyFpNoCp,
        );
        assert_eq!(out, Ok(LazyFpOutcome::Terminated));
        assert_eq!(scs.cfsr(), cfsr::NOCP);
        assert!(scs.shcsr_bit(shcsr::USGFAULTPENDED));
    }

    #[test]
    fn classify_maps_lazy_fp_save_failures() {
        use crate::cpu::execute::LazyFpFault;
        assert_eq!(
            classify(&CpuError::LazyFpSave(LazyFpFault::NoCp)),
            Some(FaultCause::LazyFpNoCp)
        );
        assert_eq!(
            classify(&CpuError::LazyFpSave(LazyFpFault::Bus(
                BusError::Unmapped {
                    address: 0x3000_0000
                }
            ))),
            Some(lazy_bus_cause())
        );
        // An address silicon answers is an emulator gap, not LSPERR.
        assert_eq!(
            classify(&CpuError::LazyFpSave(LazyFpFault::Bus(
                BusError::Unmapped {
                    address: 0x4000_0000
                }
            ))),
            None
        );
    }

    mod negative_priority {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            /// The shortcut `step_core` uses for the MPU's HFNMIENA input
            /// agrees with the full execution-priority computation for any
            /// active stack, priority configuration, PRIGROUP and masks.
            #[test]
            fn shortcut_matches_execution_priority(
                active in proptest::collection::vec(
                    prop_oneof![
                        Just(2u16), Just(3), Just(4), Just(5), Just(6), Just(11),
                        Just(12), Just(14), Just(15), 16u16..24,
                    ],
                    0..4,
                ),
                shpr in any::<[u32; 3]>(),
                ipr in any::<[u32; 2]>(),
                prigroup in 0u32..8,
                primask in any::<bool>(),
                basepri in any::<u8>(),
                faultmask in any::<bool>(),
            ) {
                let (mut state, _, mut nvic, mut scs) = setup();
                for (i, v) in shpr.iter().enumerate() {
                    scs.write(0xD18 + 4 * i as u32, *v);
                }
                for (i, v) in ipr.iter().enumerate() {
                    nvic.write_reg(0x400 + 4 * i as u32, *v);
                }
                scs.write(0xD0C, 0x05FA_0000 | (prigroup << 8));
                for n in active {
                    scs.push_active(n);
                }
                state.primask = primask;
                state.basepri = basepri;
                state.faultmask = faultmask;
                prop_assert_eq!(
                    execution_priority_is_negative(&state, &scs),
                    execution_priority(&state, &scs, &nvic) < 0
                );
            }
        }
    }
}
