//! Security states of the Armv8-M Security Extension: the registers that are
//! banked between them and the instructions that cross from one to the other.
//!
//! [`Registers`] always holds the bank of the current state, so that ordinary
//! execution needs no security check. A SoC profile with the extension keeps
//! the other bank in its [`SecurityState`]; [`CpuState::set_non_secure`]
//! exchanges the two.

use super::coproc_access;
use super::decode::DecodedInsn;
use super::execute::{CONTROL_SFPA, CpuError, check_sp_limit};
use super::profile::{SecurityState, V7mProfile};
use super::state::{CpuState, ExecMode, Registers};
use mimop::bus::BusAccessor;

/// LR value of a Secure-to-Non-secure call; a branch to it returns to Secure.
pub const FNC_RETURN: u32 = 0xFEFF_FFFF;

/// CONTROL.nPRIV and CONTROL.SPSEL. FPCA is shared and SFPA is Secure only.
pub(super) const CONTROL_BANKED: u8 = 3;

/// True for both forms of FNC_RETURN (a load to PC may clear bit 0).
pub fn is_fnc_return(value: u32) -> bool {
    value | 1 == FNC_RETURN
}

/// The registers each security state has for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct BankedRegisters {
    pub sp_main: u32,
    pub sp_process: u32,
    pub msplim: u32,
    pub psplim: u32,
    pub primask: bool,
    pub basepri: u8,
    pub faultmask: bool,
    /// CONTROL.nPRIV and CONTROL.SPSEL.
    pub control: u8,
}

impl BankedRegisters {
    /// Whether an exception handler or Thread mode with SPSEL clear uses MSP.
    fn sp_is_main(&self, mode: ExecMode) -> bool {
        mode == ExecMode::Handler || self.control & 2 == 0
    }

    pub fn sp(&self, mode: ExecMode) -> u32 {
        if self.sp_is_main(mode) {
            self.sp_main
        } else {
            self.sp_process
        }
    }

    pub fn sp_mut(&mut self, mode: ExecMode) -> &mut u32 {
        if self.sp_is_main(mode) {
            &mut self.sp_main
        } else {
            &mut self.sp_process
        }
    }

    pub fn sp_limit(&self, mode: ExecMode) -> u32 {
        if self.sp_is_main(mode) {
            self.msplim
        } else {
            self.psplim
        }
    }

    pub fn is_privileged(&self, mode: ExecMode) -> bool {
        mode == ExecMode::Handler || self.control & 1 == 0
    }
}

/// The current security state and the registers of the other one.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SecurityBank {
    non_secure: bool,
    other: BankedRegisters,
}

/// What the system around a core must know about its security state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SecurityContext {
    pub non_secure: bool,
    /// Interrupt masks of the state the core is not in.
    pub other_primask: bool,
    pub other_basepri: u8,
    pub other_faultmask: bool,
    /// Whether the current mode is privileged in the other state.
    pub other_privileged: bool,
}

impl Default for SecurityContext {
    fn default() -> Self {
        Self {
            non_secure: false,
            other_primask: false,
            other_basepri: 0,
            other_faultmask: false,
            other_privileged: true,
        }
    }
}

/// Cause of a SecureFault, one bit of SFSR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SecureFaultCause {
    /// INVEP: Non-secure code entered Secure memory without an SG.
    InvalidEntry,
    /// INVIS: wrong integrity signature in an exception stack frame.
    InvalidSignature,
    /// INVER: invalid EXC_RETURN for the security state.
    InvalidReturn,
    /// AUVIOL: Non-secure access to Secure memory.
    Attribution { address: u32 },
    /// INVTRAN: Secure code branched to Non-secure memory.
    InvalidTransition,
    /// LSPERR: a deferred save of floating-point registers was refused.
    LazySave { address: u32 },
    /// LSERR: VLSTM while a deferred save is outstanding.
    LazyState,
}

impl SecureFaultCause {
    /// The SFSR bits this cause sets, without SFARVALID.
    pub const fn sfsr(self) -> u8 {
        match self {
            Self::InvalidEntry => 1 << 0,
            Self::InvalidSignature => 1 << 1,
            Self::InvalidReturn => 1 << 2,
            Self::Attribution { .. } => 1 << 3,
            Self::InvalidTransition => 1 << 4,
            Self::LazySave { .. } => 1 << 5,
            Self::LazyState => 1 << 7,
        }
    }

