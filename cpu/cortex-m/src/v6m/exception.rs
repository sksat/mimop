use essiun_core::bus::BusAccessor;

use super::V6mProfile;
use super::nvic::Nvic;
use super::scs::{Exception, Scs};
use super::state::{CpuState, ExecMode};

#[derive(Debug, Clone, PartialEq, Eq)]
/// ARMv6-M B1.5 exception entry/return failure; bus faults stay emulator stops.
pub enum ExceptionError {
    Bus(essiun_core::bus::BusError),
    InvalidReturn,
    InvalidState,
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

/// Stack the interrupted context before changing architectural register state.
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
    Ok(())
}

/// Address of the eight-word basic frame, including the alignment word.
pub fn exception_frame_sp(sp: u32) -> u32 {
    sp.wrapping_sub(32 + (sp & 4))
}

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
    Ok(true)
}

pub use super::exc_return::{
    EXC_RETURN_HANDLER_MSP, EXC_RETURN_THREAD_MSP, EXC_RETURN_THREAD_PSP, is_exc_return,
};

/// Exception number for external IRQs: IRQ0 = exception 16, IRQ1 = 17, etc.
pub fn irq_to_exception_number(irq: u8) -> u8 {
    irq + 16
}

/// Perform exception entry: push stack frame, read vector, switch to Handler mode.
///
/// Returns `Ok(())` on success.
pub fn exception_entry<P: V6mProfile, Ctx, B: BusAccessor<Ctx>, const N: usize>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic<N>,
    irq: u8,
) -> Result<(), essiun_core::bus::BusError> {
    let exception_number = irq_to_exception_number(irq);

    // Determine which SP to use for stacking
    let frame_sp = state.sp();

    // Compute EXC_RETURN value
    let exc_return = if state.mode == ExecMode::Handler {
        EXC_RETURN_HANDLER_MSP
    } else if state.control & 0x02 != 0 {
        EXC_RETURN_THREAD_PSP
    } else {
        EXC_RETURN_THREAD_MSP
    };

    // Push exception frame (8 words, descending)
    // Stack frame layout (low to high address):
    // SP+0: R0, SP+4: R1, SP+8: R2, SP+12: R3
    // SP+16: R12, SP+20: LR, SP+24: return PC, SP+28: xPSR
    let new_sp = frame_sp.wrapping_sub(32); // 8 * 4 bytes

    // Return address: current PC + width of current instruction
    // Since we call this before the instruction is "retired", the caller
    // should have set up the return PC already. We'll use state.pc as-is
    // (the instruction after the currently-executing one, or the interrupted one).
    let return_pc = state.pc;

    bus.write32(ctx, new_sp, state.r[0])?;
    bus.write32(ctx, new_sp.wrapping_add(4), state.r[1])?;
    bus.write32(ctx, new_sp.wrapping_add(8), state.r[2])?;
    bus.write32(ctx, new_sp.wrapping_add(12), state.r[3])?;
    bus.write32(ctx, new_sp.wrapping_add(16), state.read_reg(12))?;
    bus.write32(ctx, new_sp.wrapping_add(20), state.lr)?;
    bus.write32(ctx, new_sp.wrapping_add(24), return_pc)?;
    bus.write32(ctx, new_sp.wrapping_add(28), state.xpsr())?;

    // Update SP
    if state.mode == ExecMode::Handler || state.control & 0x02 == 0 {
        state.sp_main = new_sp;
    } else {
        state.sp_process = new_sp;
    }

    // Set LR to EXC_RETURN
    state.lr = exc_return;

    // Read vector from vector table
    let vector_addr = nvic.vtor().wrapping_add((exception_number as u32) * 4);
    let vector = bus.read32(ctx, vector_addr)?;

    // Set PC to handler (clear Thumb bit)
    state.pc = vector & !1;

    // Switch to Handler mode
    state.mode = ExecMode::Handler;

    // Update NVIC state
    nvic.clear_pending(irq);
    nvic.set_active(irq);

    Ok(())
}

