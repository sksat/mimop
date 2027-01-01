//! ARMv6-M ExceptionEntry and ExceptionReturn (B1.5.6, B1.5.8).
//! The embedding SoC supplies bus access and owns virtual time, debug halt,
//! and reset. `fault` resolves architectural escalation after return failure.

use mimop::bus::BusAccessor;

use super::V6mProfile;
use super::pmsav6::Access;
use super::scs::{Exception, MpuBank, Scs};
use super::state::{CpuState, ExecMode};
use crate::v6m::systick::Reference;

#[derive(Debug, Clone, PartialEq, Eq)]
/// ARMv6-M B1.5 exception entry/return failure; bus faults stay emulator stops.
pub enum ExceptionError {
    /// Frame or vector access failed on the SoC bus.
    Bus(mimop::bus::BusError),
    /// EXC_RETURN, frame mode, or nesting state is invalid.
    InvalidReturn,
    /// Restored architectural state is invalid.
    InvalidState,
    Stacking(u32),
    Unstacking(u32),
    /// HardFault cannot be taken or its vector is invalid.
    Lockup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Lockup context when HardFault cannot preempt or its vector is invalid.
pub struct Lockup {
    /// Index of the locking core.
    pub core: usize,
    /// PC in the faulting context.
    pub pc: u32,
    /// Architectural or emulator cause of lockup.
    pub cause: String,
}

impl Lockup {
    /// Capture core, PC, and cause at the lockup boundary.
    pub fn new(core: usize, pc: u32, cause: impl Into<String>) -> Self {
        Self {
            core,
            pc,
            cause: cause.into(),
        }
    }
}

impl std::fmt::Display for Lockup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "lockup at core {} PC={:#010x}: {}",
            self.core, self.pc, self.cause
        )
    }
}

impl From<mimop::bus::BusError> for ExceptionError {
    fn from(value: mimop::bus::BusError) -> Self {
        Self::Bus(value)
    }
}

/// Enter an exception after stacking the interrupted context (B1.5.6).
/// The SoC supplies the bus and return address; active state changes only after stacking.
pub fn take_exception<P: V6mProfile, Ctx, B: BusAccessor<Ctx>, const N: usize>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, impl MpuBank, impl Reference>,
    exception: Exception,
    return_address: u32,
) -> Result<(), ExceptionError> {
    enter::<false, false, _, _, _, N, _, _>(state, bus, ctx, scs, exception, return_address)
        .map(|_| ())
}

/// DDI 0419E B1.5.11. The returned exception includes any derived HardFault.
/// Supply the underlying bus so vector reads always use the default map.
pub fn take_exception_checked<P: V6mProfile, Ctx, B: BusAccessor<Ctx>, const N: usize>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, impl MpuBank, impl Reference>,
    exception: Exception,
    return_address: u32,
) -> Result<Exception, ExceptionError> {
    enter::<true, false, _, _, _, N, _, _>(state, bus, ctx, scs, exception, return_address)
}

/// Stop before deriving HardFault or lockup on a denied frame access.
pub fn take_exception_halting_on_stacking_fault<
    P: V6mProfile,
    Ctx,
    B: BusAccessor<Ctx>,
    const N: usize,
>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, impl MpuBank, impl Reference>,
    exception: Exception,
    return_address: u32,
) -> Result<Exception, ExceptionError> {
    enter::<true, true, _, _, _, N, _, _>(state, bus, ctx, scs, exception, return_address)
}

#[inline]
fn enter<
    const CHECK: bool,
    const HALT: bool,
    P: V6mProfile,
    Ctx,
    B: BusAccessor<Ctx>,
    const N: usize,
    M: MpuBank,
    R: Reference,