    /// The address latched in SFAR.
    pub const fn address(self) -> Option<u32> {
        match self {
            Self::Attribution { address } | Self::LazySave { address } => Some(address),
            _ => None,
        }
    }
}

impl<P: V7mProfile> Registers<P> {
    fn banked(&self) -> BankedRegisters {
        BankedRegisters {
            sp_main: self.sp_main(),
            sp_process: self.sp_process(),
            msplim: self.msplim,
            psplim: self.psplim,
            primask: self.primask,
            basepri: self.basepri,
            faultmask: self.faultmask,
            control: self.control() & CONTROL_BANKED,
        }
    }

    fn set_banked(&mut self, bank: &BankedRegisters) {
        self.set_control(self.control() & !CONTROL_BANKED | bank.control);
        self.set_sp_main(bank.sp_main);
        self.set_sp_process(bank.sp_process);
        self.msplim = bank.msplim;
        self.psplim = bank.psplim;
        self.primask = bank.primask;
        self.basepri = bank.basepri;
        self.faultmask = bank.faultmask;
    }
}

impl<P: V7mProfile> CpuState<P> {
    /// Whether the processor is in Non-secure state.
    #[inline(always)]
    pub fn is_non_secure(&self) -> bool {
        self.coproc.bank().is_some_and(|bank| bank.non_secure)
    }

    /// Change the security state. Without the extension this does nothing.
    pub fn set_non_secure(&mut self, non_secure: bool) {
        let Some(bank) = self.coproc.bank_mut() else {
            return;
        };
        if bank.non_secure == non_secure {
            return;
        }
        bank.non_secure = non_secure;
        let entered = std::mem::replace(&mut bank.other, self.reg.banked());
        self.reg.set_banked(&entered);
    }

    pub fn security_context(&self) -> SecurityContext {
        let non_secure = self.is_non_secure();
        let other = self.security_bank(!non_secure);
        SecurityContext {
            non_secure,
            other_primask: other.primask,
            other_basepri: other.basepri,
            other_faultmask: other.faultmask,
            other_privileged: other.is_privileged(self.mode()),
        }
    }

    /// The banked registers of one security state.
    pub fn security_bank(&self, non_secure: bool) -> BankedRegisters {
        match self.coproc.bank() {
            Some(bank) if bank.non_secure != non_secure => bank.other,
            Some(_) => self.reg.banked(),
            None if non_secure => BankedRegisters::default(),
            None => self.reg.banked(),
        }
    }

    /// Change the banked registers of one security state.
    pub fn update_security_bank<R>(
        &mut self,
        non_secure: bool,
        update: impl FnOnce(&mut BankedRegisters) -> R,
    ) -> R {
        match self.coproc.bank_mut() {
            Some(bank) if bank.non_secure != non_secure => update(&mut bank.other),
            None if non_secure => update(&mut BankedRegisters::default()),
            _ => {
                let mut bank = self.reg.banked();
                let result = update(&mut bank);
                self.reg.set_banked(&bank);
                result
            }
        }
    }
}

/// MRS of a register whose name ends in `_NS`.
#[cold]
#[inline(never)]
pub(super) fn read_ns_register<P: V7mProfile>(state: &CpuState<P>, sysm: u8) -> u32 {
    if state.is_non_secure() {
        return 0;
    }
    let bank = state.security_bank(true);
    match sysm {
        0x94 => u32::from(bank.control | state.control() & super::execute::CONTROL_FPCA),
        0x98 => bank.sp(state.mode()),
        _ if !coproc_access::is_privileged(state) => 0,
        0x88 => bank.sp_main,
        0x89 => bank.sp_process,
        0x8A => bank.msplim,
        0x8B => bank.psplim,
        0x90 => u32::from(bank.primask),
        0x91 => u32::from(bank.basepri),
        0x93 => u32::from(bank.faultmask),
        _ => 0,
    }
}