/// Perform exception return: detect EXC_RETURN on BX, unstack, restore mode.
///
/// Returns `true` if the value was an EXC_RETURN and exception return was performed.
pub fn exception_return<P: V6mProfile, Ctx, B: BusAccessor<Ctx>, const N: usize>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    _nvic: &mut Nvic<N>,
    exc_return: u32,
) -> Result<bool, essiun_core::bus::BusError> {
    if !is_exc_return(exc_return) {
        return Ok(false);
    }

    // Determine which SP to unstack from based on EXC_RETURN value
    let use_psp = exc_return & 0x04 != 0; // bit 2: 0=MSP, 1=PSP
    let frame_sp = if use_psp {
        state.sp_process
    } else {
        state.sp_main
    };

    // Pop exception frame
    let r0 = bus.read32(ctx, frame_sp)?;
    let r1 = bus.read32(ctx, frame_sp.wrapping_add(4))?;
    let r2 = bus.read32(ctx, frame_sp.wrapping_add(8))?;
    let r3 = bus.read32(ctx, frame_sp.wrapping_add(12))?;
    let r12 = bus.read32(ctx, frame_sp.wrapping_add(16))?;
    let lr = bus.read32(ctx, frame_sp.wrapping_add(20))?;
    let return_pc = bus.read32(ctx, frame_sp.wrapping_add(24))?;
    let xpsr = bus.read32(ctx, frame_sp.wrapping_add(28))?;

    // Restore registers
    state.r[0] = r0;
    state.r[1] = r1;
    state.r[2] = r2;
    state.r[3] = r3;
    state.write_reg(12, r12);
    state.lr = lr;
    state.pc = return_pc;
    state.restore_xpsr(xpsr);

    // Update SP
    let new_sp = frame_sp.wrapping_add(32);
    if use_psp {
        state.sp_process = new_sp;
    } else {
        state.sp_main = new_sp;
    }

    // Determine return mode from EXC_RETURN
    let return_to_handler = exc_return & 0x08 == 0; // bit 3: 0=Handler, 1=Thread
    state.mode = if return_to_handler {
        ExecMode::Handler
    } else {
        ExecMode::Thread
    };

    // Active bit clearing is handled by the caller (system.rs) using the
    // active exception stack, which tracks nesting order for correct
    // per-exception clearing on return.

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::CortexM0Plus;
    use super::*;
    use essiun_core::bus::MockBus;

    type CpuState = super::CpuState<CortexM0Plus>;
    type Registers = super::super::Registers<CortexM0Plus>;
    type Nvic = super::Nvic<26>;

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

    fn setup_for_irq() -> (CpuState, MockBus, Nvic) {
        let mut bus = MockBus::new(0x20000000, 0x42000);
        let state = CpuState {
            reg: Registers {
                pc: 0x20001000,
                sp_main: 0x20040000,
                r: {
                    let mut r = [0u32; 13];
                    r[0] = 0x11;
                    r[1] = 0x22;
                    r[2] = 0x33;
                    r[3] = 0x44;
                    r
                },
                lr: 0xAAAA,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut nvic = Nvic::new();
        // Set up vector table at VTOR=0x20000000
        // IRQ0 = exception 16, vector at offset 16*4 = 64 = 0x40
        let handler_addr: u32 = 0x20002001; // Thumb bit set
        bus.load(0x20000040, &handler_addr.to_le_bytes());
        nvic.write_reg(0xE000ED08, 0x20000000); // VTOR

        nvic.write_reg(0xE000E100, 1); // enable IRQ0
        nvic.set_pending(0);

        (state, bus, nvic)
    }

    #[test]
    fn exception_entry_stacks_and_vectors() {
        let (mut state, mut bus, mut nvic) = setup_for_irq();
        let old_pc = state.pc;
        let old_lr = state.lr;
        let old_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, 0).unwrap();

        // PC should be at handler
        assert_eq!(state.pc, 0x20002000);
        // Mode should be Handler
        assert_eq!(state.mode, ExecMode::Handler);
        // LR should be EXC_RETURN (Thread + MSP)
        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP);
        // SP should be decremented by 32
        assert_eq!(state.sp(), old_sp - 32);

        // Verify stack frame
        let frame_sp = state.sp();
        assert_eq!(bus.read32(&(), frame_sp).unwrap(), 0x11); // R0
        assert_eq!(bus.read32(&(), frame_sp + 4).unwrap(), 0x22); // R1
        assert_eq!(bus.read32(&(), frame_sp + 8).unwrap(), 0x33); // R2
        assert_eq!(bus.read32(&(), frame_sp + 12).unwrap(), 0x44); // R3
        assert_eq!(bus.read32(&(), frame_sp + 20).unwrap(), old_lr); // LR
        assert_eq!(bus.read32(&(), frame_sp + 24).unwrap(), old_pc); // return PC

        // NVIC state
        assert!(!nvic.read_reg(0xE000E200).unwrap() & 1 != 0); // pending cleared
    }

    #[test]
    fn exception_return_unstacks() {
        let (mut state, mut bus, mut nvic) = setup_for_irq();

        // Enter exception
        exception_entry(&mut state, &mut bus, &(), &mut nvic, 0).unwrap();
        let saved_pc = 0x20001000; // original PC

        // Simulate handler modifying registers
        state.r[0] = 0xFF;
        state.r[1] = 0xEE;

        // Return from exception
        let exc_return = state.lr;
        let result = exception_return(&mut state, &mut bus, &(), &mut nvic, exc_return).unwrap();
        assert!(result);

        // Registers restored
        assert_eq!(state.r[0], 0x11);
        assert_eq!(state.r[1], 0x22);
        assert_eq!(state.r[2], 0x33);
        assert_eq!(state.r[3], 0x44);
        assert_eq!(state.pc, saved_pc);
        assert_eq!(state.mode, ExecMode::Thread);
        // SP restored
        assert_eq!(state.sp(), 0x20040000);
    }

    #[test]
    fn nested_irq_preemption() {
        let mut bus = MockBus::new(0x20000000, 0x42000);
        let mut state = CpuState {
            reg: Registers {
                pc: 0x20001000,
                sp_main: 0x20040000,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000ED08, 0x20000000);

        // IRQ0 handler at 0x20002000, IRQ1 handler at 0x20003000
        let handler0: u32 = 0x20002001;
        let handler1: u32 = 0x20003001;
        bus.load(0x20000040, &handler0.to_le_bytes()); // exception 16
        bus.load(0x20000044, &handler1.to_le_bytes()); // exception 17

        // Enable both, IRQ1 higher priority (lower value)
        nvic.write_reg(0xE000E100, 0x03);
        // IRQ0 priority=2 (0x80), IRQ1 priority=0 (0x00)
        nvic.write_reg(0xE000E400, 0x0080);

        // Enter IRQ0
        nvic.set_pending(0);
        exception_entry(&mut state, &mut bus, &(), &mut nvic, 0).unwrap();
        assert_eq!(state.pc, 0x20002000);
        assert_eq!(state.mode, ExecMode::Handler);
        let sp_after_irq0 = state.sp();

        // Now IRQ1 fires (higher priority, can preempt)
        nvic.set_pending(1);
        // Check that IRQ1 can preempt IRQ0 (IRQ0 priority=2, IRQ1 priority=0)
        let result = nvic.highest_pending_irq(false, 2);
        assert_eq!(result, Some((1, 0)));

        exception_entry(&mut state, &mut bus, &(), &mut nvic, 1).unwrap();
        assert_eq!(state.pc, 0x20003000);
        assert_eq!(state.lr, EXC_RETURN_HANDLER_MSP); // nested
        assert!(state.sp() < sp_after_irq0); // SP decremented further
    }
}