>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, M, R>,
    exception: Exception,
    return_address: u32,
) -> Result<Exception, ExceptionError> {
    let old_sp = state.sp();
    let align = old_sp & 4 != 0;
    let frame_sp = exception_frame_sp(old_sp);
    let exc_return = if state.mode == ExecMode::Handler {
        EXC_RETURN_HANDLER_MSP
    } else if state.control & 2 != 0 {
        EXC_RETURN_THREAD_PSP
    } else {
        EXC_RETURN_THREAD_MSP
    };
    // Only checked stacking can redirect the vector to a late-arriving HardFault.
    let early_vector = if CHECK {
        None
    } else {
        Some(read_vector(bus, ctx, scs, exception)?)
    };
    let mut denied = false;
    let frame = [
        state.r[0],
        state.r[1],
        state.r[2],
        state.r[3],
        state.r[12],
        state.lr,
        return_address,
        state.xpsr() | (u32::from(align) << 9),
    ];
    for (i, value) in frame.into_iter().enumerate() {
        let address = frame_sp.wrapping_add(i as u32 * 4);
        if CHECK
            && M::PRESENT
            && !scs.mpu().permits_word(
                address,
                Access::Write,
                state.mode == ExecMode::Handler || state.control & 1 == 0,
                scs.negative_priority(),
            )
        {
            if HALT {
                return Err(ExceptionError::Stacking(address));
            }
            denied = true;
            break;
        }
        if !HALT {
            bus.write32(ctx, address, value)?;
        }
    }
    // A debugger stop must leave even a partially permitted frame untouched.
    if HALT {
        for (i, value) in frame.into_iter().enumerate() {
            bus.write32(ctx, frame_sp.wrapping_add(i as u32 * 4), value)?;
        }
    }
    if state.mode == ExecMode::Handler || state.control & 2 == 0 {
        state.sp_main = frame_sp;
    } else {
        state.sp_process = frame_sp;
    }
    state.control &= !2;
    state.lr = exc_return;
    let mut entered = exception;
    if CHECK && denied {
        if scs.negative_priority() {
            return Err(ExceptionError::Lockup);
        }
        match exception {
            Exception::Nmi => scs.scb.set_pending(Exception::HardFault),
            Exception::HardFault => {}
            original => {
                match original {
                    Exception::Irq(n) => scs.nvic.set_pending(n),
                    _ => scs.scb.set_pending(original),
                }
                entered = Exception::HardFault;
            }
        }
    }
    let vector = match early_vector {
        Some(vector) => vector,
        None => read_vector(bus, ctx, scs, entered)?,
    };
    activate(state, scs, entered, vector)?;
    Ok(entered)
}

fn read_vector<Ctx, B: BusAccessor<Ctx>, const N: usize>(
    bus: &mut B,
    ctx: &Ctx,
    scs: &Scs<N, impl MpuBank, impl Reference>,
    exception: Exception,
) -> Result<u32, ExceptionError> {
    Ok(bus.read32(
        ctx,
        scs.nvic.vtor().wrapping_add(exception.number() as u32 * 4),
    )?)
}

fn activate<P: V6mProfile, const N: usize>(
    state: &mut CpuState<P>,
    scs: &mut Scs<N, impl MpuBank, impl Reference>,
    exception: Exception,
    vector: u32,
) -> Result<(), ExceptionError> {
    state.pc = vector & !1;
    state.epsr_t = vector & 1 != 0;
    state.ipsr = exception.number();
    state.mode = ExecMode::Handler;
    match exception {
        Exception::Irq(irq) => {
            scs.nvic.clear_pending(irq);
            scs.nvic.set_active(irq);
        }
        _ => {
            scs.scb.clear_pending(exception);
            scs.scb.set_active(exception);
        }
    }
    if !state.epsr_t && exception == Exception::HardFault {
        return Err(ExceptionError::Lockup);
    }
    Ok(())
}

/// Address of the aligned eight-word basic frame (B1.5.6).
pub fn exception_frame_sp(sp: u32) -> u32 {
    sp.wrapping_sub(32 + (sp & 4))
}

/// Return from an exception only when frame mode and active nesting agree (B1.5.8).
/// A bad EXC_RETURN or frame is routed to HardFault by the embedding SoC.
/// The fault return address is the branch instruction address retained by the caller.
pub fn return_exception<P: V6mProfile, Ctx, B: BusAccessor<Ctx>, const N: usize>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, impl MpuBank, impl Reference>,
    exc_return: u32,
) -> Result<bool, ExceptionError> {
    Ok(
        unstack::<false, false, _, _, _, N, _, _>(state, bus, ctx, scs, exc_return)?
            == ReturnOutcome::Returned,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReturnOutcome {
    NotExceptionReturn,
    Returned,
    TailChained(Exception),
}

/// DDI 0419E B1.5.8. A fault on PSP can enter HardFault without a new frame.
pub fn return_exception_checked<P: V6mProfile, Ctx, B: BusAccessor<Ctx>, const N: usize>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, impl MpuBank, impl Reference>,
    exc_return: u32,
) -> Result<ReturnOutcome, ExceptionError> {
    unstack::<true, false, _, _, _, N, _, _>(state, bus, ctx, scs, exc_return)
}

/// Stop before deriving HardFault or lockup on a denied frame access.
pub fn return_exception_halting_on_unstacking_fault<
    P: V6mProfile,
    Ctx,
    B: BusAccessor<Ctx>,
    const N: usize,
>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, impl MpuBank, impl Reference>,
    exc_return: u32,
) -> Result<ReturnOutcome, ExceptionError> {
    unstack::<true, true, _, _, _, N, _, _>(state, bus, ctx, scs, exc_return)
}