/// MSR of a register whose name ends in `_NS`.
#[cold]
#[inline(never)]
pub(super) fn write_ns_register<P: V7mProfile>(
    state: &mut CpuState<P>,
    sysm: u8,
    value: u32,
) -> Result<(), CpuError<P>> {
    if state.is_non_secure() {
        return Ok(());
    }
    let mode = state.mode();
    if sysm == 0x98 {
        // The only MSR to a stack pointer that the limit applies to.
        let limit = state.security_bank(true).sp_limit(mode);
        if value < limit {
            return Err(CpuError::NonSecureStackLimit { sp: value, limit });
        }
        state.update_security_bank(true, |bank| *bank.sp_mut(mode) = value & !3);
        return Ok(());
    }
    if !coproc_access::is_privileged(state) {
        return Ok(());
    }
    if sysm == 0x94 && value & u32::from(super::execute::CONTROL_FPCA) != 0 {
        state.set_control_bits(super::execute::CONTROL_FPCA);
    } else if sysm == 0x94 {
        state.clear_control_bits(super::execute::CONTROL_FPCA);
    }
    let may_set_faultmask = super::execute::faultmask_settable(state);
    state.update_security_bank(true, |bank| match sysm {
        0x88 => bank.sp_main = value & !3,
        0x89 => bank.sp_process = value & !3,
        0x8A => bank.msplim = value & !7,
        0x8B => bank.psplim = value & !7,
        0x90 => bank.primask = value & 1 != 0,
        0x91 => bank.basepri = value as u8 & super::BASEPRI_MASK,
        0x93 if value & 1 == 0 || may_set_faultmask => bank.faultmask = value & 1 != 0,
        0x94 => bank.control = value as u8 & CONTROL_BANKED,
        _ => {}
    });
    Ok(())
}

/// BXNS, BLXNS and SG. Kept out of the hot match: they are rare, and the
/// fused loops inline it.
#[cold]
#[inline(never)]
pub(super) fn execute_transition<Ctx, B: BusAccessor<Ctx>, P: V7mProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    let (rm, call) = match *insn {
        DecodedInsn::Bxns { rm } => (rm, false),
        DecodedInsn::Blxns { rm } => (rm, true),
        _ => {
            secure_gateway(state, bus, ctx);
            return Ok(true);
        }
    };
    if state.is_non_secure() {
        return Err(CpuError::UndefinedInstruction {
            halfword: if call { 0x4784 } else { 0x4704 } | u16::from(rm) << 3,
        });
    }
    let target = state.read_reg(rm);
    let link = state.pc().wrapping_add(2) | 1;
    if !state.coproc.enabled() || target & 1 != 0 {
        if call {
            super::execute::blx_write_pc(state, target, link)?;
        } else {
            super::execute::bx_write_pc(state, target)?;
        }
        return Ok(false);
    }
    let exception_return = state.mode() == ExecMode::Handler && target >= 0xFF00_0000;
    if !call && (is_fnc_return(target) || exception_return) {
        state.set_pc(target);
        return Ok(false);
    }
    if call {
        let frame = (state.sp() & !7).wrapping_sub(8);
        check_sp_limit(state, bus, ctx, state.sp_is_main(), frame)?;
        let status = u32::from(state.exception_number)
            | u32::from(state.control() & CONTROL_SFPA != 0) << 20;
        if !bus.write_words_fast(ctx, frame, &[link, status]) {
            super::execute::preflight_words(bus, ctx, frame, 2, mimop::bus::BusAccessKind::Write)?;
            bus.write32(ctx, frame, link)?;
            bus.write32(ctx, frame.wrapping_add(4), status)?;
        }
        state.set_sp(frame);
        state.set_lr(FNC_RETURN);
        // A Non-secure function must not learn which Secure handler called it.
        if state.mode() == ExecMode::Handler {
            state.exception_number = 1;
        }
    }
    state.clear_control_bits(CONTROL_SFPA);
    state.set_non_secure(true);
    bus.security_changed(ctx);
    state.set_pc(target & !1);
    Ok(false)
}

fn secure_gateway<Ctx, B: BusAccessor<Ctx>, P: V7mProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
) {
    if !state.coproc.enabled() {
        return;
    }
    if state.is_non_secure() {
        if bus.is_non_secure_instruction(ctx, state.pc()) {
            return;
        }
        let link = state.lr() & !1;
        state.set_lr(link);
        state.clear_control_bits(CONTROL_SFPA);
        state.set_non_secure(false);
        bus.security_changed(ctx);
    }
    state.it_state = 0;
}

