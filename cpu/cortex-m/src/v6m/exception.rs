//! ARMv6-M ExceptionEntry and ExceptionReturn (B1.5.6, B1.5.8).
//! The embedding SoC supplies bus access and owns virtual time, debug halt,
//! and reset. `fault` resolves architectural escalation after return failure.

use essiun_core::bus::BusAccessor;

use super::V6mProfile;
use super::scs::{Exception, Scs};
use super::state::{CpuState, ExecMode};

#[derive(Debug, Clone, PartialEq, Eq)]
/// ARMv6-M B1.5 exception entry/return failure; bus faults stay emulator stops.
pub enum ExceptionError {
    /// Frame or vector access failed on the SoC bus.
    Bus(essiun_core::bus::BusError),
    /// EXC_RETURN, frame mode, or nesting state is invalid.
    InvalidReturn,
    /// Restored architectural state is invalid.
    InvalidState,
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

impl From<essiun_core::bus::BusError> for ExceptionError {
    fn from(value: essiun_core::bus::BusError) -> Self {
        Self::Bus(value)
    }
}

/// Enter an exception after stacking the interrupted context (B1.5.6).
/// The SoC supplies the bus and return address; active state changes only after stacking.
pub fn take_exception<P: V6mProfile, Ctx, B: BusAccessor<Ctx>, const N: usize>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    scs: &mut Scs<N>,
    exception: Exception,
    return_address: u32,
) -> Result<(), ExceptionError> {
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
    let vector = bus.read32(
        ctx,
        scs.nvic.vtor().wrapping_add(exception.number() as u32 * 4),
    )?;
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
        bus.write32(ctx, frame_sp.wrapping_add(i as u32 * 4), value)?;
    }
    if state.mode == ExecMode::Handler || state.control & 2 == 0 {
        state.sp_main = frame_sp;
    } else {
        state.sp_process = frame_sp;
    }
    state.control &= !2;
    state.lr = exc_return;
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
    if let Some(observe) = state.observe.as_deref_mut() {
        observe.entry(exception.number() as u16, return_address, state.reg.pc);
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
    scs: &mut Scs<N>,
    exc_return: u32,
) -> Result<bool, ExceptionError> {
    if !is_exc_return(exc_return) || state.mode != ExecMode::Handler {
        return Ok(false);
    }
    if !matches!(
        exc_return,
        EXC_RETURN_HANDLER_MSP | EXC_RETURN_THREAD_MSP | EXC_RETURN_THREAD_PSP
    ) {
        return Err(ExceptionError::InvalidReturn);
    }
    let psp = exc_return == EXC_RETURN_THREAD_PSP;
    let sp = if psp { state.sp_process } else { state.sp_main };
    let mut frame = [0; 8];
    for (i, word) in frame.iter_mut().enumerate() {
        *word = bus.read32(ctx, sp.wrapping_add(i as u32 * 4))?;
    }
    let stacked_ipsr = (frame[7] & 0x3f) as u8;
    if (exc_return == EXC_RETURN_HANDLER_MSP) != (stacked_ipsr != 0) {
        return Err(ExceptionError::InvalidReturn);
    }
    let active_count = scs.active_exception_count();
    if (exc_return == EXC_RETURN_HANDLER_MSP && active_count <= 1)
        || (exc_return != EXC_RETURN_HANDLER_MSP && active_count != 1)
    {
        return Err(ExceptionError::InvalidReturn);
    }
    if exc_return == EXC_RETURN_HANDLER_MSP {
        let Some(stacked_exception) = Exception::from_number(stacked_ipsr) else {
            return Err(ExceptionError::InvalidReturn);
        };
        if stacked_ipsr == state.ipsr || !scs.is_active(stacked_exception) {
            return Err(ExceptionError::InvalidReturn);
        }
    }
    if let Some(active) = Exception::from_number(state.ipsr) {
        match active {
            Exception::Irq(irq) => scs.nvic.clear_active(irq),
            _ => scs.scb.clear_active(active),
        }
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
    state.mode = if stacked_ipsr == 0 {
        ExecMode::Thread
    } else {
        ExecMode::Handler
    };
    state.control = (state.control & !2) | (u8::from(psp) << 1);
    if let Some(observe) = state.observe.as_deref_mut() {
        observe.return_to(state.reg.pc);
    }
    Ok(true)
}

/// Architectural EXC_RETURN values and pattern detection (ARMv6-M B1.5.8).
pub use super::exc_return::{
    EXC_RETURN_HANDLER_MSP, EXC_RETURN_THREAD_MSP, EXC_RETURN_THREAD_PSP, is_exc_return,
};

#[cfg(test)]
mod tests {
    use super::super::CortexM0Plus;
    use super::*;
    use essiun_core::bus::MockBus;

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