fn deactivate<const N: usize>(scs: &mut Scs<N, impl MpuBank, impl Reference>, active: Exception) {
    match active {
        Exception::Irq(irq) => scs.nvic.clear_active(irq),
        _ => scs.scb.clear_active(active),
    }
}

#[inline]
fn unstack<
    const CHECK: bool,
    const HALT: bool,
    P: V6mProfile,
    Ctx,
    B: BusAccessor<Ctx>,
    const N: usize,
    M: MpuBank,
    R: Reference,
>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N, M, R>,
    exc_return: u32,
) -> Result<ReturnOutcome, ExceptionError> {
    if !is_exc_return(exc_return) || state.mode != ExecMode::Handler {
        return Ok(ReturnOutcome::NotExceptionReturn);
    }
    if !matches!(
        exc_return,
        EXC_RETURN_HANDLER_MSP | EXC_RETURN_THREAD_MSP | EXC_RETURN_THREAD_PSP
    ) {
        return Err(ExceptionError::InvalidReturn);
    }
    let psp = exc_return == EXC_RETURN_THREAD_PSP;
    let sp = if psp { state.sp_process } else { state.sp_main };
    let handler = exc_return == EXC_RETURN_HANDLER_MSP;
    let unprivileged = !handler && state.control & 1 != 0;
    let valid_nesting = |scs: &Scs<N, M, R>| {
        let count = scs.active_exception_count();
        if handler { count > 1 } else { count == 1 }
    };
    let returning = Exception::from_number(state.ipsr);
    let latch = scs.nvic.latch_dropped();
    if CHECK {
        if !valid_nesting(scs) {
            return Err(ExceptionError::InvalidReturn);
        }
        let active = returning
            .filter(|&e| scs.is_active(e))
            .ok_or(ExceptionError::InvalidReturn)?;
        deactivate(scs, active);
    }

    // Integrity failures must undo DeActivate, including the IRQ latch notification.
    let rollback = |scs: &mut Scs<N, M, R>| {
        if CHECK && let Some(active) = returning {
            match active {
                Exception::Irq(n) => {
                    scs.nvic.set_active(n);
                    if !latch {
                        scs.nvic.clear_latch_dropped();
                    }
                }
                e => scs.scb.set_active(e),
            }
        }
    };
    let mut frame = [0; 8];
    for (i, word) in frame.iter_mut().enumerate() {
        let address = sp.wrapping_add(i as u32 * 4);
        if CHECK
            && M::PRESENT
            && !scs.mpu().permits_word(
                address,
                Access::Read,
                !unprivileged,
                scs.negative_priority(),
            )
        {
            if HALT {
                rollback(scs);
                return Err(ExceptionError::Unstacking(address));
            }
            if !psp {
                return Err(ExceptionError::Lockup);
            }
            let vector = read_vector(bus, ctx, scs, Exception::HardFault)?;
            state.lr = exc_return;
            state.control &= !2;
            activate(state, scs, Exception::HardFault, vector)?;
            return Ok(ReturnOutcome::TailChained(Exception::HardFault));
        }
        *word = bus.read32(ctx, address).inspect_err(|_| rollback(scs))?;
    }
    let stacked_ipsr = (frame[7] & 0x3f) as u8;
    let valid_frame = if handler {
        stacked_ipsr != state.ipsr
            && Exception::from_number(stacked_ipsr).is_some_and(|e| scs.is_active(e))
    } else {
        // DDI 0419E B1.5.8 discards the IPSR supplied by an unprivileged frame.
        if stacked_ipsr != 0 && unprivileged {
            frame[7] &= !0x3f;
        }
        stacked_ipsr == 0 || unprivileged
    };
    if !valid_frame || (!CHECK && !valid_nesting(scs)) {
        rollback(scs);
        return Err(ExceptionError::InvalidReturn);
    }
    if !CHECK && let Some(active) = returning {
        deactivate(scs, active);
    }
    state.r[0..4].copy_from_slice(&frame[0..4]);
    state.r[12] = frame[4];
    state.lr = frame[5];
    state.pc = frame[6] & !1;
    state.restore_xpsr(frame[7]);
    let next_sp = sp.wrapping_add(32) | ((frame[7] >> 9 & 1) << 2);
    if psp {
        state.sp_process = next_sp;
    } else {
        state.sp_main = next_sp;
    }
    state.control = (state.control & !2) | (u8::from(psp) << 1);
    Ok(ReturnOutcome::Returned)
}