impl<P: V7mProfile> CpuState<P> {
    /// The Secure stack frame that a return to [`FNC_RETURN`] uses: the
    /// return address and a word of the RETPSR format.
    pub fn function_return_frame(&self) -> u32 {
        self.security_bank(false).sp(self.mode())
    }

    /// Return from a Non-secure function to its Secure caller (the
    /// FunctionReturn pseudocode), given the two words of the frame. False if
    /// the frame does not fit the current mode: then nothing changes, and the
    /// result is an INVPC UsageFault.
    pub fn return_from_function(&mut self, [pc, status]: [u32; 2]) -> bool {
        let number = (status & 0x1ff) as u16;
        let consistent = match self.exception_number {
            0 => number == 0,
            1 => number != 0,
            _ => false,
        };
        if !consistent {
            return false;
        }
        let (mode, frame) = (self.mode(), self.function_return_frame());
        self.set_non_secure(false);
        self.update_security_bank(false, |bank| *bank.sp_mut(mode) = frame.wrapping_add(8));
        self.exception_number = number;
        if status & 1 << 20 != 0 {
            self.set_control_bits(CONTROL_SFPA);
        } else {
            self.clear_control_bits(CONTROL_SFPA);
        }
        self.it_state = 0;
        self.epsr_t = pc & 1 != 0;
        self.set_pc(pc & !1);
        true
    }
}

#[cfg(test)]
pub(super) mod test_profile {
    use super::*;
    use crate::v7m::{FpExtension, MainlineArch};

    /// A core with the Security Extension that a test can turn off.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct SecurityProfile;

    impl V7mProfile for SecurityProfile {
        const SECURE: bool = true;
        const ARCH: MainlineArch = MainlineArch::V8MMainline;
        const FPU: FpExtension = FpExtension::FPv5Sp;
        type CoprocState = Option<SecurityBank>;
        type CoprocFaultKind = crate::v7m::cortex_m33::CortexM33CoprocFault;
        type Ports<'a> = ();

        fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
            _state: &mut CpuState<Self>,
            _bus: &mut B,
            _ctx: &Ctx,
            _ports: &mut Self::Ports<'_>,
            _insn: &DecodedInsn,
        ) -> Result<bool, CpuError<Self>> {
            Err(CpuError::NoCoprocessor)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_profile::SecurityProfile;
    use super::*;
    use crate::v7m::execute::execute_one;
    use mimop::bus::MockBus;

    const CODE: u32 = 0x2000_0000;
    const SECURE_SP: u32 = CODE + 0x400;
    const NON_SECURE_SP: u32 = CODE + 0x800;
    const TARGET: u32 = CODE + 0x100;

    type Cpu = CpuState<SecurityProfile>;

    fn setup(code: &[u16]) -> (Cpu, MockBus) {
        let mut cpu = Cpu {
            coproc: Some(SecurityBank::default()),
            ..Default::default()
        };
        let mut bus = MockBus::new(CODE, 0x1000);
        for (i, half) in code.iter().enumerate() {
            bus.load(CODE + 2 * i as u32, &half.to_le_bytes());
        }
        cpu.set_pc(CODE);
        cpu.set_sp_main(SECURE_SP);
        cpu.update_security_bank(true, |bank| bank.sp_main = NON_SECURE_SP);
        (cpu, bus)
    }

    fn run(cpu: &mut Cpu, bus: &mut MockBus) -> Result<(), CpuError<SecurityProfile>> {
        execute_one(cpu, bus, &()).map(|_| ())
    }

    #[test]
    fn each_state_keeps_its_own_registers() {
        let (mut cpu, _) = setup(&[]);
        cpu.set_sp_process(0x2000_1000);
        cpu.msplim = 0x2000_0100;
        cpu.psplim = 0x2000_0200;
        cpu.primask = true;
        cpu.basepri = 0x40;
        cpu.faultmask = true;
        cpu.set_control(0xF);
        let secure = cpu.security_bank(false);
        cpu.set_non_secure(true);
        assert!(cpu.is_non_secure());
        assert_eq!(cpu.sp(), NON_SECURE_SP);
        assert_eq!(
            (
                cpu.msplim,
                cpu.psplim,
                cpu.primask,
                cpu.basepri,
                cpu.faultmask
            ),
            (0, 0, false, 0, false)
        );
        // FPCA and SFPA belong to the processor, not to a bank.
        assert_eq!(cpu.control(), 0xC);
        assert_eq!(cpu.security_bank(false), secure);
        cpu.set_non_secure(false);
        assert_eq!(cpu.security_bank(false), secure);
        assert_eq!(cpu.control(), 0xF);
    }

    /// MSR then MRS of each `_NS` register from Secure state (DDI0553, MRS and
    /// MSR), then the same MRS from Non-secure state.
    #[test]
    fn secure_code_reaches_the_non_secure_registers() {
        for (sysm, written, read) in [
            (0x88u16, 0x2000_0903u32, 0x2000_0900u32),
            (0x89, 0x2000_0A03, 0x2000_0A00),
            (0x8A, 0x2000_0507, 0x2000_0500),
            (0x8B, 0x2000_0607, 0x2000_0600),
            (0x90, 3, 1),
            (0x91, 0xFF, 0xF0),
            (0x93, 3, 1),
            (0x94, 0xF, 7),
            (0x98, 0x2000_0703, 0x2000_0700),
        ] {
            // MSR sysm, R0; MRS R1, sysm
            let code = [0xF380, 0x8800 | sysm, 0xF3EF, 0x8100 | sysm];
            let (mut cpu, mut bus) = setup(&code);
            cpu.r[0] = written;
            let secure = cpu.security_bank(false);
            run(&mut cpu, &mut bus).unwrap();
            run(&mut cpu, &mut bus).unwrap();
            assert_eq!(cpu.r[1], read, "sysm {sysm:#x}");
            assert_eq!(cpu.security_bank(false), secure, "sysm {sysm:#x}");

            cpu.set_non_secure(true);
            let before = cpu.clone();
            cpu.r[0] = 0;
            cpu.set_pc(CODE);
            run(&mut cpu, &mut bus).unwrap();
            run(&mut cpu, &mut bus).unwrap();
            assert_eq!(cpu.r[1], 0, "sysm {sysm:#x}");
            assert_eq!(cpu.coproc, before.coproc);
            assert_eq!(cpu.security_bank(true), before.security_bank(true));
        }
    }

    #[test]
    fn sp_ns_is_checked_against_its_limit() {
        let (mut cpu, mut bus) = setup(&[0xF380, 0x8898]);
        cpu.update_security_bank(true, |bank| bank.msplim = 0x2000_0600);
        cpu.r[0] = 0x2000_05F8;
        assert_eq!(
            run(&mut cpu, &mut bus),
            Err(CpuError::NonSecureStackLimit {
                sp: 0x2000_05F8,
                limit: 0x2000_0600
            })
        );
        assert_eq!(cpu.security_bank(true).sp_main, NON_SECURE_SP);
    }

    #[test]
    fn unprivileged_secure_code_sees_only_control_ns_and_sp_ns() {
        let (mut cpu, _) = setup(&[]);
        cpu.set_control(1);
        cpu.update_security_bank(true, |bank| {
            bank.primask = true;
            bank.control = 1;
        });
        assert_eq!(read_ns_register(&cpu, 0x88), 0);
        assert_eq!(read_ns_register(&cpu, 0x90), 0);
        assert_eq!(read_ns_register(&cpu, 0x94), 1);
        assert_eq!(read_ns_register(&cpu, 0x98), NON_SECURE_SP);
        write_ns_register(&mut cpu, 0x90, 0).unwrap();
        write_ns_register(&mut cpu, 0x94, 0).unwrap();
        assert_eq!(cpu.security_bank(true).control, 1);
        assert!(cpu.security_bank(true).primask);
    }

    #[test]
    fn bxns_enters_non_secure_state_only_with_bit_0_clear() {
        for (target, non_secure) in [(TARGET, true), (TARGET | 1, false)] {
            let (mut cpu, mut bus) = setup(&[0x4704]); // BXNS R0
            cpu.r[0] = target;
            cpu.set_control(CONTROL_SFPA);
            let link = cpu.lr();
            run(&mut cpu, &mut bus).unwrap();
            assert_eq!(cpu.pc(), TARGET);
            assert_eq!(cpu.is_non_secure(), non_secure);
            assert_eq!(cpu.control() & CONTROL_SFPA == 0, non_secure);
            assert_eq!(cpu.lr(), link);
        }
    }

    #[test]
    fn a_non_secure_call_returns_through_the_secure_stack() {
        for handler in [false, true] {
            let (mut cpu, mut bus) = setup(&[0x4784]); // BLXNS R0
            bus.load(TARGET, &0x4770u16.to_le_bytes()); // BX LR
            cpu.r[0] = TARGET;
            cpu.set_control(CONTROL_SFPA);
            if handler {
                cpu.set_mode(ExecMode::Handler);
                cpu.exception_number = 15;
            }
            run(&mut cpu, &mut bus).unwrap();
            assert!(cpu.is_non_secure());
            assert_eq!(cpu.lr(), FNC_RETURN);
            assert_eq!(cpu.exception_number, u16::from(handler));
            assert_eq!(cpu.security_bank(false).sp_main, SECURE_SP - 8);
            assert_eq!(bus.peek_u32(SECURE_SP - 8), CODE + 3);
            assert_eq!(
                bus.peek_u32(SECURE_SP - 4),
                1 << 20 | if handler { 15 } else { 0 }
            );

            run(&mut cpu, &mut bus).unwrap();
            assert!(is_fnc_return(cpu.pc()));
            assert_eq!(cpu.function_return_frame(), SECURE_SP - 8);
            let frame = [SECURE_SP - 8, SECURE_SP - 4].map(|a| bus.peek_u32(a));
            assert!(cpu.return_from_function(frame));
            assert!(!cpu.is_non_secure());
            assert_eq!(cpu.pc(), CODE + 2);
            assert_eq!(cpu.sp(), SECURE_SP);
            assert_eq!(cpu.exception_number, if handler { 15 } else { 0 });
            assert_eq!(cpu.control() & CONTROL_SFPA, CONTROL_SFPA);
        }
    }

    #[test]
    fn a_call_below_the_secure_stack_limit_stores_nothing() {
        let (mut cpu, mut bus) = setup(&[0x4784]);
        cpu.r[0] = TARGET;
        cpu.msplim = SECURE_SP;
        assert!(matches!(
            run(&mut cpu, &mut bus),
            Err(CpuError::StackLimit { .. })
        ));
        assert!(!cpu.is_non_secure());
        assert_eq!(cpu.sp(), SECURE_SP);
        assert_eq!(bus.peek_u32(SECURE_SP - 8), 0);
    }

    #[test]
    fn a_function_return_checks_the_stacked_exception_number() {
        for (current, stacked, ok) in [(0, 0, true), (0, 15, false), (1, 0, false), (1, 15, true)] {
            let (mut cpu, _) = setup(&[]);
            if current != 0 {
                cpu.set_mode(ExecMode::Handler);
            }
            cpu.exception_number = current;
            cpu.set_non_secure(true);
            let before = cpu.clone();
            assert_eq!(cpu.return_from_function([CODE | 1, stacked]), ok);
            if ok {
                assert!(!cpu.is_non_secure());
            } else {
                assert_eq!(cpu, before);
            }
        }
    }

    #[test]
    fn sg_enters_secure_state_and_marks_the_link_register() {
        let (mut cpu, mut bus) = setup(&[0xE97F, 0xE97F]);
        cpu.set_non_secure(true);
        cpu.set_lr(TARGET | 1);
        run(&mut cpu, &mut bus).unwrap();
        assert!(!cpu.is_non_secure());
        assert_eq!(cpu.lr(), TARGET);
        assert_eq!(cpu.pc(), CODE + 4);
        assert_eq!(cpu.sp(), SECURE_SP);
    }

    #[test]
    fn non_secure_code_cannot_execute_bxns() {
        for code in [0x4704, 0x4784] {
            let (mut cpu, mut bus) = setup(&[code]);
            cpu.r[0] = TARGET;
            cpu.set_non_secure(true);
            assert_eq!(
                run(&mut cpu, &mut bus),
                Err(CpuError::UndefinedInstruction { halfword: code })
            );
        }
    }
}