/// Architectural EXC_RETURN values and pattern detection (ARMv6-M B1.5.8).
pub use super::exc_return::{
    EXC_RETURN_HANDLER_MSP, EXC_RETURN_THREAD_MSP, EXC_RETURN_THREAD_PSP, is_exc_return,
};

#[cfg(test)]
mod tests {
    use super::super::CortexM0Plus;
    use super::*;
    use mimop::bus::MockBus;

    type CpuState = super::CpuState<CortexM0Plus>;
    type Registers = super::super::Registers<CortexM0Plus>;

    #[test]
    fn lockup_reason_identifies_core_and_cause() {
        let reason = Lockup::new(1, 0x2000, "invalid state").to_string();
        assert!(reason.contains("lockup"));
        assert!(reason.contains("core 1"));
    }

    #[test]
    fn system_exception_roundtrip_realigns_psp_and_restores_ipsr() {
        let mut bus = MockBus::new(0x2000_0000, 0x42000);
        let mut scs = Scs::<26>::new(125, 0);
        scs.write(0xE000_ED08, 0x2000_0000, 0);
        bus.load(0x2000_0038, &0x2000_2001u32.to_le_bytes());
        let mut state = CpuState {
            reg: Registers {
                sp_main: 0x2004_0000,
                sp_process: 0x2003_0004,
                control: 2,
                pc: 0x2000_1000,
                ..Default::default()
            },
            ..Default::default()
        };
        take_exception(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            Exception::PendSv,
            0x2000_1002,
        )
        .unwrap();
        assert_eq!(state.sp_process, 0x2003_0004 - 36);
        assert_eq!(state.control & 2, 0);
        assert_eq!(state.ipsr, 14);
        assert_ne!(
            bus.read32(&(), state.sp_process + 28).unwrap() & (1 << 9),
            0
        );
        assert!(
            return_exception(&mut state, &mut bus, &(), &mut scs, EXC_RETURN_THREAD_PSP).unwrap()
        );
        assert_eq!(state.sp_process, 0x2003_0004);
        assert_eq!(state.control & 2, 2);
        assert_eq!(state.ipsr, 0);
        assert_eq!(state.pc, 0x2000_1002);
    }

    #[test]
    fn invalid_return_and_stacked_state() {
        let mut bus = MockBus::new(0x2000_0000, 0x42000);
        let mut scs = Scs::<26>::new(125, 0);
        let mut state = CpuState {
            reg: Registers {
                mode: ExecMode::Handler,
                ipsr: 14,
                sp_main: 0x2003_0000,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            return_exception(&mut state, &mut bus, &(), &mut scs, 0xFFFF_FFF5),
            Err(ExceptionError::InvalidReturn)
        );
        bus.load(0x2003_001C, &(1u32 << 24).to_le_bytes());
        assert_eq!(
            return_exception(&mut state, &mut bus, &(), &mut scs, EXC_RETURN_HANDLER_MSP),
            Err(ExceptionError::InvalidReturn)
        );
        bus.load(0x2003_001C, &0u32.to_le_bytes());
        scs.scb.set_active(Exception::PendSv);
        assert!(
            return_exception(&mut state, &mut bus, &(), &mut scs, EXC_RETURN_THREAD_MSP).unwrap()
        );
        assert!(!state.epsr_t);
    }

    #[test]
    fn nested_system_exception_preserves_interrupted_ipsr_without_padding() {
        let mut bus = MockBus::new(0x2000_0000, 0x42000);
        let mut scs = Scs::<26>::new(125, 0);
        scs.write(0xE000_ED08, 0x2000_0000, 0);
        bus.load(0x2000_0008, &0x2000_2101u32.to_le_bytes());
        let mut state = CpuState {
            reg: Registers {
                mode: ExecMode::Handler,
                ipsr: 14,
                sp_main: 0x2004_0000,
                pc: 0x2000_1000,
                ..Default::default()
            },
            ..Default::default()
        };
        scs.scb.set_active(Exception::PendSv);
        take_exception(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            Exception::Nmi,
            0x2000_1000,
        )
        .unwrap();
        assert_eq!(state.sp_main, 0x2003_FFE0);
        assert_eq!(bus.read32(&(), state.sp_main + 28).unwrap() & 0x23f, 14);
        assert_eq!(state.lr, EXC_RETURN_HANDLER_MSP);
        assert!(
            return_exception(&mut state, &mut bus, &(), &mut scs, EXC_RETURN_HANDLER_MSP).unwrap()
        );
        assert_eq!(state.ipsr, 14);
        assert_eq!(state.sp_main, 0x2004_0000);
    }

    fn assert_rejected_nested_handler_return(stacked_ipsr: u8) {
        let mut bus = MockBus::new(0x2000_0000, 0x42000);
        let mut scs = Scs::<26>::new(125, 0);
        let mut state = CpuState {
            reg: Registers {
                mode: ExecMode::Handler,
                ipsr: 17,
                sp_main: 0x2003_0000,
                sp_process: 0x2002_0000,
                pc: 0x2000_1000,
                r: [0x55; 13],
                ..Default::default()
            },
            ..Default::default()
        };
        scs.scb.set_active(Exception::PendSv);
        scs.nvic.set_active(1);
        bus.load(
            state.sp_main + 28,
            &((1u32 << 24) | u32::from(stacked_ipsr)).to_le_bytes(),
        );
        let original_state = state.clone();

        assert_eq!(
            return_exception(&mut state, &mut bus, &(), &mut scs, EXC_RETURN_HANDLER_MSP),
            Err(ExceptionError::InvalidReturn)
        );
        assert_eq!(state, original_state);
        assert_eq!(scs.active_exception_count(), 2);
        assert!(scs.nvic.is_active(1));
    }

    #[test]
    fn nested_return_rejects_inactive_stacked_irq_without_unstacking() {
        assert_rejected_nested_handler_return(16);
    }

    #[test]
    fn nested_return_rejects_returning_exception_in_stacked_ipsr() {
        assert_rejected_nested_handler_return(17);
    }

    #[test]
    fn nested_return_rejects_reserved_stacked_ipsr() {
        assert_rejected_nested_handler_return(4);
    }

    #[test]
    fn nested_return_to_thread_rejects_active_outer_exception_without_unstacking() {
        for exc_return in [EXC_RETURN_THREAD_MSP, EXC_RETURN_THREAD_PSP] {
            let mut bus = MockBus::new(0x2000_0000, 0x42000);
            let mut scs = Scs::<26>::new(125, 0);
            let mut state = CpuState {
                reg: Registers {
                    mode: ExecMode::Handler,
                    ipsr: 17,
                    sp_main: 0x2003_0000,
                    sp_process: 0x2002_0000,
                    pc: 0x2000_1000,
                    r: [0x55; 13],
                    ..Default::default()
                },
                ..Default::default()
            };
            scs.scb.set_active(Exception::PendSv);
            scs.nvic.set_active(1);
            let sp = if exc_return == EXC_RETURN_THREAD_PSP {
                state.sp_process
            } else {
                state.sp_main
            };
            bus.load(sp + 28, &(1u32 << 24).to_le_bytes());

            assert_eq!(
                return_exception(&mut state, &mut bus, &(), &mut scs, exc_return),
                Err(ExceptionError::InvalidReturn)
            );
            assert_eq!(state.mode, ExecMode::Handler);
            assert_eq!(state.ipsr, 17);
            assert_eq!(state.pc, 0x2000_1000);
            assert_eq!(state.r[0], 0x55);
            assert_eq!(state.sp_main, 0x2003_0000);
            assert_eq!(state.sp_process, 0x2002_0000);
            assert!(scs.nvic.is_active(1));
            scs.nvic.clear_active(1);
            assert_eq!(scs.execution_priority(false), 0);
        }
    }

    #[test]
    fn sole_active_exception_cannot_return_to_handler() {
        let mut bus = MockBus::new(0x2000_0000, 0x42000);
        let mut scs = Scs::<26>::new(125, 0);
        let mut state = CpuState {
            reg: Registers {
                mode: ExecMode::Handler,
                ipsr: 17,
                sp_main: 0x2003_0000,
                pc: 0x2000_1000,
                ..Default::default()
            },
            ..Default::default()
        };
        scs.nvic.set_active(1);
        bus.load(state.sp_main + 28, &((1u32 << 24) | 14).to_le_bytes());

        assert_eq!(
            return_exception(&mut state, &mut bus, &(), &mut scs, EXC_RETURN_HANDLER_MSP),
            Err(ExceptionError::InvalidReturn)
        );
        assert_eq!(state.mode, ExecMode::Handler);
        assert_eq!(state.ipsr, 17);
        assert_eq!(state.pc, 0x2000_1000);
        assert_eq!(state.sp_main, 0x2003_0000);
        assert!(scs.nvic.is_active(1));
    }

    fn setup_for_irq() -> (CpuState, MockBus, Scs<26>) {
        let mut bus = MockBus::new(0x2000_0000, 0x42000);
        let state = CpuState {
            reg: Registers {
                pc: 0x2000_1000,
                sp_main: 0x2004_0000,
                r: {
                    let mut r = [0; 13];
                    r[0..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
                    r
                },
                lr: 0xAAAA,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut scs = Scs::<26>::new(125, 0);
        scs.write(0xE000_ED08, 0x2000_0000, 0);
        bus.load(0x2000_0040, &0x2000_2001u32.to_le_bytes());
        scs.nvic.set_pending(0);
        (state, bus, scs)
    }

    #[test]
    fn irq_entry_and_return_preserve_interrupted_context() {
        let (mut state, mut bus, mut scs) = setup_for_irq();
        take_exception(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            Exception::Irq(0),
            0x2000_1000,
        )
        .unwrap();
        assert_eq!(state.pc, 0x2000_2000);
        assert_eq!(state.mode, ExecMode::Handler);
        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP);
        assert_eq!(state.sp_main, 0x2003_FFE0);
        assert_eq!(bus.read32(&(), state.sp_main).unwrap(), 0x11);
        assert_eq!(bus.read32(&(), state.sp_main + 4).unwrap(), 0x22);
        assert_eq!(bus.read32(&(), state.sp_main + 8).unwrap(), 0x33);
        assert_eq!(bus.read32(&(), state.sp_main + 12).unwrap(), 0x44);
        assert_eq!(bus.read32(&(), state.sp_main + 20).unwrap(), 0xAAAA);
        assert_eq!(bus.read32(&(), state.sp_main + 24).unwrap(), 0x2000_1000);
        assert_eq!(scs.nvic.pending() & 1, 0);
        assert!(scs.nvic.is_active(0));
        state.r[0] = 0xFF;
        assert!(
            return_exception(&mut state, &mut bus, &(), &mut scs, EXC_RETURN_THREAD_MSP).unwrap()
        );
        assert_eq!(&state.r[0..4], &[0x11, 0x22, 0x33, 0x44]);
        assert_eq!(state.pc, 0x2000_1000);
        assert_eq!(state.sp_main, 0x2004_0000);
        assert_eq!(state.mode, ExecMode::Thread);
        assert!(!scs.nvic.is_active(0));
    }

    #[test]
    fn nested_irq_entry_stacks_handler_ipsr() {
        let (mut state, mut bus, mut scs) = setup_for_irq();
        bus.load(0x2000_0044, &0x2000_3001u32.to_le_bytes());
        take_exception(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            Exception::Irq(0),
            0x2000_1000,
        )
        .unwrap();
        take_exception(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            Exception::Irq(1),
            0x2000_2000,
        )
        .unwrap();
        assert_eq!(state.pc, 0x2000_3000);
        assert_eq!(state.lr, EXC_RETURN_HANDLER_MSP);
        assert_eq!(bus.read32(&(), state.sp_main + 28).unwrap() & 0x3f, 16);
        assert!(scs.nvic.is_active(0));
        assert!(scs.nvic.is_active(1));
    }
}

#[cfg(test)]
mod protected {
    use super::super::{CortexM0Plus, pmsav6::Pmsa};
    use super::*;
    use mimop::bus::MockBus;
    type Cpu = CpuState<CortexM0Plus>;
    type System = Scs<26, Pmsa<8>>;
    use Exception::*;

    fn setup(control: u8, attr: u32, ctrl: u32) -> (Cpu, MockBus, System) {
        let cpu = Cpu {
            reg: crate::v6m::Registers {
                control,
                sp_main: 0x214,
                sp_process: 0x214,
                r: [42; 13],
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bus = MockBus::new(0, 0x400);
        for e in [Nmi, HardFault, PendSv, Irq(1)] {
            bus.write32(
                &(),
                u32::from(e.number()) * 4,
                0x301 + u32::from(e.number()) * 2,
            )
            .unwrap();
        }
        let mut scs = System::new(1, 0);
        scs.write_mpu(0xe000_ed9c, 0x100).unwrap();
        scs.write_mpu(0xe000_eda0, attr).unwrap();
        scs.write_mpu(0xe000_ed94, ctrl).unwrap();
        (cpu, bus, scs)
    }

    #[test]
    fn derived_entry_abandons_remaining_words() {
        for (original, entered, pending) in [
            (Nmi, Nmi, Some(HardFault)),
            (HardFault, HardFault, None),
            (PendSv, HardFault, Some(PendSv)),
            (Irq(1), HardFault, Some(Irq(1))),
        ] {
            let (mut cpu, mut bus, mut scs) = setup(3, 0x0300_000f, 1);
            if let Irq(n) = original {
                scs.nvic.set_pending(n)
            } else {
                scs.scb.set_pending(original)
            }
            assert_eq!(
                take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, original, 0x100),
                Ok(entered)
            );
            assert_eq!(
                (cpu.sp_process, cpu.sp_main, cpu.lr),
                (0x1f0, 0x214, EXC_RETURN_THREAD_PSP)
            );
            assert_eq!(cpu.pc, 0x300 + 2 * u32::from(entered.number()));
            assert_eq!(cpu.ipsr, entered.number());
            assert!(scs.is_active(entered));
            assert_eq!(scs.active_exception_count(), 1);
            assert_eq!(
                scs.scb.pending(),
                pending
                    .filter(|e| !matches!(e, Irq(_)))
                    .map_or(0, |e| 1 << e.number())
            );
            assert_eq!(
                scs.nvic.pending(),
                if pending == Some(Irq(1)) { 2 } else { 0 }
            );
            for i in 0..8 {
                assert_eq!(
                    bus.read32(&(), 0x1f0 + i * 4).unwrap(),
                    if i < 4 { 42 } else { 0 }
                );
            }
        }
    }

    #[test]
    fn preempted_priority_and_handler_privilege() {
        for ctrl in [1, 3] {
            let (mut cpu, mut bus, mut scs) = setup(1, 0, ctrl);
            cpu.mode = ExecMode::Handler;
            cpu.ipsr = 3;
            scs.scb.set_active(HardFault);
            let result = take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, Nmi, 0);
            assert_eq!(
                result,
                if ctrl == 3 {
                    Err(ExceptionError::Lockup)
                } else {
                    Ok(Nmi)
                }
            );
            assert_eq!((cpu.sp_main, cpu.lr), (0x1f0, EXC_RETURN_HANDLER_MSP));
            if ctrl == 1 {
                assert_eq!(
                    return_exception_checked(
                        &mut cpu,
                        &mut bus,
                        &(),
                        &mut scs,
                        EXC_RETURN_HANDLER_MSP
                    ),
                    Ok(ReturnOutcome::Returned)
                );
                assert_eq!(cpu.ipsr, 3);
            }
        }
        let (mut cpu, mut bus, mut scs) = setup(1, 0, 5);
        cpu.mode = ExecMode::Handler;
        cpu.ipsr = 14;
        scs.scb.set_active(PendSv);
        take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, Nmi, 0).unwrap();
        assert!(!scs.scb.is_pending(HardFault));
        assert_eq!(
            return_exception_checked(&mut cpu, &mut bus, &(), &mut scs, EXC_RETURN_HANDLER_MSP),
            Ok(ReturnOutcome::Returned)
        );
    }

    #[test]
    fn thread_permissions_on_both_stacks() {
        for control in 0..4 {
            let (mut cpu, mut bus, mut scs) = setup(control, 0, 5);
            let entered =
                take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, PendSv, 0).unwrap();
            assert_eq!(entered, if control & 1 == 0 { PendSv } else { HardFault });
            let (mut cpu, mut bus, mut scs) = setup(control, 0x0300_000f, 0);
            take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, HardFault, 0).unwrap();
            scs.write_mpu(0xe000_ed94, 5).unwrap();
            let link = cpu.lr;
            cpu.lr = 0;
            let outcome = return_exception_checked(&mut cpu, &mut bus, &(), &mut scs, link);
            match control {
                1 => {
                    assert_eq!(outcome, Err(ExceptionError::Lockup));
                    assert!(!scs.is_active(HardFault));
                }
                3 => {
                    assert_eq!(outcome, Ok(ReturnOutcome::TailChained(HardFault)));
                    assert_eq!((cpu.lr, cpu.sp_process, cpu.sp_main), (link, 0x1f0, 0x214));
                    assert_eq!(
                        (cpu.mode, cpu.ipsr, cpu.control, cpu.pc),
                        (ExecMode::Handler, 3, 1, 0x306)
                    );
                    assert!(scs.is_active(HardFault));
                }
                _ => {
                    assert_eq!(outcome, Ok(ReturnOutcome::Returned));
                    assert_eq!(cpu.sp(), 0x214);
                }
            }
        }
    }

    #[test]
    fn psp_fault_tail_chains_from_irq() {
        let (mut cpu, mut bus, mut scs) = setup(2, 0x0300_000f, 0);
        take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, Irq(1), 0).unwrap();
        scs.write_mpu(0xe000_ed94, 1).unwrap();
        cpu.r[0] = 99;
        assert_eq!(
            return_exception_checked(&mut cpu, &mut bus, &(), &mut scs, EXC_RETURN_THREAD_PSP),
            Ok(ReturnOutcome::TailChained(HardFault))
        );
        assert!(!scs.nvic.is_active(1));
        assert!(scs.is_active(HardFault));
        assert_eq!((cpu.sp_process, cpu.r[0]), (0x1f0, 99));
    }

    #[test]
    fn stacked_ipsr_and_integrity_rollback() {
        for control in 0..4 {
            let (mut cpu, mut bus, mut scs) = setup(control, 0, 0);
            take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, Irq(1), 0).unwrap();
            scs.nvic.clear_latch_dropped();
            bus.write32(&(), 0x20c, 0x0100_020e).unwrap();
            let before = cpu.reg.clone();
            let link = cpu.lr;
            let result = return_exception_checked(&mut cpu, &mut bus, &(), &mut scs, link);
            if control & 1 != 0 {
                assert_eq!(result, Ok(ReturnOutcome::Returned));
                assert_eq!((cpu.ipsr, cpu.mode, cpu.sp()), (0, ExecMode::Thread, 0x214));
            } else {
                assert_eq!(result, Err(ExceptionError::InvalidReturn));
                assert_eq!(cpu.reg, before);
                assert!(scs.nvic.is_active(1));
                assert!(!scs.nvic.latch_dropped());
            }
        }
    }

    #[test]
    fn halt_on_late_stacking_denial_preserves_context() {
        let (mut cpu, mut bus, mut scs) = setup(3, 0x0300_000f, 1);
        scs.nvic.set_pending(1);
        let lr = cpu.lr;
        assert_eq!(
            take_exception_halting_on_stacking_fault(
                &mut cpu,
                &mut bus,
                &(),
                &mut scs,
                Irq(1),
                0x100
            ),
            Err(ExceptionError::Stacking(0x200))
        );
        assert_eq!(
            (cpu.sp_process, cpu.sp_main, cpu.lr, cpu.ipsr, cpu.control),
            (0x214, 0x214, lr, 0, 3)
        );
        assert_eq!(scs.nvic.pending(), 2);
        assert_eq!(bus.read32(&(), 0x1f0).unwrap(), 0);
        assert_eq!(scs.active_exception_count(), 0);
    }

    #[test]
    fn halt_on_unstacking_denial_restores_irq_latch() {
        for ret in [EXC_RETURN_THREAD_MSP, EXC_RETURN_THREAD_PSP] {
            let (mut cpu, mut bus, mut scs) = setup(
                if ret == EXC_RETURN_THREAD_PSP { 2 } else { 0 },
                0x0300_000f,
                0,
            );
            take_exception_checked(&mut cpu, &mut bus, &(), &mut scs, Irq(1), 0).unwrap();
            scs.nvic.clear_latch_dropped();
            scs.write_mpu(0xe000_ed94, 1).unwrap();
            assert_eq!(
                return_exception_halting_on_unstacking_fault(
                    &mut cpu,
                    &mut bus,
                    &(),
                    &mut scs,
                    ret
                ),
                Err(ExceptionError::Unstacking(0x200))
            );
            assert!(scs.is_active(Irq(1)));
            assert!(!scs.nvic.latch_dropped());
            assert_eq!((cpu.ipsr, cpu.lr), (17, ret));
        }
    }
}
