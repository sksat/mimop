use mimop_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, CpuAccessMode};

use super::coproc_access;
use super::decode::{
    self, DataProcOp, DecodedInsn, HintOp, ImmShift, LoadStoreOp, ShiftType, thumb_expand_imm_c,
};
use super::decode_cache::{DecodeCache, Decoder, Entry, InsnFlags, NoCache};
use super::exc_return;
use super::fetch_policy::{DirectFetch, FetchPolicy};
use super::fp_regs::{FPCAR_MASK, FPDSCR_MASK, fpccr};
use super::profile::MainlineProfile;
use super::profile::SecurityState;
#[cfg(test)]
use super::softfp;
use super::state::{Apsr, CpuState, ExclusiveTag, ExecMode, Registers};
use super::{FpExtension, MainlineArch};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CpuError<P: MainlineProfile> {
    /// VLSTM encountered a pending lazy save. Exception 7 is unavailable.
    SecureFaultLSERR,
    NonSecureExecution {
        target: u32,
    },
    /// A data access failed. `Alignment` is a UsageFault UNALIGNED;
    /// `Unmapped` at an address with no bus slave is a precise BusFault
    /// (the SoC fault classifier), anything else an emulator stop. The
    /// instruction does not retire. A failed preflight performs no real data
    /// access; a later real access may still fail after an earlier one
    /// succeeded, since the default probe makes no guarantee.
    BusError(mimop_core::bus::BusError),
    DecodeError(decode::DecodeError),
    /// Instruction not yet implemented.
    Unimplemented(DecodedInsn),
    UndefinedInstruction {
        halfword: u16,
    },
    /// An architecturally *defined* Thumb-32 encoding the emulator does not
    /// model yet (DSP extension, LDRH/LDRSH-to-PC memory hints — see
    /// [`super::unmodelled`]). An emulator stop (halt), never delivered
    /// as UNDEFINSTR: real silicon would execute it. The instruction does
    /// not retire.
    UnmodelledInstruction {
        hw1: u16,
        hw2: u16,
    },
    /// SVC instruction. Unlike every other variant this is returned *after*
    /// the SVC retired: PC already points at the next instruction and
    /// ITSTATE has advanced, so the system layer stacks the correct return
    /// address when it takes the SVCall exception (the SoC exception handler).
    SvcCall {
        imm8: u8,
    },
    /// BKPT instruction — diagnostic halt, typically ignored in functional tests.
    Breakpoint {
        imm8: u8,
    },
    /// A coprocessor/FPU instruction was attempted while `CPACR` did not
    /// grant the current privilege level access to the targeted
    /// coprocessor (CP10 for VFP, CPn for MCR/MRC/MCRR/MRRC/CDP).
    /// The system layer delivers it as a `NOCP`
    /// UsageFault; the instruction does not retire.
    NoCoprocessor,
    /// A profile coprocessor raised a fault. The SoC system layer decides
    /// whether to deliver its exception or halt; the instruction does not
    /// retire. RP2350's redundancy coprocessor uses this path for its
    /// NMI and port-stall behavior.
    CoprocessorFault {
        kind: P::CoprocFaultKind,
    },
    /// INVSTATE: an interworking branch (BX / BLX / POP {PC} / LDR PC /
    /// LDM with PC) targeted an address with bit 0 clear, or an
    /// instruction was about to execute with EPSR.T = 0 (`target` is then
    /// the PC). Delivered as an INVSTATE UsageFault by the system layer.
    ///
    /// Stacked-PC convention (documented simplification): real silicon
    /// completes the branch with EPSR.T = 0 and faults on the *target*;
    /// the emulator instead faults on the branch/load instruction itself,
    /// without retiring it (no register, writeback or LR update), so the
    /// stacked PC is the re-executable branch address.
    InvalidState {
        target: u32,
    },
    /// The instruction fetch at `PC` (or the second halfword of a 32-bit
    /// instruction, fetched with [`BusAccessor::fetch16`]) failed.
    /// Delivered as BusFault IBUSERR (no BFAR) when the address is
    /// architecturally unmapped, and as MemManage IACCVIOL (no MMFAR) for
    /// `BusError::AccessViolation` — the MPU, or with the MPU off the
    /// default memory map's execute-never regions ([`is_execute_never`]),
    /// refused it before any bus access (the SoC bus access policy).
    /// Data-access failures are [`CpuError::BusError`] (precise BusFault
    /// PRECISERR with BFAR, UsageFault UNALIGNED for `BusError::Alignment`,
    /// MemManage DACCVIOL with MMFAR for `BusError::AccessViolation`).
    FetchError(BusError),
    /// SDIV / UDIV by zero with CCR.DIV_0_TRP = 1 (UsageFault DIVBYZERO).
    /// Rd is not written.
    DivideByZero,
    /// An SP write would take the active stack pointer below its MSPLIM /
    /// PSPLIM (UsageFault STKOF). The instruction does not retire: SP keeps
    /// its old value and stores that would have used the new SP are not
    /// performed (ARMv8-M only suppresses the accesses below the limit;
    /// the emulator suppresses the whole instruction).
    StackLimit {
        sp: u32,
        limit: u32,
    },
    /// Lazy FP state preservation (ARMv8-M `PreserveFPState`, run by an FP
    /// instruction while FPCCR.LSPACT = 1) failed. The FP instruction does
    /// not retire and nothing was written. The system layer delivers it
    /// with the FPCCR-captured escalation rules
    /// (the SoC lazy-FP fault handler).
    LazyFpSave(LazyFpFault),
}

/// Why a lazy FP state save failed ([`CpuError::LazyFpSave`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LazyFpFault {
    /// CPACR.CP10 denies the context that owns the FP state (privilege
    /// from FPCCR.USER): UsageFault NOCP.
    NoCp,
    /// A word of the reserved FP area at FPCAR cannot be written: BusFault
    /// LSPERR when the address has no bus slave.
    Bus(BusError),
}

impl<P: MainlineProfile> From<BusError> for CpuError<P> {
    fn from(e: BusError) -> Self {
        CpuError::BusError(e)
    }
}

/// True when `address` lies in an Execute-Never region of the ARMv8-M
/// default memory map (ARMv8-M ARM B8.1; applied with the MPU off or as
/// the PRIVDEFENA background map): Peripheral
/// `0x4000_0000..=0x5FFF_FFFF`, the Device regions
/// `0xA000_0000..=0xDFFF_FFFF`, and the PPB / vendor System space
/// `0xE000_0000..=0xFFFF_FFFF`. Code, SRAM and the RAM regions
/// `0x6000_0000..=0x9FFF_FFFF` are executable.
#[inline]
pub fn is_execute_never(address: u32) -> bool {
    address >= 0x4000_0000 && !(0x6000_0000..0xA000_0000).contains(&address)
}

/// Instruction fetch of the halfword at `address`. A bus without an
/// access policy (bare `MockBus`, test harnesses) gets the default memory
/// map's execute-never check here; a SoC access-policy decorator makes
/// that decision itself in `fetch16`, since an MPU region may differ
/// from the default map.
#[inline]
pub(crate) fn fetch<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    bus: &mut B,
    ctx: &Ctx,
    address: u32,
) -> Result<u16, CpuError<P>> {
    if !bus.has_access_policy() && is_execute_never(address) {
        return Err(CpuError::FetchError(BusError::AccessViolation { address }));
    }
    bus.fetch16(ctx, address).map_err(CpuError::FetchError)
}

/// CCR (SCB) address: the executor reads UNALIGN_TRP / DIV_0_TRP /
/// STKOFHFNMIGN over the bus, like CPACR (`coproc_access::read_cpacr`). A bus
/// without the SCS (bare `MockBus`) reads as 0 (no traps).
const CCR_ADDR: u32 = 0xE000_ED14;
const CCR_UNALIGN_TRP: u32 = 1 << 3;
const CCR_DIV_0_TRP: u32 = 1 << 4;
const CCR_STKOFHFNMIGN: u32 = 1 << 10;

fn read_ccr<Ctx, B: BusAccessor<Ctx>>(bus: &mut B, ctx: &Ctx) -> u32 {
    bus.read_sysreg32(ctx, CCR_ADDR).unwrap_or(0)
}

/// Preflight `count` consecutive word accesses starting at `addr` for an
/// instruction that architecturally requires word alignment (MemA: LDM /
/// STM / PUSH / POP / LDRD / STRD / VLDM / VSTM / VLDR / VSTR / exception
/// stacking). Alignment is checked first (UsageFault UNALIGNED regardless
/// of CCR.UNALIGN_TRP), then every word is probed in access order, so the
/// first failing address is the one silicon would report in BFAR. A fault
/// found here leaves memory and peripheral read side effects (FIFO pops)
/// untouched. A successful probe does not guarantee that real accesses
/// succeed, so callers must still commit registers only after all reads or
/// writes have completed.
pub fn preflight_words<Ctx, B: BusAccessor<Ctx>>(
    bus: &B,
    ctx: &Ctx,
    addr: u32,
    count: u32,
    kind: BusAccessKind,
) -> Result<(), BusError> {
    if !addr.is_multiple_of(4) {
        return Err(BusError::Alignment {
            address: addr,
            width: AccessWidth::Word,
        });
    }
    bus.probe_words(ctx, addr, count, kind)
}

#[inline(always)]
pub(super) fn try_load_words<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    out: &mut [u32],
) -> bool {
    addr.is_multiple_of(4) && (1..=16).contains(&out.len()) && bus.read_words_fast(ctx, addr, out)
}

#[cold]
#[inline(never)]
pub(super) fn load_words_slow<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    out: &mut [u32],
) -> Result<(), BusError> {
    preflight_words(bus, ctx, addr, out.len() as u32, BusAccessKind::Read)?;
    for (i, word) in out.iter_mut().enumerate() {
        *word = bus.read32(ctx, addr.wrapping_add(4 * i as u32))?;
    }
    Ok(())
}

#[inline(always)]
fn try_store_words<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    words: &[u32],
) -> bool {
    addr.is_multiple_of(4)
        && (1..=16).contains(&words.len())
        && bus.write_words_fast(ctx, addr, words)
}

#[inline(always)]
pub(super) fn store_words<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    words: &[u32],
) -> Result<(), BusError> {
    if try_store_words(bus, ctx, addr, words) {
        return Ok(());
    }
    store_words_slow(bus, ctx, addr, words)
}

#[cold]
#[inline(never)]
fn store_words_slow<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    words: &[u32],
) -> Result<(), BusError> {
    preflight_words(bus, ctx, addr, words.len() as u32, BusAccessKind::Write)?;
    for (i, &word) in words.iter().enumerate() {
        bus.write32(ctx, addr.wrapping_add(4 * i as u32), word)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct MultipleTransfer {
    load: bool,
    rn: u8,
    list: u16,
    wback: bool,
    decrement_before: bool,
}

impl MultipleTransfer {
    #[inline(always)]
    pub(super) fn decode(insn: &DecodedInsn) -> Self {
        let (load, rn, list, wback, decrement_before) = match *insn {
            DecodedInsn::Ldm { rn, register_list } => {
                // A loaded Rn wins over writeback in the narrow encoding.
                (
                    true,
                    rn,
                    u16::from(register_list),
                    register_list & (1 << rn) == 0,
                    false,
                )
            }
            DecodedInsn::Stm { rn, register_list } => {
                (false, rn, u16::from(register_list), true, false)
            }
            DecodedInsn::Push { register_list, lr } => (
                false,
                13,
                u16::from(register_list) | (u16::from(lr) << 14),
                true,
                true,
            ),
            DecodedInsn::Pop { register_list, pc } => (
                true,
                13,
                u16::from(register_list) | (u16::from(pc) << 15),
                true,
                false,
            ),
            DecodedInsn::LdmW {
                rn,
                register_list,
                wback,
                decrement_before,
            } => (true, rn, register_list, wback, decrement_before),
            DecodedInsn::StmW {
                rn,
                register_list,
                wback,
                decrement_before,
            } => (false, rn, register_list, wback, decrement_before),
            _ => unreachable!("expected a multiple register transfer"),
        };
        Self {
            load,
            rn,
            list,
            wback,
            decrement_before,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct LoweredMultiple {
    list: u16,
    rn: u8,
    count: u8,
    first: u8,
    flags: u8,
}

impl LoweredMultiple {
    const SPARSE: u8 = u8::MAX;
    const LOAD: u8 = 1;
    const WRITEBACK: u8 = 2;
    const DECREMENT: u8 = 4;
    const CHECK_SP: u8 = 8;

    pub(super) fn lower(insn: &DecodedInsn) -> Self {
        let MultipleTransfer {
            load,
            rn,
            list,
            wback,
            decrement_before,
        } = MultipleTransfer::decode(insn);
        let count = list.count_ones() as u8;
        let first = list.trailing_zeros() as u8;
        let end = (u16::BITS - list.leading_zeros()) as u8;
        Self {
            list,
            rn,
            count,
            first: if first + count == end {
                first
            } else {
                Self::SPARSE
            },
            flags: (u8::from(load) * Self::LOAD)
                | (u8::from(wback) * Self::WRITEBACK)
                | (u8::from(decrement_before) * Self::DECREMENT)
                | (u8::from(rn == 13 && wback) * Self::CHECK_SP),
        }
    }

    #[inline(always)]
    pub(super) fn execute<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
        self,
        state: &mut CpuState<P>,
        bus: &mut B,
        ctx: &Ctx,
    ) -> Result<(), CpuError<P>> {
        let load = self.flags & Self::LOAD != 0;
        let wback = self.flags & Self::WRITEBACK != 0;
        let decrement_before = self.flags & Self::DECREMENT != 0;
        let rn = self.rn;
        let base = state.read_reg(rn);
        let span = u32::from(self.count) * 4;
        let new_base = if decrement_before {
            base.wrapping_sub(span)
        } else {
            base.wrapping_add(span)
        };
        let addr = if decrement_before { new_base } else { base };

        if self.list & 0x8000 != 0 {
            debug_assert!(load);
            if self.flags & Self::CHECK_SP != 0 {
                check_sp_limit(state, bus, ctx, state.sp_is_main(), new_base)?;
            }
            let mut buffer = [0; 16];
            let words = &mut buffer[..usize::from(self.count)];
            if !try_load_words(bus, ctx, addr, words) {
                load_words_slow(bus, ctx, addr, words)?;
            }
            // INVSTATE must precede every register write. Neither the loaded
            // registers nor writeback can change the mode used by BXWritePC.
            let (&target, values) = words.split_last().unwrap();
            let pc = interworking_pc(state, target, true)?;
            self.commit_load(state, values);
            if wback {
                state.write_reg(rn, new_base);
            }
            state.set_pc(pc);
            return Ok(());
        }

        // Leave possible violations to check_sp_writeback so even a declined
        // transfer reads CCR at most once.
        if base.is_multiple_of(4)
            && (self.flags & Self::CHECK_SP == 0 || new_base >= state.sp_limit(state.sp_is_main()))
            && self.try_transfer(state, bus, ctx, addr, load)
        {
            if wback {
                state.write_reg(rn, new_base);
            }
            return Ok(());
        }
        transfer_decoded_registers(
            state,
            bus,
            ctx,
            MultipleTransfer {
                load,
                rn,
                list: self.list,
                wback,
                decrement_before,
            },
        )
        .map(|_| ())
    }

    fn commit_load<P: MainlineProfile>(self, state: &mut CpuState<P>, values: &[u32]) {
        let mut list = self.list;
        for &value in values {
            state.write_reg(list.trailing_zeros() as u8, value);
            list &= list - 1;
        }
    }

    #[inline(always)]
    fn try_transfer<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
        self,
        state: &mut CpuState<P>,
        bus: &mut B,
        ctx: &Ctx,
        addr: u32,
        load: bool,
    ) -> bool {
        let count = usize::from(self.count);
        if self.first != Self::SPARSE {
            let first = usize::from(self.first);
            let regs = &mut state.r[first..first + count];
            // A declined fast read leaves its destination untouched.
            return if load {
                try_load_words(bus, ctx, addr, regs)
            } else {
                try_store_words(bus, ctx, addr, regs)
            };
        }

        let mut buffer = [0; 16];
        let words = &mut buffer[..count];
        if load {
            if !try_load_words(bus, ctx, addr, words) {
                return false;
            }
            self.commit_load(state, words);
            true
        } else {
            let mut list = self.list;
            for value in words.iter_mut() {
                *value = state.read_reg(list.trailing_zeros() as u8);
                list &= list - 1;
            }
            try_store_words(bus, ctx, addr, words)
        }
    }
}

// The per-tick caller passes the instruction, as before the micro-ops: handing
// the decoded struct across the call changed the inlined per-tick loops
// (stm32l476 call_loop +2.7% Callgrind Ir).
#[inline(never)]
fn transfer_registers<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    transfer_registers_body(state, bus, ctx, MultipleTransfer::decode(insn))
}

#[inline(never)]
pub(super) fn transfer_decoded_registers<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    transfer: MultipleTransfer,
) -> Result<bool, CpuError<P>> {
    transfer_registers_body(state, bus, ctx, transfer)
}

#[inline(always)]
fn transfer_registers_body<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    transfer: MultipleTransfer,
) -> Result<bool, CpuError<P>> {
    let MultipleTransfer {
        load,
        rn,
        list,
        wback,
        decrement_before,
    } = transfer;
    let mut list = u32::from(list);
    let count = list.count_ones();
    let base = state.read_reg(rn);
    let new_base = if decrement_before {
        base.wrapping_sub(count * 4)
    } else {
        base.wrapping_add(count * 4)
    };
    let addr = if decrement_before { new_base } else { base };
    if wback {
        check_sp_writeback(state, bus, ctx, rn, new_base)?;
    }
    let count = count as usize;
    let mut pc = None;
    if load {
        let mut buffer = [0; 16];
        let words = &mut buffer[..count];
        if !try_load_words(bus, ctx, addr, words) {
            load_words_slow(bus, ctx, addr, words)?;
        }
        // PC is always last. INVSTATE must leave all registers and SP intact.
        let values = if list & 0x8000 != 0 {
            let (&target, values) = words.split_last().unwrap();
            check_interworking_target(state, target)?;
            pc = Some(target);
            values
        } else {
            &*words
        };
        let mut i = 0;
        while i < values.len() {
            state.write_reg(list.trailing_zeros() as u8, values[i]);
            list &= list - 1;
            i += 1;
        }
    } else {
        let first = list.trailing_zeros() as usize;
        let end = (u32::BITS - list.leading_zeros()) as usize;
        let mut buffer;
        let words = if end == first + count {
            &state.r[first..end]
        } else {
            buffer = [0; 16];
            let words = &mut buffer[..count];
            let mut i = 0;
            while i < words.len() {
                words[i] = state.read_reg(list.trailing_zeros() as u8);
                list &= list - 1;
                i += 1;
            }
            &*words
        };
        store_words(bus, ctx, addr, words)?;
    }
    if wback {
        state.write_reg(rn, new_base);
    }
    if let Some(target) = pc {
        bx_write_pc(state, target)?;
        Ok(false)
    } else {
        Ok(true)
    }
}

/// Unaligned MemU access of `bytes` bytes at `addr` (LDR / STR / LDRH /
/// STRH / LDRSH / TBH): with CCR.UNALIGN_TRP = 1 it is a UsageFault
/// UNALIGNED (`BusError::Alignment`); otherwise the bus preflights the
/// unaligned transfer and every byte of the split before any is performed.
fn check_unaligned<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    width: AccessWidth,
    kind: BusAccessKind,
) -> Result<(), BusError> {
    if read_ccr(bus, ctx) & CCR_UNALIGN_TRP != 0 {
        return Err(BusError::Alignment {
            address: addr,
            width,
        });
    }
    bus.probe_unaligned(ctx, addr, width, kind)?;
    let bytes = mimop_core::bus::width_bytes(width);
    for i in 0..bytes {
        bus.probe(ctx, addr.wrapping_add(i), AccessWidth::Byte, kind)?;
    }
    Ok(())
}

/// Stack-limit check for writing `value` to the MSP (`main`) or PSP:
/// `value < limit` is a STKOF violation, unless CCR.STKOFHFNMIGN is set
/// and the execution priority is negative (HardFault / NMI handler, or
/// FAULTMASK set). MSR MSP / PSP and exception return are not checked
/// (ARMv8-M); exception stacking checks its frame in `mainline::exception`.
pub(super) fn check_sp_limit<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    main: bool,
    value: u32,
) -> Result<(), CpuError<P>> {
    let limit = state.sp_limit(main);
    if value >= limit {
        return Ok(());
    }
    let negative_priority = state.faultmask
        || (state.mode() == ExecMode::Handler && matches!(state.exception_number, 2 | 3));
    if negative_priority && read_ccr(bus, ctx) & CCR_STKOFHFNMIGN != 0 {
        return Ok(());
    }
    Err(CpuError::StackLimit { sp: value, limit })
}

/// [`check_sp_limit`] for an instruction that writes `new_base` back to
/// `rn`: only an SP (`rn == 13`) writeback is limit-checked. Store
/// instructions call this *before* their memory accesses so a violating
/// push stores nothing.
fn check_sp_writeback<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    rn: u8,
    new_base: u32,
) -> Result<(), CpuError<P>> {
    if rn == 13 {
        check_sp_limit(state, bus, ctx, state.sp_is_main(), new_base)
    } else {
        Ok(())
    }
}

/// True when CPACR.CP10 grants the current privilege level access to the
/// FPU. ARMv8-M decides floating-point access on CP10 alone: software must
/// program CP11 to the same value, but the check never reads it (a
/// mismatched CP11 does not change the outcome). `0b11` is full access,
/// `0b01` is privileged-only (Handler mode or `CONTROL.nPRIV == 0`),
/// anything else denies. A bus without the SCS (bare `MockBus`) reads as
/// "FPU disabled".
pub(crate) fn fpu_enabled<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
) -> bool {
    if P::FPU == FpExtension::None {
        return false;
    }
    let cpacr = coproc_access::read_cpacr(bus, ctx);
    coproc_access::cp_enabled(cpacr, 10, coproc_access::is_privileged(state))
}

/// CONTROL.FPCA (bit 2): an FP context is active.
pub(crate) const CONTROL_FPCA: u8 = 0x04;
pub(crate) const CONTROL_SFPA: u8 = 8;

pub(crate) const fn fp_context_mask<P: MainlineProfile>() -> u8 {
    CONTROL_FPCA | if P::SECURE { CONTROL_SFPA } else { 0 }
}
/// FPCCR / FPCAR / FPDSCR (SCB), read over the bus like CPACR and CCR.
pub(crate) const FPCCR_ADDR: u32 = 0xE000_EF34;
const FPCAR_ADDR: u32 = 0xE000_EF38;
const FPDSCR_ADDR: u32 = 0xE000_EF3C;

/// ARMv8-M `ExecuteFPCheck` for an FP instruction that passed the CPACR
/// gate:
///
/// 1. FPCCR.LSPACT = 1: an exception entry deferred saving the
///    interrupted context's FP registers — store them now
///    ([`preserve_fp_state`]) before this instruction changes anything.
/// 2. Incomplete active bits and FPCCR.ASPEN = 1: open a new FP context —
///    CONTROL.FPCA = 1 and `FPSCR = FPDSCR` (AHP / DN / FZ / RMode from
///    FPDSCR; NZCV, IDC and the cumulative flags start at 0 since FPDSCR
///    has no such bits). With ASPEN = 0 nothing changes: FPCA stays 0 (so
///    the next exception stacks a basic frame) and FPSCR is inherited.
///
/// FPCCR is read over the bus for every FP instruction (one more read than
/// the CPACR gate's); FPDSCR only when a context is opened. A bus without
/// the SCS (bare `MockBus`) reads as ASPEN = 1, LSPACT = 0, FPDSCR = 0.
///
/// Known deviation: an FP instruction that then faults (VLDR BusFault,
/// VPUSH STKOF, ...) is rolled back as a whole by the non-retire rule in
/// `step`, so the context it opened is undone too; on silicon
/// `ExecuteFPCheck` precedes the memory access and FPCA stays set. A
/// completed lazy save is *not* undone (memory and FPCCR.LSPACT live
/// outside the register file), which matches silicon.
pub(crate) fn execute_fp_check<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
) -> Result<(), CpuError<P>> {
    let fpccr = bus.read_sysreg32(ctx, FPCCR_ADDR).unwrap_or(fpccr::ASPEN);
    if fpccr & fpccr::LSPACT != 0 {
        preserve_fp_state(state, bus, ctx, fpccr)?;
    }
    let active = fp_context_mask::<P>();
    if state.control() & active != active && fpccr & fpccr::ASPEN != 0 {
        let fpdscr = bus.read_sysreg32(ctx, FPDSCR_ADDR).unwrap_or(0);
        state.fpscr = fpdscr & FPDSCR_MASK;
        state.set_control_bits(active);
    }
    Ok(())
}

/// ARMv8-M `PreserveFPState`: store S0-S15 at
/// FPCAR..+0x3C and FPSCR at FPCAR+0x40 — the FP area of the extended
/// frame a lazy exception entry reserved — then clear FPCCR.LSPACT.
///
/// The permission check uses the context that owns the FP state:
/// CPACR.CP10 at the privilege FPCCR.USER recorded (denied →
/// [`LazyFpFault::NoCp`], nothing stored). With FPCCR.SPLIMVIOL (the area
/// lies below the stack limit; the entry already raised STKOF) nothing is
/// stored but LSPACT still clears. The area is preflighted so a bus error
/// stores nothing ([`LazyFpFault::Bus`]); LSPACT then stays set and the
/// system layer decides between retrying and abandoning the save
/// (the SoC lazy-FP fault handler). The registers keep their
/// values with TS clear and are zeroed with TS set. The recorded privilege and
/// priority (FPCCR.USER / HFRDY) also select the MPU check of the stores
/// ([`BusAccessor::set_access_mode`]; a denial is MemManage MLSPERR).
fn preserve_fp_state<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    fpccr_value: u32,
) -> Result<(), CpuError<P>> {
    let privileged = fpccr_value & fpccr::USER == 0;
    if !coproc_access::cp_enabled(coproc_access::read_cpacr(bus, ctx), 10, privileged) {
        return Err(CpuError::LazyFpSave(LazyFpFault::NoCp));
    }
    let callee = P::SECURE && fpccr_value & fpccr::TS != 0;
    if fpccr_value & fpccr::SPLIMVIOL == 0 {
        let fpcar = bus.read_sysreg32(ctx, FPCAR_ADDR).unwrap_or(0) & FPCAR_MASK;
        // The FP area is written with the owner's privilege and recorded
        // priority (HFRDY = 0: the frame was reserved at a negative
        // priority), as ARMv8-M MPUCheck does for AccType_LAZYFP.
        let prev = bus.set_access_mode(CpuAccessMode::LazyFp {
            privileged,
            negative_priority: fpccr_value & fpccr::HFRDY == 0,
        });
        let stored = store_fp_area(state, bus, ctx, fpcar, callee);
        bus.set_access_mode(prev);
        stored.map_err(|e| CpuError::LazyFpSave(LazyFpFault::Bus(e)))?;
    }
    if callee {
        state.s.fill(0);
        state.fpscr = 0;
    }
    // A failed write leaves FPCCR unchanged; a bus without the SCS (bare
    // `MockBus`) never gets here (it reads LSPACT = 0).
    let _ = bus.write32(ctx, FPCCR_ADDR, fpccr_value & !fpccr::LSPACT);
    Ok(())
}

/// The stores of [`preserve_fp_state`]: S0-S15 and FPSCR at `fpcar`,
/// preflighted so a failure stores nothing.
fn store_fp_area<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    fpcar: u32,
    callee: bool,
) -> Result<(), BusError> {
    preflight_words(bus, ctx, fpcar, 17, BusAccessKind::Write)?;
    if callee {
        preflight_words(bus, ctx, fpcar.wrapping_add(0x48), 16, BusAccessKind::Write)?;
    }
    for (i, &value) in state.s[..16].iter().enumerate() {
        bus.write32(ctx, fpcar.wrapping_add(4 * i as u32), value)?;
    }
    bus.write32(ctx, fpcar.wrapping_add(0x40), state.fpscr)?;
    if callee {
        for (i, &value) in state.s[16..].iter().enumerate() {
            bus.write32(ctx, fpcar.wrapping_add(0x48 + 4 * i as u32), value)?;
        }
    }
    Ok(())
}

/// VLSTM and VLLDM operate on an existing Secure context. Neither invokes ExecuteFPCheck.
fn secure_fp_transfer<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    rn: u8,
    load: bool,
) -> Result<bool, CpuError<P>> {
    if state.control() & CONTROL_SFPA == 0 {
        return Ok(true);
    }
    if !fpu_enabled(state, bus, ctx) {
        return Err(CpuError::NoCoprocessor);
    }
    let flags = bus.read_sysreg32(ctx, FPCCR_ADDR)?;
    let addr = state.read_reg(rn);
    let callee = flags & fpccr::TS != 0;
    if flags & fpccr::LSPACT != 0 {
        if !load {
            return Err(CpuError::SecureFaultLSERR);
        }
        bus.write32(ctx, FPCCR_ADDR, flags & !fpccr::LSPACT)?;
    } else if !addr.is_multiple_of(8) {
        return Err(BusError::Alignment {
            address: addr,
            width: AccessWidth::Word,
        }
        .into());
    } else if load {
        // Commit only after every load succeeds. The VPR slot is absent.
        let mut regs = state.s;
        load_words_slow(bus, ctx, addr, &mut regs[..16])?;
        let fpscr = bus.read32(ctx, addr.wrapping_add(64))?;
        if callee {
            load_words_slow(bus, ctx, addr.wrapping_add(0x48), &mut regs[16..])?;
        }
        state.s = regs;
        state.fpscr = fpscr & super::softfp::FPSCR_MASK;
    } else if flags & fpccr::LSPEN != 0 {
        bus.activate_lazy_fp(
            ctx,
            addr,
            mimop_core::bus::LazyFpOwner {
                privileged: coproc_access::is_privileged(state),
                thread: state.mode() == ExecMode::Thread,
                primask: state.primask,
                basepri: state.basepri,
                faultmask: state.faultmask,
            },
        )?;
    } else {
        store_fp_area(state, bus, ctx, addr, callee)?;
        // With TS clear, InvalidateFPRegs permits retaining the caller values.
        if callee {
            state.s.fill(0);
            state.fpscr = 0;
        }
    }
    if load {
        state.set_control_bits(CONTROL_FPCA);
    } else {
        state.clear_control_bits(CONTROL_FPCA);
    }
    Ok(true)
}

/// Whether an instruction belongs to the VFP subset that is gated by
/// CPACR. Kept narrow so the enforcement branch never runs for ordinary
/// (non-coprocessor) instructions.
pub fn is_vfp_insn(insn: &DecodedInsn) -> bool {
    matches!(insn, DecodedInsn::Fp64(_)) || is_common_vfp_insn(insn) || is_fp_ext_insn(insn)
}

/// VFP kinds executed by [`super::fp::execute_register`]: no memory access.
macro_rules! vfp_register_kinds {
    () => {
        DecodedInsn::VmovSingleReg { .. }
            | DecodedInsn::VaddF32 { .. }
            | DecodedInsn::VsubF32 { .. }
            | DecodedInsn::VmulF32 { .. }
            | DecodedInsn::VdivF32 { .. }
            | DecodedInsn::VmovImmF32 { .. }
            | DecodedInsn::Vmrs { .. }
            | DecodedInsn::Vmsr { .. }
            | DecodedInsn::VcmpF32 { .. }
            | DecodedInsn::VcvtF32ToInt { .. }
            | DecodedInsn::VcvtIntToF32 { .. }
            | DecodedInsn::VmovRegF32 { .. }
            | DecodedInsn::VabsF32 { .. }
            | DecodedInsn::VnegF32 { .. }
            | DecodedInsn::VsqrtF32 { .. }
            | DecodedInsn::VmlaF32 { .. }
            | DecodedInsn::VmlsF32 { .. }
            | DecodedInsn::VnmulF32 { .. }
            | DecodedInsn::VnmlaF32 { .. }
            | DecodedInsn::VnmlsF32 { .. }
            | DecodedInsn::VfmaF32 { .. }
            | DecodedInsn::VfmsF32 { .. }
            | DecodedInsn::VfnmaF32 { .. }
            | DecodedInsn::VfnmsF32 { .. }
    };
}

/// VFP kinds executed by `fp::execute_memory`.
macro_rules! vfp_memory_kinds {
    () => {
        DecodedInsn::Vldm { .. }
            | DecodedInsn::Vstm { .. }
            | DecodedInsn::Vldr { .. }
            | DecodedInsn::Vstr { .. }
    };
}

fn is_common_vfp_insn(insn: &DecodedInsn) -> bool {
    matches!(insn, vfp_register_kinds!() | vfp_memory_kinds!())
}

/// The FPv5-SP-D16 completeness instructions executed by `mainline::fp`.
fn is_fp_ext_insn(insn: &DecodedInsn) -> bool {
    matches!(
        insn,
        DecodedInsn::Vldr64 { .. }
            | DecodedInsn::Vstr64 { .. }
            | DecodedInsn::Vmov2 { .. }
            | DecodedInsn::VcvtFixed { .. }
            | DecodedInsn::VcvtF32ToIntRm { .. }
            | DecodedInsn::VrintF32 { .. }
            | DecodedInsn::VcvtHalf { .. }
            | DecodedInsn::VselF32 { .. }
            | DecodedInsn::VmaxnmF32 { .. }
            | DecodedInsn::VminnmF32 { .. }
    )
}

/// ARM AddWithCarry: returns (result, carry_out, overflow).
#[inline(always)]
pub(super) fn add_with_carry(x: u32, y: u32, carry_in: bool) -> (u32, bool, bool) {
    let sum = (x as u64) + (y as u64) + (carry_in as u64);
    let result = sum as u32;
    let carry_out = sum > 0xFFFF_FFFF;
    let overflow = ((x ^ result) & (y ^ result)) >> 31 != 0;
    (result, carry_out, overflow)
}

/// 16-bit ADD/SUB/ADC/SBC/RSB: write `rd` and update NZCV — only outside an
/// IT block. These encodings decode with `setflags = !InITBlock()` (ARMv8-M
/// ARM C2.4), so e.g. `0x3001` is `ADDS r0, #1` outside an IT block and the
/// non-flag-setting `ADD<c> r0, #1` inside one. Only the 16-bit executors
/// use this helper; 32-bit forms carry an explicit S bit.
#[inline(always)]
fn add_flags_writeback<P: MainlineProfile>(
    state: &mut CpuState<P>,
    rd: u8,
    x: u32,
    y: u32,
    carry_in: bool,
) {
    let (result, carry, overflow) = add_with_carry(x, y, carry_in);
    state.write_reg(rd, result);
    if !in_it_block(state) {
        state.apsr.update_nz(result);
        state.apsr.c = carry;
        state.apsr.v = overflow;
    }
}

/// Update NZCV flags from a compare operation (no writeback).
fn compare_flags<P: MainlineProfile>(state: &mut CpuState<P>, x: u32, y: u32, carry_in: bool) {
    let (result, carry, overflow) = add_with_carry(x, y, carry_in);
    state.apsr.update_nz(result);
    state.apsr.c = carry;
    state.apsr.v = overflow;
}

/// Read a register; for R15 returns the architectural PC value (pc + 4).
#[inline(always)]
fn read_reg_or_pc<P: MainlineProfile>(state: &CpuState<P>, reg: u8) -> u32 {
    if reg == 15 {
        state.architectural_pc()
    } else {
        state.read_reg(reg)
    }
}

/// Evaluate an ARM condition code (4 bits) against the APSR flags.
#[inline(always)]
pub(crate) fn eval_condition<P: MainlineProfile>(cond: u8, apsr: &Apsr<P>) -> bool {
    match cond {
        0b0000 => apsr.z,                        // EQ
        0b0001 => !apsr.z,                       // NE
        0b0010 => apsr.c,                        // CS / HS
        0b0011 => !apsr.c,                       // CC / LO
        0b0100 => apsr.n,                        // MI
        0b0101 => !apsr.n,                       // PL
        0b0110 => apsr.v,                        // VS
        0b0111 => !apsr.v,                       // VC
        0b1000 => apsr.c && !apsr.z,             // HI
        0b1001 => !apsr.c || apsr.z,             // LS
        0b1010 => apsr.n == apsr.v,              // GE
        0b1011 => apsr.n != apsr.v,              // LT
        0b1100 => !apsr.z && (apsr.n == apsr.v), // GT
        0b1101 => apsr.z || (apsr.n != apsr.v),  // LE
        0b1110 => true,                          // AL
        _ => false,                              // undefined
    }
}

/// Read a special register by SYSm encoding (for MRS).
///
/// Covers the M0+-compatible subset (xPSR, MSP/PSP, PRIMASK, CONTROL)
/// plus the ARMv8-M Mainline boost registers: BASEPRI (sysm=17/18) and
/// FAULTMASK (sysm=19). BASEPRI / BASEPRI_MAX read back the *raw* 8-bit
/// value; the SoC's implemented priority width determines RES0 bits.
fn read_special_reg<P: MainlineProfile>(state: &CpuState<P>, sysm: u8) -> u32 {
    // DDI0403E B5.2.2 / ARMv8-M MRS: stack pointers, stack limits and the
    // mask registers read as zero from unprivileged Thread mode.
    if matches!(sysm & 0x7f, 8..=19) && !super::coproc_access::is_privileged(state) {
        return 0;
    }
    if state.coproc.enabled() && sysm >= 0x80 {
        return state.coproc.read_ns_sysreg(sysm);
    }
    // Mask each xPSR variant to only the bits the ARMv8-M ARM defines as readable.
    // APSR: N/Z/C/V (bits 31..28), Q (bit 27), GE (bits 19..16).
    // EPSR: T (bit 24), ITSTATE (bits 26..25, 15..10). Never contains NZCV.
    // IPSR: exception number (bits 8..0) — not tracked yet in Step 5.
    let apsr_bits = state.apsr.to_xpsr_bits();
    let epsr_bits = {
        let x = state.xpsr();
        x & ((1 << 24) | (0x3 << 25) | (0x3F << 10))
    };
    let ipsr_bits = (state.exception_number as u32) & 0x1FF;

    match sysm {
        0 => apsr_bits,                         // APSR
        1 => apsr_bits | ipsr_bits,             // IAPSR
        2 => apsr_bits | epsr_bits,             // EAPSR
        3 => apsr_bits | epsr_bits | ipsr_bits, // xPSR (full)
        5 => ipsr_bits,                         // IPSR
        6 => epsr_bits,                         // EPSR
        7 => epsr_bits | ipsr_bits,             // IEPSR
        8 => state.sp_main(),                   // MSP
        9 => state.sp_process(),                // PSP
        10 => {
            if P::ARCH.is_v7() {
                0
            } else {
                state.msplim
            }
        }
        11 => {
            if P::ARCH.is_v7() {
                0
            } else {
                state.psplim
            }
        }
        16 => u32::from(state.primask), // PRIMASK
        // BASEPRI (17) and BASEPRI_MAX (18) read the same value.
        17 | 18 => state.basepri as u32,
        19 => u32::from(state.faultmask), // FAULTMASK
        20 => {
            if P::ARCH.is_v7() {
                (state.control() & 0x07) as u32
            } else {
                state.control() as u32
            }
        }
        _ => 0,
    }
}

/// Write a special register by SYSm encoding (for MSR).
///
/// BASEPRI (sysm=17), BASEPRI_MAX (sysm=18), and FAULTMASK (sysm=19)
/// follow ARMv8-M B5.2 semantics. BASEPRI_MAX is conditional: the write
/// only takes effect if it makes BASEPRI *more* restrictive (i.e. the new
/// value is non-zero and numerically lower than the current value, or the
/// current value is zero). The SoC's implemented priority width determines
/// the RES0 bits of BASEPRI.
fn write_special_reg<P: MainlineProfile>(state: &mut CpuState<P>, sysm: u8, mask: u8, value: u32) {
    if sysm > 3 && !(sysm == 20 && P::SECURE) && !super::coproc_access::is_privileged(state) {
        return;
    }
    if state.coproc.enabled() && sysm >= 0x80 {
        state.coproc.write_ns_sysreg(sysm, value);
        return;
    }
    match sysm {
        0..=3 => {
            // APSR forms (IPSR/EPSR bits are not writable). mask<1>
            // (`nzcvq`) writes N/Z/C/V/Q from Rn[31:27], mask<0> (`g`,
            // DSP extension) writes GE from Rn[19:16]; the other field
            // is preserved.
            let new_apsr = Apsr::from_xpsr_bits(value);
            if mask & 0b10 != 0 {
                state.apsr = Apsr {
                    ge: state.apsr.ge,
                    ..new_apsr
                };
            }
            if P::ARCH != MainlineArch::V7M && mask & 0b01 != 0 {
                state.apsr.ge = new_apsr.ge;
            }
        }
        8 => state.set_sp_main(value & !0x3), // MSP (force word-aligned)
        9 => state.set_sp_process(value & !0x3), // PSP
        // MSPLIM / PSPLIM: bits [2:0] RES0. Writing a limit never faults,
        // even when the current SP is already below it (ARMv8-M).
        // Armv7-M has no stack-limit registers.
        10 if !P::ARCH.is_v7() => state.msplim = value & !0x7,
        11 if !P::ARCH.is_v7() => state.psplim = value & !0x7,
        16 => state.primask = value & 1 != 0, // PRIMASK
        17 => {
            // BASEPRI: full 8-bit write, lower nibble RES0 on RP2350.
            state.basepri = (value as u8) & super::BASEPRI_MASK;
        }
        18 => {
            // BASEPRI_MAX: only writes that strictly *increase* the
            // priority boost (i.e. shrink BASEPRI towards a lower non-
            // zero value) are committed. ARMv8-M ARM B5.2.3.
            let new_val = (value as u8) & super::BASEPRI_MASK;
            let cur = state.basepri;
            if new_val != 0 && (cur == 0 || new_val < cur) {
                state.basepri = new_val;
            }
        }
        // FAULTMASK: setting it is ignored at execution priority -1 or
        // below (HardFault / NMI handler), clearing is always allowed.
        19 => {
            if value & 1 == 0 || faultmask_settable(state) {
                state.faultmask = value & 1 != 0;
            }
        }
        20 => {
            // Only SFPA is writable from unprivileged Secure Thread mode.
            let mut mask = if !coproc_access::is_privileged(state) {
                0
            } else if state.mode() == ExecMode::Handler {
                5
            } else {
                7
            };
            if P::SECURE {
                mask |= CONTROL_SFPA;
            }
            let control = (state.control() & !mask) | (value as u8 & mask);
            state.set_control(control);
            if P::ARCH.is_v7() {
                let value = state.control() & 0x07;
                state.set_control(value);
            }
        }
        _ => {}
    }
}

/// 16-bit logical ops (AND/EOR/ORR/BIC/MVN/MUL/MOV imm): write `rd` and
/// update NZ (C and V untouched) — only outside an IT block
/// (`setflags = !InITBlock()`, see [`add_flags_writeback`]).
#[inline(always)]
fn logic_writeback<P: MainlineProfile>(state: &mut CpuState<P>, rd: u8, result: u32) {
    state.write_reg(rd, result);
    if !in_it_block(state) {
        state.apsr.update_nz(result);
    }
}

/// 16-bit shifts (LSL/LSR/ASR imm, LSL/LSR/ASR/ROR reg): write `rd` and
/// update NZ plus C = the shifter carry-out — only outside an IT block
/// (`setflags = !InITBlock()`).
#[inline(always)]
fn shift_writeback<P: MainlineProfile>(state: &mut CpuState<P>, rd: u8, result: u32, carry: bool) {
    state.write_reg(rd, result);
    if !in_it_block(state) {
        state.apsr.update_nz(result);
        state.apsr.c = carry;
    }
}

/// LSL with carry-out. For shift==0, C is unchanged (caller passes current C).
/// For 0 < shift < 32, C = bit (32-shift) of value.
/// For shift == 32, C = bit 0; result = 0.
/// For shift > 32, C = 0; result = 0.
#[inline(always)]
pub(super) fn lsl_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    if shift == 0 {
        (value, carry_in)
    } else if shift < 32 {
        let carry = (value >> (32 - shift)) & 1 != 0;
        (value << shift, carry)
    } else if shift == 32 {
        (0, value & 1 != 0)
    } else {
        (0, false)
    }
}

/// LSR with carry-out.
/// For shift == 0: C unchanged, result = value (matches register form with rs_low8 == 0).
/// Immediate-form callers must pre-transform imm5 == 0 to shift = 32.
#[inline(always)]
pub(super) fn lsr_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    if shift == 0 {
        (value, carry_in)
    } else if shift < 32 {
        let carry = (value >> (shift - 1)) & 1 != 0;
        (value >> shift, carry)
    } else if shift == 32 {
        (0, value >> 31 != 0)
    } else {
        (0, false)
    }
}

/// ASR with carry-out.
/// For shift == 0: C unchanged, result = value (matches register form with rs_low8 == 0).
/// Immediate-form callers must pre-transform imm5 == 0 to shift = 32.
#[inline(always)]
pub(super) fn asr_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    let signed = value as i32;
    if shift == 0 {
        (value, carry_in)
    } else if shift < 32 {
        let carry = (signed >> (shift - 1)) & 1 != 0;
        ((signed >> shift) as u32, carry)
    } else {
        // shift >= 32: result is replicated sign bit
        let result = if signed < 0 { u32::MAX } else { 0 };
        (result, signed < 0)
    }
}

/// Apply a `ShiftType` with the given amount using the barrel-shifter
/// helpers. `carry_in` is returned unchanged for amount 0 (register-shift
/// semantics: `Shift_C` with amount 0). RRX ignores `amount` and rotates
/// `carry_in` into bit 31, carrying out bit 0.
pub(super) fn apply_shift_c(
    shift_type: ShiftType,
    value: u32,
    amount: u32,
    carry_in: bool,
) -> (u32, bool) {
    match shift_type {
        ShiftType::Lsl => lsl_c(value, amount, carry_in),
        ShiftType::Lsr => lsr_c(value, amount, carry_in),
        ShiftType::Asr => asr_c(value, amount, carry_in),
        ShiftType::Ror => ror_c(value, amount, carry_in),
        ShiftType::Rrx => (((carry_in as u32) << 31) | (value >> 1), value & 1 != 0),
    }
}

/// Evaluate an immediate-shift operand after decode has resolved zero encodings.
#[inline(always)]
pub(super) fn apply_imm_shift_c(shift: ImmShift, value: u32, carry_in: bool) -> (u32, bool) {
    match shift {
        ImmShift::None => (value, carry_in),
        ImmShift::Lsl(n) => (value << n, value >> (32 - n) & 1 != 0),
        ImmShift::Lsr(n) => ((u64::from(value) >> n) as u32, value >> (n - 1) & 1 != 0),
        ImmShift::Asr(n) => {
            let signed = i64::from(value as i32);
            ((signed >> n) as u32, signed >> (n - 1) & 1 != 0)
        }
        ImmShift::Ror(n) => (value.rotate_right(u32::from(n)), value >> (n - 1) & 1 != 0),
        ImmShift::Rrx => (((carry_in as u32) << 31) | (value >> 1), value & 1 != 0),
    }
}

/// ARMv8-M `BXWritePC` / `LoadWritePC` (BX, POP {PC}, LDR PC, LDM with
/// PC). In Handler mode an EXC_RETURN value is written verbatim so the
/// system layer performs the exception return. Otherwise bit 0 is the
/// target's T bit: M-profile only has Thumb state, so bit 0 = 0 is an
/// INVSTATE UsageFault ([`CpuError::InvalidState`], delivered by the system
/// layer; the branch does not retire).
///
/// In Thread mode an EXC_RETURN-shaped value is *not* an exception return
/// (ARMv8-M B3.3): it is an ordinary branch to `0xFxxxxxxx`, which then
/// fails on instruction fetch.
pub(super) fn bx_write_pc<P: MainlineProfile>(
    state: &mut CpuState<P>,
    value: u32,
) -> Result<(), CpuError<P>> {
    let pc = interworking_pc(state, value, true)?;
    state.set_pc(pc);
    Ok(())
}

/// BLX cannot return from an exception. Validate before committing LR.
#[inline]
pub(super) fn blx_write_pc<P: MainlineProfile>(
    state: &mut CpuState<P>,
    value: u32,
    link: u32,
) -> Result<(), CpuError<P>> {
    let pc = interworking_pc(state, value, false)?;
    state.set_lr(link);
    state.set_pc(pc);
    Ok(())
}

/// Validate an interworking branch target *before* the instruction commits
/// any state: EXC_RETURN values are accepted in Handler mode (the system
/// layer unstacks), otherwise bit 0 must be 1 (Thumb). Instructions that
/// write registers, base writeback or LR alongside the branch call this
/// first so an INVSTATE fault leaves no partial architectural state.
///
/// Even targets fault before PC or EPSR.T is written. The fused loops only
/// debug-assert that T stays set after the run_cpu_only_ticks entry check.
/// Architectural BXWritePC clears T and faults on the next instruction.
/// Adopting that timing requires restoring the per-instruction T check in
/// the fused loops as well as retaining the entry check.
pub(super) fn check_interworking_target<P: MainlineProfile>(
    state: &CpuState<P>,
    value: u32,
) -> Result<(), CpuError<P>> {
    interworking_pc(state, value, true).map(|_| ())
}

#[inline]
fn interworking_pc<P: MainlineProfile>(
    state: &CpuState<P>,
    value: u32,
    allow_exc_return: bool,
) -> Result<u32, CpuError<P>> {
    // The 0xF000_0000 region is XN and contains EXC_RETURN and FNC_RETURN.
    if value < 0xF000_0000 {
        if value & 1 == 0 {
            Err(CpuError::InvalidState { target: value })
        } else {
            Ok(value & !1)
        }
    } else {
        classify_high_interworking_target(state, value, allow_exc_return)
    }
}

#[cold]
#[inline(never)]
fn classify_high_interworking_target<P: MainlineProfile>(
    state: &CpuState<P>,
    value: u32,
    allow_exc_return: bool,
) -> Result<u32, CpuError<P>> {
    if value & !1 == 0xFEFF_FFFE && state.coproc.enabled() {
        return Err(CpuError::NonSecureExecution { target: value & !1 });
    }
    if allow_exc_return && state.mode() == ExecMode::Handler && exc_return::is_exc_return(value) {
        return Ok(value);
    }
    if value & 1 == 0 {
        Err(CpuError::InvalidState { target: value })
    } else {
        Ok(value & !1)
    }
}

/// `ExecutionPriority() > -1` as far as FAULTMASK writes are concerned
/// (ARMv8-M CPS / MSR pseudocode): setting FAULTMASK is ignored while the
/// HardFault (3) or NMI (2) handler runs. When FAULTMASK is already set the
/// write is a no-op either way, so only the active exception matters.
fn faultmask_settable<P: MainlineProfile>(state: &CpuState<P>) -> bool {
    !(state.mode() == ExecMode::Handler && matches!(state.exception_number, 2 | 3))
}

/// Shared semantics of the 16- and 32-bit hint instructions.
pub(super) fn eval_hint<P: MainlineProfile>(state: &mut CpuState<P>, op: HintOp) {
    match op {
        HintOp::Nop | HintOp::Yield => {}
        // Sleep / wake are handled at system level.
        HintOp::Wfi => state.wfi_requested = true,
        HintOp::Wfe => state.wfe_requested = true,
        HintOp::Sev => state.sev_requested = true,
    }
}

/// Return a mask of `width` contiguous 1-bits starting at bit `lsb`.
/// `width` must be in 1..=32 and `lsb + width` must be ≤ 32.
pub(super) fn bitfield_mask(lsb: u8, width: u8) -> u32 {
    if width == 0 {
        return 0;
    }
    let low = if width == 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    };
    low << lsb
}

/// ROR with carry-out. Shift of 0 means no rotation; effective shift is `shift & 31`.
#[inline(always)]
pub(super) fn ror_c(value: u32, shift: u32, carry_in: bool) -> (u32, bool) {
    if shift == 0 {
        (value, carry_in)
    } else {
        let effective = shift & 31;
        if effective == 0 {
            // shift is a multiple of 32: value unchanged, C = bit 31
            (value, value >> 31 != 0)
        } else {
            let result = value.rotate_right(effective);
            let carry = result >> 31 != 0;
            (result, carry)
        }
    }
}

/// Advance ITSTATE per ARMv7-M / ARMv8-M pseudocode ITAdvance().
///
/// If the low 3 bits of ITSTATE are all zero, the block is finished — clear
/// ITSTATE to 0. Otherwise shift `ITSTATE[4:0]` left by 1 (bit 0 becomes 0).
#[inline(always)]
pub(crate) fn it_advance<P: MainlineProfile>(state: &mut CpuState<P>) {
    state.it_state = next_it_state(state.it_state);
}

pub(super) fn next_it_state(it: u8) -> u8 {
    if it & 0b111 == 0 {
        0
    } else {
        (it & 0xe0) | ((it << 1) & 0x1f)
    }
}

/// True if ITSTATE indicates the current instruction is inside an IT block.
#[inline(always)]
pub(crate) fn in_it_block<P: MainlineProfile>(state: &CpuState<P>) -> bool {
    state.it_state & 0x0F != 0
}

/// Execute one instruction. Fetches from bus at current PC, decodes, executes,
/// and advances PC. Handles IT-block conditional execution and ITAdvance.
pub fn execute_one<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
) -> Result<(), CpuError<P>> {
    execute_one_with_coproc(state, bus, ctx, &mut P::Ports::default())
}

/// [`execute_one`] with the coprocessor side-band context attached (the
/// coprocessor ports are system-owned state). The system layer supplies the
/// ports; bare CPU harnesses use [`execute_one`] with default ports.
pub fn execute_one_with_coproc<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
) -> Result<(), CpuError<P>> {
    execute_one_decoded_by(
        state,
        bus,
        ctx,
        ports,
        &mut NoCache::<P>::new(),
        &mut DirectFetch,
    )
    .map(|_| ())
}

/// [`execute_one_with_coproc`] with the fetched halfwords decoded through
/// `cache` ([`DecodeCache`]: a memo of profile admission tagged by the raw
/// encoding). The fetch, and with it every fetch-permission check and
/// fetch fault, is performed exactly as in the uncached executor; only
/// the pure decode step is memoised, so the two are equivalent.
pub fn execute_one_cached<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    cache: &mut DecodeCache<P>,
) -> Result<(), CpuError<P>> {
    execute_one_decoded_by(state, bus, ctx, ports, cache, &mut DirectFetch).map(|_| ())
}

/// Per-core facts and the fault slot for the fused executor. The fetch window
/// stays separate so this small state does not extend its live range.
#[doc(hidden)]
pub struct FusedState<P: MainlineProfile> {
    pub(crate) fp_ready: bool,
    error: Option<CpuError<P>>,
}

impl<P: MainlineProfile> Default for FusedState<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: MainlineProfile> FusedState<P> {
    pub fn new() -> Self {
        Self {
            fp_ready: false,
            error: None,
        }
    }

    #[inline(always)]
    pub(crate) fn fault(&mut self, error: CpuError<P>) -> FusedOutcome {
        self.error = Some(error);
        FusedOutcome::FAULT
    }

    #[inline]
    pub(crate) fn record_result(&mut self, result: Result<InsnFlags, CpuError<P>>) -> FusedOutcome {
        match result {
            Ok(flags) => FusedOutcome::success(flags),
            Err(error) => self.fault(error),
        }
    }

    /// Called only after the fused loop has chosen its exit path.
    pub fn finish(&mut self, outcome: FusedOutcome) -> Result<(), CpuError<P>> {
        if outcome.is_fault() {
            Err(self.error.take().expect("fault outcome without error"))
        } else {
            Ok(())
        }
    }
}

/// Low byte holds InsnFlags; bit 8 marks a fault. Returned in one register.
#[derive(Clone, Copy)]
#[repr(transparent)]
#[doc(hidden)]
pub struct FusedOutcome(u16);

impl FusedOutcome {
    const FAULT: Self = Self(0x100);

    pub fn exit_mask(mode: ExecMode) -> u16 {
        let mut flags = InsnFlags::EXIT | InsnFlags::MEM;
        if mode == ExecMode::Handler {
            flags |= InsnFlags::MAY_WRITE_PC;
        }
        Self::FAULT.0 | u16::from(flags)
    }

    #[inline(always)]
    pub fn intersects(self, mask: u16) -> bool {
        self.0 & mask != 0
    }

    #[inline(always)]
    pub(crate) fn success(flags: InsnFlags) -> Self {
        Self(u16::from(flags.bits()))
    }

    #[inline(always)]
    #[doc(hidden)]
    pub fn is_fault(self) -> bool {
        self.0 & Self::FAULT.0 != 0
    }

    #[inline(always)]
    #[doc(hidden)]
    pub fn flags(self) -> InsnFlags {
        debug_assert!(!self.is_fault());
        InsnFlags::from_bits(self.0 as u8)
    }
}

/// The integer and execution state that an instruction restores on a fault.
/// Mirrors the `repr(C)` prefix of `Registers<P>` that precedes the FP state
/// (`s`, `fpscr`); see the compile-time guards below.
// Match the concrete snapshot's copy and comparison code (see the v6m extraction and DESIGN.md §10.13).
#[derive(Copy, Eq)]
#[repr(C)]
pub(crate) struct IntRegisters<P: MainlineProfile> {
    r: [u32; 16],
    inactive_sp: u32,
    apsr: Apsr<P>,
    primask: bool,
    basepri: u8,
    faultmask: bool,
    control: u8,
    mode: ExecMode,
    it_state: u8,
    exception_number: u16,
    epsr_t: bool,
    msplim: u32,
    psplim: u32,
}

impl<P: MainlineProfile> Clone for IntRegisters<P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P: MainlineProfile> PartialEq for IntRegisters<P> {
    fn eq(&self, other: &Self) -> bool {
        self.r == other.r
            && self.inactive_sp == other.inactive_sp
            && self.apsr == other.apsr
            && self.primask == other.primask
            && self.basepri == other.basepri
            && self.faultmask == other.faultmask
            && self.control == other.control
            && self.mode == other.mode
            && self.it_state == other.it_state
            && self.exception_number == other.exception_number
            && self.epsr_t == other.epsr_t
            && self.msplim == other.msplim
            && self.psplim == other.psplim
    }
}

// The prefix cast in `IntRegisters::save` / `restore` relies on every
// field sitting at the same offset in both types and on the prefix ending
// where the FP state begins.
impl<P: MainlineProfile> IntRegisters<P> {
    #[inline(always)]
    pub fn sp_main(&self) -> u32 {
        if self.mode == ExecMode::Handler || self.control & 2 == 0 {
            self.r[13]
        } else {
            self.inactive_sp
        }
    }

    #[inline(always)]
    pub fn sp_process(&self) -> u32 {
        if self.mode == ExecMode::Handler || self.control & 2 == 0 {
            self.inactive_sp
        } else {
            self.r[13]
        }
    }

    const LAYOUT: () = {
        assert!(std::mem::offset_of!(Registers<P>, r) == std::mem::offset_of!(IntRegisters<P>, r));
        assert!(
            std::mem::offset_of!(Registers<P>, inactive_sp)
                == std::mem::offset_of!(IntRegisters<P>, inactive_sp)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, apsr) == std::mem::offset_of!(IntRegisters<P>, apsr)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, primask)
                == std::mem::offset_of!(IntRegisters<P>, primask)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, basepri)
                == std::mem::offset_of!(IntRegisters<P>, basepri)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, faultmask)
                == std::mem::offset_of!(IntRegisters<P>, faultmask)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, control)
                == std::mem::offset_of!(IntRegisters<P>, control)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, mode) == std::mem::offset_of!(IntRegisters<P>, mode)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, it_state)
                == std::mem::offset_of!(IntRegisters<P>, it_state)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, exception_number)
                == std::mem::offset_of!(IntRegisters<P>, exception_number)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, epsr_t)
                == std::mem::offset_of!(IntRegisters<P>, epsr_t)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, msplim)
                == std::mem::offset_of!(IntRegisters<P>, msplim)
        );
        assert!(
            std::mem::offset_of!(Registers<P>, psplim)
                == std::mem::offset_of!(IntRegisters<P>, psplim)
        );
        assert!(std::mem::offset_of!(Registers<P>, s) == std::mem::size_of::<IntRegisters<P>>());
    };
}

/// Compile-time guard: a field added to `Registers<P>` fails to compile here
/// until it is classified (snapshot prefix or FP state), and a prefix
/// field whose type differs from its `IntRegisters<P>` twin fails too.
#[allow(dead_code)]
fn registers_fields_are_classified<P: MainlineProfile>(reg: Registers<P>) {
    let Registers {
        r,
        inactive_sp,
        apsr,
        primask,
        basepri,
        faultmask,
        control,
        mode,
        it_state,
        exception_number,
        epsr_t,
        msplim,
        psplim,
        s: _,
        fpscr: _,
    } = reg;
    // Building the snapshot from the fields also pins each field's type.
    let _ = IntRegisters {
        r,
        inactive_sp,
        apsr,
        primask,
        basepri,
        faultmask,
        control,
        mode,
        it_state,
        exception_number,
        epsr_t,
        msplim,
        psplim,
    };
}

impl<P: MainlineProfile> IntRegisters<P> {
    #[inline(always)]
    #[allow(clippy::let_unit_value)]
    pub(crate) fn save(reg: &Registers<P>) -> Self {
        let _ = Self::LAYOUT;
        // SAFETY: Both types use repr(C) with identical prefix fields in
        // identical order. The assertion above proves the prefix ends at s.
        // All fields are Copy, and the source is a live Registers<P> value.
        unsafe { (reg as *const Registers<P>).cast::<Self>().read() }
    }

    #[inline(always)]
    fn restore(self, reg: &mut Registers<P>) {
        // SAFETY: The same asserted repr(C) prefix is valid for both types.
        // Writing it restores only the integer fields and their padding.
        unsafe { (reg as *mut Registers<P>).cast::<Self>().write(self) }
    }
}

/// Faults are uncommon on the instruction path. Keep rollback and SVC
/// retirement out of the successful instruction's code footprint.
#[cold]
#[inline(never)]
fn finish_failed_instruction<P: MainlineProfile>(
    state: &mut CpuState<P>,
    width: u8,
    was_in_it: bool,
    saved_reg: IntRegisters<P>,
    saved_fp: Option<([u32; 32], u32)>,
    saved_monitor: Option<ExclusiveTag>,
    error: CpuError<P>,
) -> CpuError<P> {
    if let CpuError::SvcCall { imm8 } = error {
        // SVC retires before the SVCall exception is taken: the stacked
        // return address is the next instruction and an SVC inside an IT
        // block advances ITSTATE.
        let value = state.pc().wrapping_add(u32::from(width));
        state.set_pc(value);
        if was_in_it {
            it_advance(state);
        }
        return CpuError::SvcCall { imm8 };
    }
    saved_reg.restore(&mut state.reg);
    if let Some((s, fpscr)) = saved_fp {
        state.s = s;
        state.fpscr = fpscr;
    }
    state.local_monitor = saved_monitor;
    error
}

/// Reference executor: fetch live halfwords and preserve its Result path.
#[inline(always)]
fn execute_one_decoded_by<Ctx, B: BusAccessor<Ctx>, D: Decoder, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    decoder: &mut D,
    fast_fetch: &mut impl FetchPolicy<Ctx, B>,
) -> Result<InsnFlags, CpuError<P>> {
    // EPSR.T = 0 (exception entry to an even vector, or an exception return
    // that unstacked T = 0): every instruction faults with INVSTATE before
    // it is even fetched (ARMv8-M ARM ExecuteInstruction / B3.3).
    if !state.epsr_t {
        return Err(CpuError::InvalidState { target: state.pc() });
    }

    // Fetch first halfword. The fast path reads only side-effect-free memory
    // before checking execute permission. If it cannot serve the address,
    // the checked fetch rejects denied execution before accessing the bus.
    let slot = decoder.peek(state.pc());
    let hw1 = match fast_fetch.halfword(bus, ctx, state.pc()) {
        Some(value) => value,
        None => fetch(bus, ctx, state.pc())?,
    };

    // For a wide prefix, check the second halfword independently.
    let wide = decode::is_32bit_prefix(hw1);
    let hw2 = if wide {
        let addr = state.pc().wrapping_add(2);
        match fast_fetch.halfword(bus, ctx, addr) {
            Some(value) => value,
            None => fetch(bus, ctx, addr)?,
        }
    } else {
        0
    };

    // Decode
    let resolved = match decoder.decode_fetched(slot, hw1, hw2, wide) {
        Ok(resolved) => resolved,
        Err(error) => return Err(CpuError::DecodeError(error)),
    };
    execute_resolved(state, bus, ctx, ports, resolved)
}

#[inline(always)]
pub(crate) fn execute_resolved<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    resolved: &Entry,
) -> Result<InsnFlags, CpuError<P>> {
    let insn = &resolved.insn;
    let flags = resolved.flags;
    // IT block: determine whether this instruction should be executed.
    // The IT instruction itself is never conditionally skipped (nested IT is
    // UNPREDICTABLE per ARMv8-M — we treat it as "starts a new block"). For
    // all other instructions, if ITSTATE[3:0] != 0 we are in an IT block and
    // must evaluate ITSTATE[7:4] as the current condition.
    let is_it_insn = flags.has(InsnFlags::IT);
    let was_in_it = in_it_block(state);
    let should_execute = if was_in_it && !is_it_insn {
        let cond = (state.it_state >> 4) & 0x0F;
        eval_condition(cond, &state.apsr)
    } else {
        true
    };
    let is_vfp = should_execute && flags.has(InsnFlags::VFP);
    #[cfg(debug_assertions)]
    let debug_fp = (state.s, state.fpscr);
    #[cfg(debug_assertions)]
    let debug_monitor = state.local_monitor;

    if should_execute {
        // A defined encoding the emulator does not model: stop instead of
        // delivering UNDEFINSTR (`super::unmodelled`).
        if let DecodedInsn::Undefined { .. } = insn {
            let (hw1, hw2) = resolved.halfwords();
            // RP2350 Undefined encodings report a narrow decoded width even
            // when their fetched encoding was Thumb-32.
            if decode::is_32bit_prefix(hw1) && super::unmodelled::is_unmodelled_defined(hw1, hw2) {
                return Err(CpuError::UnmodelledInstruction { hw1, hw2 });
            }
        }
        // Commit-on-success (fault step F2): instructions that can fail after
        // a write retain the snapshot and SP-limit checks. Multiword integer
        // transfers may write SP, but check_sp_writeback/check_sp_limit in
        // their bodies tests the same new SP before any access or commit, so
        // the generic post-body check cannot fail for these decoded forms.
        // Debug builds snapshot and verify this classification on every
        // instruction. The skipped IT path below is unchanged.
        // Every other architectural fault
        // leaves the register file exactly as it was, whatever the
        // executor had already written (LDM register loads, writeback,
        // FPCA, ...). Memory is protected separately: multi-access
        // instructions preflight every access (`preflight_words`,
        // `check_unaligned`) and SP-writeback stores check the stack limit
        // before storing. A real access can still fail after a successful
        // probe and earlier stores then remain visible. The DCP state
        // (`CpuState::dcp`) is not rolled back — its
        // only failure is the `Unimplemented` emulator stop.
        // FP state (S0-S31 and FPSCR) is snapshotted only for `is_vfp_insn`,
        // so every instruction that writes it must have that classification;
        // the error-path debug assertion catches violations in debug builds.
        let rollback_free = flags.has(InsnFlags::ROLLBACK_FREE);
        if rollback_free {
            #[cfg(debug_assertions)]
            let saved_reg = IntRegisters::save(&state.reg);
            // A failed rollback-free instruction returns at once; debug
            // builds first check that it left no architectural trace.
            #[cfg(debug_assertions)]
            macro_rules! fail {
                ($e:expr) => {{
                    debug_assert!(IntRegisters::save(&state.reg) == saved_reg);
                    debug_assert_eq!((state.s, state.fpscr), debug_fp);
                    debug_assert_eq!(state.local_monitor, debug_monitor);
                    return Err($e);
                }};
            }
            #[cfg(not(debug_assertions))]
            macro_rules! fail {
                ($e:expr) => {
                    return Err($e)
                };
            }
            #[cfg(debug_assertions)]
            macro_rules! run {
                ($call:expr) => {
                    match $call {
                        Ok(advanced) => advanced,
                        Err(e) => fail!(e),
                    }
                };
            }
            #[cfg(not(debug_assertions))]
            macro_rules! run {
                ($call:expr) => {
                    $call?
                };
            }
            if is_vfp {
                if fpu_enabled(state, bus, ctx) {
                    run!(execute_fp_check(state, bus, ctx));
                } else {
                    fail!(CpuError::NoCoprocessor);
                }
            }
            let advanced = run!(execute_insn(state, bus, ctx, ports, insn));
            #[cfg(debug_assertions)]
            {
                if !super::decode_cache::sp_checked_in_body(insn) {
                    debug_assert_eq!(state.sp_main(), saved_reg.sp_main());
                    debug_assert_eq!(state.sp_process(), saved_reg.sp_process());
                }
                debug_assert!(is_vfp || (state.s, state.fpscr) == debug_fp);
            }
            if advanced {
                let value = state.pc().wrapping_add(u32::from(resolved.width));
                state.set_pc(value);
            }
            if was_in_it && !is_it_insn {
                it_advance(state);
            }
            return Ok(flags);
        }
        // Only fallible instructions reach this point (`rollback_free`
        // returned above). The `Option` shape is kept on purpose: a version
        // with a plain snapshot (and the SP-limit check without the
        // `let Some`) measured +12 Callgrind Ir per `step_one` tick.
        let saved_reg =
            (cfg!(debug_assertions) || !rollback_free).then(|| IntRegisters::save(&state.reg));
        let saved_fp = (is_vfp && saved_reg.is_some()).then(|| (state.s, state.fpscr));
        let saved_monitor = saved_reg.map(|_| state.local_monitor);
        // Keep this gate inside the commit-on-success region, after the
        // IT condition has been evaluated.
        let fp_gate = if is_vfp {
            if fpu_enabled(state, bus, ctx) {
                execute_fp_check(state, bus, ctx)
            } else {
                Err(CpuError::NoCoprocessor)
            }
        } else {
            Ok(())
        };
        let result = match fp_gate {
            Ok(()) => execute_insn(state, bus, ctx, ports, insn),
            Err(e) => Err(e),
        };
        let result = match result {
            Ok(advanced) => {
                // SP writes by ordinary instructions (ADD / SUB / MOV SP, LDR
                // / LDM writeback, POP, ...) are limit-checked after the fact
                // and rolled back; MSR MSP / PSP is exempt (ARMv8-M).
                'sp_limits: {
                    if !rollback_free
                        && !matches!(insn, DecodedInsn::Msr { .. })
                        && let Some(saved_reg) = saved_reg
                    {
                        if state.sp_main() != saved_reg.sp_main()
                            && let Err(e) = check_sp_limit(state, bus, ctx, true, state.sp_main())
                        {
                            break 'sp_limits Err(e);
                        }
                        if state.sp_process() != saved_reg.sp_process()
                            && let Err(e) =
                                check_sp_limit(state, bus, ctx, false, state.sp_process())
                        {
                            break 'sp_limits Err(e);
                        }
                    }
                    Ok(advanced)
                }
            }
            Err(e) => Err(e),
        };
        let pc_advanced = match result {
            Ok(advanced) => advanced,
            Err(e) => {
                #[cfg(debug_assertions)]
                debug_assert!(is_vfp || (state.s, state.fpscr) == debug_fp);
                return Err(finish_failed_instruction(
                    state,
                    resolved.width,
                    was_in_it,
                    saved_reg.expect("fallible instruction snapshot"),
                    saved_fp,
                    saved_monitor.expect("fallible instruction monitor"),
                    e,
                ));
            }
        };
        if pc_advanced {
            let value = state.pc().wrapping_add(u32::from(resolved.width));
            state.set_pc(value);
        }
    } else {
        // Conditionally skipped inside an IT block: just advance past it.
        let value = state.pc().wrapping_add(u32::from(resolved.width));
        state.set_pc(value);
    }

    // ITAdvance: only for instructions inside an existing IT block. The IT
    // instruction itself overwrites ITSTATE; don't shift the value it just
    // wrote. Normal instructions outside any block leave ITSTATE at 0.
    if was_in_it && !is_it_insn {
        it_advance(state);
    }

    #[cfg(debug_assertions)]
    debug_assert!(
        is_vfp || matches!(insn, DecodedInsn::Vlazy { .. }) || (state.s, state.fpscr) == debug_fp
    );
    Ok(flags)
}

/// Execute a decoded instruction.
/// Returns `true` if PC should advance by instruction width (fallthrough),
/// `false` if the instruction set PC directly (branch).
#[inline(never)]
pub(crate) fn execute_insn<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    execute_hot_body::<false, _, _, _>(state, bus, ctx, ports, insn)
}

// Only the common instruction bodies are inlined into the fused loop.
#[inline(always)]
pub(crate) fn execute_hot_body<const FUSED: bool, Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        DecodedInsn::It { firstcond, mask } => {
            // Set ITSTATE: top nibble = firstcond, low nibble = mask.
            // The block length and per-instruction T/E pattern are fully
            // encoded in these 8 bits; execute_one handles the conditional
            // skip and ITAdvance on subsequent instructions.
            state.it_state = (firstcond << 4) | mask;
            Ok(true)
        }

        // --- Move ---
        DecodedInsn::MovsImm8 { rd, imm8 } => {
            // MOV (immediate) T1: setflags = !InITBlock().
            logic_writeback(state, rd, imm8 as u32);
            Ok(true)
        }

        DecodedInsn::MovRegHigh { rd, rm } => {
            // MOV (register, high) does NOT update flags; Rd or Rm may be PC.
            let value = read_reg_or_pc(state, rm);
            if rd == 15 {
                state.set_pc(value & !1);
                Ok(false)
            } else {
                state.write_reg(rd, value);
                Ok(true)
            }
        }

        // --- Add ---
        DecodedInsn::AddReg3 { rd, rn, rm } => {
            add_flags_writeback(state, rd, state.read_reg(rn), state.read_reg(rm), false);
            Ok(true)
        }

        DecodedInsn::AddImm3 { rd, rn, imm3 } => {
            add_flags_writeback(state, rd, state.read_reg(rn), imm3 as u32, false);
            Ok(true)
        }

        DecodedInsn::AddImm8 { rdn, imm8 } => {
            add_flags_writeback(state, rdn, state.read_reg(rdn), imm8 as u32, false);
            Ok(true)
        }

        DecodedInsn::AddRegHigh { rd, rm } => {
            // ADD (register, high) does NOT update flags; Rd or Rm may be PC.
            let rd_val = read_reg_or_pc(state, rd);
            let rm_val = read_reg_or_pc(state, rm);
            let result = rd_val.wrapping_add(rm_val);
            if rd == 15 {
                state.set_pc(result & !1);
                Ok(false)
            } else {
                state.write_reg(rd, result);
                Ok(true)
            }
        }

        // --- Sub ---
        DecodedInsn::SubReg3 { rd, rn, rm } => {
            add_flags_writeback(state, rd, state.read_reg(rn), !state.read_reg(rm), true);
            Ok(true)
        }

        DecodedInsn::SubImm3 { rd, rn, imm3 } => {
            add_flags_writeback(state, rd, state.read_reg(rn), !(imm3 as u32), true);
            Ok(true)
        }

        DecodedInsn::SubImm8 { rdn, imm8 } => {
            add_flags_writeback(state, rdn, state.read_reg(rdn), !(imm8 as u32), true);
            Ok(true)
        }

        // --- Compare ---
        DecodedInsn::CmpImm8 { rn, imm8 } => {
            compare_flags(state, state.read_reg(rn), !(imm8 as u32), true);
            Ok(true)
        }

        DecodedInsn::CmpReg { rn, rm } => {
            compare_flags(state, state.read_reg(rn), !state.read_reg(rm), true);
            Ok(true)
        }

        DecodedInsn::CmpRegHigh { rn, rm } => {
            // CMP (register, high) — Rn or Rm may be PC.
            let rn_val = read_reg_or_pc(state, rn);
            let rm_val = read_reg_or_pc(state, rm);
            compare_flags(state, rn_val, !rm_val, true);
            Ok(true)
        }

        DecodedInsn::CmnReg { rn, rm } => {
            compare_flags(state, state.read_reg(rn), state.read_reg(rm), false);
            Ok(true)
        }

        // --- Shift (immediate) ---
        DecodedInsn::LslImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            // LSL #0 = MOV Rd, Rm (carry unchanged). That encoding (MOV
            // (register) T2, `MOVS Rd, Rm`) is UNPREDICTABLE inside an IT
            // block; we treat it like the other shifts (no flag update).
            let (result, carry) = lsl_c(value, imm5 as u32, state.apsr.c);
            shift_writeback(state, rd, result, carry);
            Ok(true)
        }

        DecodedInsn::LsrImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            // LSR #0 encodes LSR #32.
            let shift = if imm5 == 0 { 32 } else { imm5 as u32 };
            let (result, carry) = lsr_c(value, shift, state.apsr.c);
            shift_writeback(state, rd, result, carry);
            Ok(true)
        }

        DecodedInsn::AsrImm { rd, rm, imm5 } => {
            let value = state.read_reg(rm);
            // ASR #0 encodes ASR #32.
            let shift = if imm5 == 0 { 32 } else { imm5 as u32 };
            let (result, carry) = asr_c(value, shift, state.apsr.c);
            shift_writeback(state, rd, result, carry);
            Ok(true)
        }

        // --- Data processing (register) ---
        DecodedInsn::AndReg { rdn, rm } => {
            let result = state.read_reg(rdn) & state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::EorReg { rdn, rm } => {
            let result = state.read_reg(rdn) ^ state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::OrrReg { rdn, rm } => {
            let result = state.read_reg(rdn) | state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::BicReg { rdn, rm } => {
            let result = state.read_reg(rdn) & !state.read_reg(rm);
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::MvnReg { rd, rm } => {
            let result = !state.read_reg(rm);
            logic_writeback(state, rd, result);
            Ok(true)
        }

        DecodedInsn::TstReg { rn, rm } => {
            // AND, set flags, discard result.
            let result = state.read_reg(rn) & state.read_reg(rm);
            state.apsr.update_nz(result);
            Ok(true)
        }

        DecodedInsn::MulReg { rdn, rn } => {
            // MULS Rdn, Rn: Rdn = Rdn * Rn, sets N/Z.
            let result = state.read_reg(rdn).wrapping_mul(state.read_reg(rn));
            logic_writeback(state, rdn, result);
            Ok(true)
        }

        DecodedInsn::LslReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = lsl_c(value, shift, state.apsr.c);
            shift_writeback(state, rdn, result, carry);
            Ok(true)
        }

        DecodedInsn::LsrReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = lsr_c(value, shift, state.apsr.c);
            shift_writeback(state, rdn, result, carry);
            Ok(true)
        }

        DecodedInsn::AsrReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = asr_c(value, shift, state.apsr.c);
            shift_writeback(state, rdn, result, carry);
            Ok(true)
        }

        DecodedInsn::RorReg { rdn, rs } => {
            let value = state.read_reg(rdn);
            let shift = state.read_reg(rs) & 0xFF;
            let (result, carry) = ror_c(value, shift, state.apsr.c);
            shift_writeback(state, rdn, result, carry);
            Ok(true)
        }

        DecodedInsn::AdcReg { rdn, rm } => {
            let carry_in = state.apsr.c;
            add_flags_writeback(
                state,
                rdn,
                state.read_reg(rdn),
                state.read_reg(rm),
                carry_in,
            );
            Ok(true)
        }

        DecodedInsn::SbcReg { rdn, rm } => {
            let carry_in = state.apsr.c;
            add_flags_writeback(
                state,
                rdn,
                state.read_reg(rdn),
                !state.read_reg(rm),
                carry_in,
            );
            Ok(true)
        }

        DecodedInsn::RsbImm { rd, rn } => {
            // RSBS Rd, Rn, #0: Rd = 0 - Rn = AddWithCarry(NOT(Rn), 0, 1)
            add_flags_writeback(state, rd, !state.read_reg(rn), 0, true);
            Ok(true)
        }

        // --- Load/Store (immediate offset) ---
        DecodedInsn::LdrImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 4);
            let value = read32_any(bus, ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StrImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 4);
            write32_any(bus, ctx, addr, state.read_reg(rt))?;
            Ok(true)
        }

        DecodedInsn::LdrbImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add(imm5 as u32);
            let value = bus.read8(ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrbImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add(imm5 as u32);
            bus.write8(ctx, addr, state.read_reg(rt) as u8)?;
            Ok(true)
        }

        DecodedInsn::LdrhImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 2);
            let value = read16_any(bus, ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrhImm { rt, rn, imm5 } => {
            let addr = state.read_reg(rn).wrapping_add((imm5 as u32) * 2);
            write16_any(bus, ctx, addr, state.read_reg(rt) as u16)?;
            Ok(true)
        }

        // --- Load/Store (register offset) ---
        DecodedInsn::LdrReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = read32_any(bus, ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StrReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            write32_any(bus, ctx, addr, state.read_reg(rt))?;
            Ok(true)
        }

        DecodedInsn::LdrbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read8(ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            bus.write8(ctx, addr, state.read_reg(rt) as u8)?;
            Ok(true)
        }

        DecodedInsn::LdrhReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = read16_any(bus, ctx, addr)?;
            state.write_reg(rt, value as u32);
            Ok(true)
        }

        DecodedInsn::StrhReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            write16_any(bus, ctx, addr, state.read_reg(rt) as u16)?;
            Ok(true)
        }

        // --- Load/Store (SP-relative) ---
        DecodedInsn::LdrSpImm { rt, imm8 } => {
            let addr = state.sp().wrapping_add((imm8 as u32) * 4);
            let value = read32_any(bus, ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StrSpImm { rt, imm8 } => {
            let addr = state.sp().wrapping_add((imm8 as u32) * 4);
            write32_any(bus, ctx, addr, state.read_reg(rt))?;
            Ok(true)
        }

        // --- LDR literal (PC-relative) ---
        DecodedInsn::LdrLiteral { rt, imm8 } => {
            let addr = state.literal_base_pc().wrapping_add((imm8 as u32) * 4);
            let value = read32_any(bus, ctx, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        // --- Generate address ---
        DecodedInsn::Adr { rd, imm8 } => {
            let result = state.literal_base_pc().wrapping_add((imm8 as u32) * 4);
            state.write_reg(rd, result);
            Ok(true)
        }

        // --- Branch ---
        DecodedInsn::BranchUncond { imm11 } => {
            // Target = architectural_pc + offset = (pc + 4) + offset
            let value = state.architectural_pc().wrapping_add(imm11 as u32);
            state.set_pc(value);
            Ok(false)
        }

        DecodedInsn::BranchCond { cond, imm8 } => {
            if eval_condition(cond, &state.apsr) {
                let value = state.architectural_pc().wrapping_add(imm8 as u32);
                state.set_pc(value);
            } else {
                // Not taken: advance past this 16-bit instruction.
                let value = state.pc().wrapping_add(2);
                state.set_pc(value);
            }
            Ok(false)
        }

        DecodedInsn::Bl { offset } => {
            // LR = address of next instruction | 1 (Thumb bit)
            let value = state.pc().wrapping_add(4) | 1;
            state.set_lr(value);
            let value = state.architectural_pc().wrapping_add(offset as u32);
            state.set_pc(value);
            Ok(false)
        }

        DecodedInsn::BranchCondWide { cond, offset } => {
            // 32-bit conditional branch. Unlike the 16-bit form, the
            // not-taken path must advance PC by 4.
            if eval_condition(cond, &state.apsr) {
                let value = state.architectural_pc().wrapping_add(offset as u32);
                state.set_pc(value);
            } else {
                let value = state.pc().wrapping_add(4);
                state.set_pc(value);
            }
            Ok(false)
        }

        DecodedInsn::BranchUncondWide { offset } => {
            let value = state.architectural_pc().wrapping_add(offset as u32);
            state.set_pc(value);
            Ok(false)
        }

        DecodedInsn::Cbz { rn, offset } => {
            // Compare and branch forward if Rn == 0. CBZ/CBNZ never modify flags.
            if state.read_reg(rn) == 0 {
                let value = state.architectural_pc().wrapping_add(offset as u32);
                state.set_pc(value);
            } else {
                let value = state.pc().wrapping_add(2);
                state.set_pc(value);
            }
            Ok(false)
        }

        DecodedInsn::Cbnz { rn, offset } => {
            if state.read_reg(rn) != 0 {
                let value = state.architectural_pc().wrapping_add(offset as u32);
                state.set_pc(value);
            } else {
                let value = state.pc().wrapping_add(2);
                state.set_pc(value);
            }
            Ok(false)
        }

        DecodedInsn::Bx { rm } => {
            // BXWritePC: an EXC_RETURN value is kept intact so the system
            // loop (the SoC step loop) performs exception return;
            // otherwise bit 0 = 0 is INVSTATE (no silent Thumb-bit clear).
            let addr = state.read_reg(rm);
            bx_write_pc(state, addr)?;
            Ok(false)
        }

        DecodedInsn::Blx { rm } => {
            let link = state.pc().wrapping_add(2) | 1;
            blx_write_pc(state, state.read_reg(rm), link)?;
            Ok(false)
        }
        DecodedInsn::Bxns { .. } | DecodedInsn::Blxns { .. } | DecodedInsn::Sg => {
            execute_security(state, insn)
        }

        // --- Thumb-32 data processing: plain binary immediate ---
        DecodedInsn::MovwImm16 { rd, imm16 } => {
            state.write_reg(rd, imm16 as u32);
            Ok(true)
        }

        DecodedInsn::MovtImm16 { rd, imm16 } => {
            // MOVT: Rd[31:16] := imm16, Rd[15:0] unchanged.
            let old = state.read_reg(rd) & 0x0000_FFFF;
            state.write_reg(rd, old | ((imm16 as u32) << 16));
            Ok(true)
        }

        DecodedInsn::AddwImm { rd, rn, imm12 } => {
            // ADDW: Rd = Rn + zero_ext(imm12). No flags.
            // Rn=15 is encoded ADR T3 and must use Align(PC, 4) = literal_base_pc.
            let base = if rn == 15 {
                state.literal_base_pc()
            } else {
                state.read_reg(rn)
            };
            state.write_reg(rd, base.wrapping_add(imm12 as u32));
            Ok(true)
        }

        DecodedInsn::SubwImm { rd, rn, imm12 } => {
            // SUBW: Rd = Rn - zero_ext(imm12). No flags.
            // Rn=15 is encoded ADR T4 and must use Align(PC, 4).
            let base = if rn == 15 {
                state.literal_base_pc()
            } else {
                state.read_reg(rn)
            };
            state.write_reg(rd, base.wrapping_sub(imm12 as u32));
            Ok(true)
        }

        // --- Thumb-32 data processing: modified immediate ---
        DecodedInsn::DataProcImm {
            op,
            rd,
            rn,
            imm12,
            setflags,
        } => {
            // Expand with the *current* APSR.C so the special-case branch
            // (imm12[11:10] == 00) correctly preserves C on flag-setting
            // logical ops.
            let (imm32, carry_out) = thumb_expand_imm_c(imm12 as u32, state.apsr.c);
            execute_data_proc(
                state,
                op,
                rd,
                rn,
                imm32,
                ImmShift::None,
                carry_out,
                setflags,
            );
            Ok(true)
        }

        // --- Thumb-32 data processing: shifted register ---
        DecodedInsn::DataProcReg {
            op,
            rd,
            rn,
            rm,
            shift,
            setflags,
        } => {
            let rm_val = state.read_reg(rm);
            execute_data_proc(state, op, rd, rn, rm_val, shift, state.apsr.c, setflags);
            Ok(true)
        }

        // --- Thumb-32 load/store single ---
        // LDR.W with Rt = PC (the decoder only lets Rt = 15 through for
        // word loads) is LoadWritePC: base writeback first, then an
        // interworking branch.
        DecodedInsn::LoadStoreImm {
            op: LoadStoreOp::Ldr,
            rt: 15,
            rn,
            imm,
            index,
            wback,
            ..
        } => {
            let base = state.read_reg(rn);
            let offset_addr = base.wrapping_add(imm as u32);
            let addr = if index { offset_addr } else { base };
            // LoadWritePC: an unaligned address is UNPREDICTABLE (ARM
            // ARM LDR pseudocode); fault like LDM/POP {PC}.
            let value = bus.read32(ctx, addr)?;
            // Validate before the base writeback commits (no partial
            // retire on INVSTATE).
            check_interworking_target(state, value)?;
            if wback {
                state.write_reg(rn, offset_addr);
            }
            bx_write_pc(state, value)?;
            Ok(false)
        }

        DecodedInsn::LoadStoreImm {
            op,
            rt,
            rn,
            imm,
            index,
            wback,
            unpriv,
        } => {
            // LDRT / STRT family: checked as an unprivileged access.
            let prev = unpriv.then(|| bus.set_access_mode(CpuAccessMode::Unprivileged));
            let result = execute_load_store_imm(state, bus, ctx, op, rt, rn, imm, index, wback);
            if let Some(prev) = prev {
                bus.set_access_mode(prev);
            }
            result?;
            Ok(true)
        }

        DecodedInsn::LoadStoreReg {
            op,
            rt,
            rn,
            rm,
            shift,
        } => {
            let base = state.read_reg(rn);
            let offset = state.read_reg(rm) << shift;
            let addr = base.wrapping_add(offset);
            if op == LoadStoreOp::Ldr && rt == 15 {
                let value = bus.read32(ctx, addr)?; // aligned: LoadWritePC
                bx_write_pc(state, value)?;
                return Ok(false);
            }
            execute_load_store_at(state, bus, ctx, op, rt, addr)?;
            Ok(true)
        }

        DecodedInsn::LoadStoreLiteral { op, rt, imm } => {
            // Base is Align(PC, 4) per ARMv8-M; reuse literal_base_pc helper.
            let addr = state.literal_base_pc().wrapping_add(imm as u32);
            if op == LoadStoreOp::Ldr && rt == 15 {
                let value = bus.read32(ctx, addr)?; // aligned: LoadWritePC
                bx_write_pc(state, value)?;
                return Ok(false);
            }
            execute_load_store_at(state, bus, ctx, op, rt, addr)?;
            Ok(true)
        }

        DecodedInsn::MulW { .. } | DecodedInsn::LoadStoreDual { .. } => {
            super::execute_int::execute_hot(state, bus, ctx, insn)
        }
        _ => {
            if FUSED {
                execute_warm_body(state, bus, ctx, ports, insn)
            } else {
                dispatch_non_hot(state, bus, ctx, ports, insn)
            }
        }
    }
}

/// Keep multiword dispatch outside the fused loop to preserve its register
/// allocation (DESIGN.md §10.13). The reference path can inline it directly.
#[inline(never)]
fn execute_warm_body<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    dispatch_non_hot(state, bus, ctx, ports, insn)
}

#[inline(always)]
fn dispatch_non_hot<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        DecodedInsn::Ldm { .. }
        | DecodedInsn::Stm { .. }
        | DecodedInsn::Push { .. }
        | DecodedInsn::Pop { .. }
        | DecodedInsn::LdmW { .. }
        | DecodedInsn::StmW { .. } => transfer_registers(state, bus, ctx, insn),
        vfp_memory_kinds!() | vfp_register_kinds!() => {
            execute_vfp_body(state, bus, ctx, ports, insn)
        }
        _ => execute_cold_body(state, bus, ctx, ports, insn),
    }
}

#[inline(never)]
fn execute_cold_body<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        // --- Sign/zero extend ---
        DecodedInsn::Sxth { rd, rm } => {
            let value = state.read_reg(rm) as u16 as i16 as i32 as u32;
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Sxtb { rd, rm } => {
            let value = state.read_reg(rm) as u8 as i8 as i32 as u32;
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Uxth { rd, rm } => {
            let value = state.read_reg(rm) & 0xFFFF;
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Uxtb { rd, rm } => {
            let value = state.read_reg(rm) & 0xFF;
            state.write_reg(rd, value);
            Ok(true)
        }

        // --- Reverse bytes ---
        DecodedInsn::Rev { rd, rm } => {
            let value = state.read_reg(rm).swap_bytes();
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Rev16 { rd, rm } => {
            // Swap bytes within each halfword.
            let v = state.read_reg(rm);
            let lo = ((v & 0xFF) << 8) | ((v >> 8) & 0xFF);
            let hi = (((v >> 16) & 0xFF) << 8) | ((v >> 24) & 0xFF);
            state.write_reg(rd, (hi << 16) | lo);
            Ok(true)
        }

        DecodedInsn::Revsh { rd, rm } => {
            // Reverse bytes of low halfword, sign-extend to 32 bits.
            let v = state.read_reg(rm) as u16;
            let swapped = v.rotate_left(8);
            state.write_reg(rd, swapped as i16 as i32 as u32);
            Ok(true)
        }

        DecodedInsn::LdrsbReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = bus.read8(ctx, addr)? as i8 as i32 as u32;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::LdrshReg { rt, rn, rm } => {
            let addr = state.read_reg(rn).wrapping_add(state.read_reg(rm));
            let value = read16_any(bus, ctx, addr)? as i16 as i32 as u32;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::AddSpImm { rd, imm8 } => {
            let result = state.sp().wrapping_add((imm8 as u32) * 4);
            state.write_reg(rd, result);
            Ok(true)
        }

        DecodedInsn::AddSpSp { imm7 } => {
            let value = state.sp().wrapping_add((imm7 as u32) * 4);
            state.set_sp(value);
            Ok(true)
        }

        DecodedInsn::SubSpSp { imm7 } => {
            let value = state.sp().wrapping_sub((imm7 as u32) * 4);
            state.set_sp(value);
            Ok(true)
        }

        // --- Supervisor / breakpoint ---
        DecodedInsn::Svc { imm8 } => {
            // SVC triggers an exception; full handling lands in Step 12.
            Err(CpuError::SvcCall { imm8 })
        }

        DecodedInsn::Bkpt { imm8 } => {
            // BKPT halts for the debugger. Reported via CpuError<P> for now;
            // the test harness can treat this as an expected stop condition.
            Err(CpuError::Breakpoint { imm8 })
        }

        // --- Hints (mostly no-ops) ---
        DecodedInsn::Nop => {
            eval_hint(state, HintOp::Nop);
            Ok(true)
        }
        DecodedInsn::Yield => {
            eval_hint(state, HintOp::Yield);
            Ok(true)
        }
        DecodedInsn::Wfi => {
            eval_hint(state, HintOp::Wfi);
            Ok(true)
        }
        DecodedInsn::Wfe => {
            eval_hint(state, HintOp::Wfe);
            Ok(true)
        }
        DecodedInsn::Sev => {
            eval_hint(state, HintOp::Sev);
            Ok(true)
        }

        // --- CPS (PRIMASK / FAULTMASK) ---
        // DDI0403E B5.2.1: CPS has no effect from unprivileged Thread mode.
        DecodedInsn::Cpsie
        | DecodedInsn::Cpsid
        | DecodedInsn::CpsieF
        | DecodedInsn::CpsidF
        | DecodedInsn::CpsieIf
        | DecodedInsn::CpsidIf
            if !super::coproc_access::is_privileged(state) =>
        {
            Ok(true)
        }
        DecodedInsn::Cpsie => {
            state.primask = false;
            Ok(true)
        }

        DecodedInsn::Cpsid => {
            state.primask = true;
            Ok(true)
        }

        DecodedInsn::CpsieF => {
            // Clearing FAULTMASK is always permitted (ARMv8-M CPS
            // pseudocode) once the privilege check above passed.
            state.faultmask = false;
            Ok(true)
        }

        DecodedInsn::CpsidF => {
            // CPSID f sets FAULTMASK only when ExecutionPriority() > -1:
            // it has no effect in the HardFault / NMI handlers.
            if faultmask_settable(state) {
                state.faultmask = true;
            }
            Ok(true)
        }

        DecodedInsn::CpsieIf => {
            state.primask = false;
            state.faultmask = false;
            Ok(true)
        }

        DecodedInsn::CpsidIf => {
            state.primask = true;
            if faultmask_settable(state) {
                state.faultmask = true;
            }
            Ok(true)
        }

        // --- System register access (32-bit) ---
        DecodedInsn::Mrs { rd, sysm } => {
            let value = read_special_reg(state, sysm);
            state.write_reg(rd, value);
            Ok(true)
        }

        DecodedInsn::Msr { rn, sysm, mask } => {
            let value = state.read_reg(rn);
            write_special_reg(state, sysm, mask, value);
            Ok(true)
        }

        // --- Memory barriers (no-op on single-core emulator) ---
        DecodedInsn::Dmb | DecodedInsn::Dsb | DecodedInsn::Isb => Ok(true),

        // --- Thumb-32 CLZ / RBIT ---
        DecodedInsn::Clz { rd, rm } => {
            let value = state.read_reg(rm);
            state.write_reg(rd, value.leading_zeros());
            Ok(true)
        }

        DecodedInsn::Rbit { rd, rm } => {
            let value = state.read_reg(rm);
            state.write_reg(rd, value.reverse_bits());
            Ok(true)
        }

        DecodedInsn::Sdiv { rd, rn, rm } => {
            // Signed integer division, truncates toward zero. Division by
            // zero returns 0, or raises UsageFault DIVBYZERO when
            // CCR.DIV_0_TRP = 1.
            let n = state.read_reg(rn) as i32;
            let m = state.read_reg(rm) as i32;
            if m == 0 && read_ccr(bus, ctx) & CCR_DIV_0_TRP != 0 {
                return Err(CpuError::DivideByZero);
            }
            let result = if m == 0 {
                0
            } else {
                // i32::MIN / -1 overflows; ARM says the result is INT_MIN.
                n.wrapping_div(m)
            };
            state.write_reg(rd, result as u32);
            Ok(true)
        }

        DecodedInsn::Udiv { rd, rn, rm } => {
            let n = state.read_reg(rn);
            let m = state.read_reg(rm);
            if m == 0 && read_ccr(bus, ctx) & CCR_DIV_0_TRP != 0 {
                return Err(CpuError::DivideByZero);
            }
            let result = if m == 0 { 0 } else { n / m };
            state.write_reg(rd, result);
            Ok(true)
        }

        // --- Thumb-32 bit field operations ---
        DecodedInsn::Bfi { rd, rn, lsb, width } => {
            // Insert width bits from Rn[0..width] into Rd[lsb..lsb+width],
            // leaving other bits of Rd unchanged.
            let src = state.read_reg(rn);
            let dst = state.read_reg(rd);
            let mask = bitfield_mask(lsb, width);
            let bits = ((src & bitfield_mask(0, width)) << lsb) & mask;
            state.write_reg(rd, (dst & !mask) | bits);
            Ok(true)
        }

        DecodedInsn::Bfc { rd, lsb, width } => {
            let dst = state.read_reg(rd);
            state.write_reg(rd, dst & !bitfield_mask(lsb, width));
            Ok(true)
        }

        DecodedInsn::Ubfx { rd, rn, lsb, width } => {
            let value = state.read_reg(rn);
            let extracted = (value >> lsb) & bitfield_mask(0, width);
            state.write_reg(rd, extracted);
            Ok(true)
        }

        DecodedInsn::Sbfx { rd, rn, lsb, width } => {
            let value = state.read_reg(rn);
            let extracted = (value >> lsb) & bitfield_mask(0, width);
            // Sign-extend from `width` bits.
            let sign_bit = 1u32 << (width - 1);
            let signed = if extracted & sign_bit != 0 {
                extracted | !bitfield_mask(0, width)
            } else {
                extracted
            };
            state.write_reg(rd, signed);
            Ok(true)
        }

        DecodedInsn::PreloadHint => {
            // PLD/PLI are hints; no architectural effect on the emulator.
            Ok(true)
        }

        // --- Thumb-32 integer ISA completion (Phase R-4) ---
        DecodedInsn::ShiftRegW { .. }
        | DecodedInsn::ExtendW { .. }
        | DecodedInsn::ReverseW { .. }
        | DecodedInsn::LongMul { .. }
        | DecodedInsn::LdrdLiteral { .. }
        | DecodedInsn::LoadExclusive { .. }
        | DecodedInsn::StoreExclusive { .. }
        | DecodedInsn::LoadAcquire { .. }
        | DecodedInsn::StoreRelease { .. }
        | DecodedInsn::Clrex
        | DecodedInsn::TableBranch { .. }
        | DecodedInsn::Tt { .. }
        | DecodedInsn::HintW { .. }
        | DecodedInsn::Ssat { .. }
        | DecodedInsn::Usat { .. } => super::execute_int::execute(state, bus, ctx, insn),

        // --- DSP extension (Phase R-4) ---
        DecodedInsn::Dsp(ref dsp) => Ok(super::dsp::execute(state, dsp)),

        DecodedInsn::Fp64(ref insn) => Ok(super::fp64::execute(state, insn)),

        // Non-FP coprocessor transfers / CDP: CPACR gate + dispatch by
        // coprocessor number (Phase R-4 coproc Step 0, see the SoC coprocessor interface).
        DecodedInsn::Mcr { .. }
        | DecodedInsn::Mrc { .. }
        | DecodedInsn::Mcrr { .. }
        | DecodedInsn::Mrrc { .. }
        | DecodedInsn::Cdp { .. } => P::coproc_execute(state, bus, ctx, ports, insn),

        // FPv5-SP-D16 completeness instructions (CPACR already checked
        // above via is_vfp_insn).
        DecodedInsn::Vldr64 { .. }
        | DecodedInsn::Vstr64 { .. }
        | DecodedInsn::Vmov2 { .. }
        | DecodedInsn::VcvtFixed { .. }
        | DecodedInsn::VcvtF32ToIntRm { .. }
        | DecodedInsn::VrintF32 { .. }
        | DecodedInsn::VcvtHalf { .. }
        | DecodedInsn::VselF32 { .. }
        | DecodedInsn::VmaxnmF32 { .. }
        | DecodedInsn::VminnmF32 { .. } => super::fp::execute(state, bus, ctx, insn),

        DecodedInsn::CoprocStub { rt, rt2 } => {
            if P::ARCH.is_v7() {
                return Err(CpuError::NoCoprocessor);
            }
            // RP2350 coprocessor stub: silent no-op. Any ARM destination
            // register listed by the decoder gets zero. We refuse to
            // touch r15 (PC) so a stray decode never branches the CPU.
            for reg in [rt, rt2].into_iter().flatten() {
                if reg < 15 {
                    state.write_reg(reg, 0);
                }
            }
            Ok(true)
        }

        DecodedInsn::Vlazy { load, rn } => secure_fp_transfer(state, bus, ctx, rn, load),
        DecodedInsn::Undefined { halfword } => Err(CpuError::UndefinedInstruction { halfword }),
        _ => unreachable!("handled by execute_hot_body, transfer_registers or execute_vfp_body"),
    }
}

/// The FP gate has passed. Keep the common VFP kinds out of the cold
/// body's frame without growing the inlined fused loop (DESIGN.md §10.13).
#[inline(never)]
pub(crate) fn execute_vfp_body<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        vfp_memory_kinds!() => super::fp::execute_memory(state, bus, ctx, insn),
        vfp_register_kinds!() => super::fp::execute_register(state, insn),
        _ => execute_cold_body(state, bus, ctx, ports, insn),
    }
}

/// Execute a Thumb-2 32-bit load/store with immediate offset and optional
/// pre/post-index writeback.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub(super) fn execute_load_store_imm<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    op: LoadStoreOp,
    rt: u8,
    rn: u8,
    imm: i32,
    index: bool,
    wback: bool,
) -> Result<(), CpuError<P>> {
    let base = state.read_reg(rn);
    let offset_addr = base.wrapping_add(imm as u32);
    let access_addr = if index { offset_addr } else { base };
    if wback {
        // `str rX, [sp, #-4]!` must not store when the new SP violates the
        // stack limit.
        check_sp_writeback(state, bus, ctx, rn, offset_addr)?;
    }

    execute_load_store_at(state, bus, ctx, op, rt, access_addr)?;

    if wback {
        state.write_reg(rn, offset_addr);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Unaligned single load/store support (Cortex-M33 LSU emulation)
// ---------------------------------------------------------------------------
//
// Real M33 supports unaligned word/halfword accesses to Normal memory for
// the single load/stores (LDR/LDRH/LDRSH/STR/STRH, any addressing form)
// when CCR.UNALIGN_TRP = 0 (the default; with UNALIGN_TRP = 1 they raise
// UsageFault UNALIGNED, fault step F2): the load/store unit splits the
// access into multiple bus transactions. The AHB fabric itself never sees
// an unaligned transfer — which is why `BusAccessor` keeps its
// aligned-only contract and the split lives here in the executor.
//
// The bus preflights the transfer and every byte of a split access before the first is performed
// (fault step F2), so a split access crossing into unmapped memory faults
// without a partial store or a consumed read side effect.
//
// LDM/STM/PUSH/POP, LDRD/STRD, exclusives, VLDR/VSTR/VLDM/VSTM and
// instruction fetch remain strict (alignment is architecturally required
// there: UNALIGNED regardless of UNALIGN_TRP), and the M0+ core (rp2040) is untouched
// (real M0+ HardFaults on any unaligned access).
//
// `BusAccessor::probe_unaligned` lets a SoC reject unaligned Device/MMIO
// transfers before any byte has a peripheral side effect; the memory-map
// knowledge stays in the bus. STM32F411 overrides it; RP2350 still uses the
// no-op default and splits Device accesses.

pub(super) fn read16_any<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
) -> Result<u16, BusError> {
    if addr.is_multiple_of(2) {
        bus.read16(ctx, addr)
    } else {
        check_unaligned(bus, ctx, addr, AccessWidth::HalfWord, BusAccessKind::Read)?;
        let lo = bus.read8(ctx, addr)? as u16;
        let hi = bus.read8(ctx, addr.wrapping_add(1))? as u16;
        Ok((hi << 8) | lo)
    }
}

#[inline(always)]
pub(super) fn read32_any<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
) -> Result<u32, BusError> {
    if addr.is_multiple_of(4) {
        bus.read32(ctx, addr)
    } else {
        read32_unaligned(bus, ctx, addr)
    }
}

#[inline(never)]
fn read32_unaligned<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
) -> Result<u32, BusError> {
    check_unaligned(bus, ctx, addr, AccessWidth::Word, BusAccessKind::Read)?;
    let mut value = 0u32;
    for i in 0..4 {
        value |= (bus.read8(ctx, addr.wrapping_add(i))? as u32) << (8 * i);
    }
    Ok(value)
}

fn write16_any<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    value: u16,
) -> Result<(), BusError> {
    if addr.is_multiple_of(2) {
        bus.write16(ctx, addr, value)
    } else {
        check_unaligned(bus, ctx, addr, AccessWidth::HalfWord, BusAccessKind::Write)?;
        bus.write8(ctx, addr, value as u8)?;
        bus.write8(ctx, addr.wrapping_add(1), (value >> 8) as u8)
    }
}

#[inline(always)]
pub(super) fn write32_any<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    value: u32,
) -> Result<(), BusError> {
    if addr.is_multiple_of(4) {
        bus.write32(ctx, addr, value)
    } else {
        write32_unaligned(bus, ctx, addr, value)
    }
}

#[inline(never)]
fn write32_unaligned<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    value: u32,
) -> Result<(), BusError> {
    check_unaligned(bus, ctx, addr, AccessWidth::Word, BusAccessKind::Write)?;
    for i in 0..4 {
        bus.write8(ctx, addr.wrapping_add(i), (value >> (8 * i)) as u8)?;
    }
    Ok(())
}

/// Perform the actual memory access for a Thumb-2 32-bit load/store single.
#[inline(always)]
pub(super) fn execute_load_store_at<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    op: LoadStoreOp,
    rt: u8,
    addr: u32,
) -> Result<(), CpuError<P>> {
    match op {
        LoadStoreOp::Ldr => {
            let value = read32_any(bus, ctx, addr)?;
            state.write_reg(rt, value);
        }
        LoadStoreOp::Str => {
            write32_any(bus, ctx, addr, state.read_reg(rt))?;
        }
        LoadStoreOp::Ldrb => {
            let value = bus.read8(ctx, addr)?;
            state.write_reg(rt, value as u32);
        }
        LoadStoreOp::Strb => {
            bus.write8(ctx, addr, state.read_reg(rt) as u8)?;
        }
        LoadStoreOp::Ldrh => {
            let value = read16_any(bus, ctx, addr)?;
            state.write_reg(rt, value as u32);
        }
        LoadStoreOp::Strh => {
            write16_any(bus, ctx, addr, state.read_reg(rt) as u16)?;
        }
        LoadStoreOp::Ldrsb => {
            let value = bus.read8(ctx, addr)? as i8 as i32 as u32;
            state.write_reg(rt, value);
        }
        LoadStoreOp::Ldrsh => {
            let value = read16_any(bus, ctx, addr)? as i16 as i32 as u32;
            state.write_reg(rt, value);
        }
    }
    Ok(())
}

/// Execute a Thumb-2 data-processing instruction, modified immediate
/// (`shift = None`, `carry_in` = ThumbExpandImm's carry) or shifted register
/// (`operand` = Rm, `carry_in` = APSR.C).
///
/// The shift is applied here rather than by the caller so the shifted
/// register form costs the fused loop one call like the immediate form,
/// whether or not the compiler inlines the shifter.
///
/// Logical ops (AND/BIC/ORR/ORN/EOR/MOV/MVN/TST/TEQ) use the shifter's
/// carry-out when S=1. Arithmetic ops (ADD/ADC/SBC/SUB/RSB/CMP/CMN)
/// compute their own carry and overflow via AddWithCarry.
fn execute_data_proc<P: MainlineProfile>(
    state: &mut CpuState<P>,
    op: DataProcOp,
    rd: u8,
    rn: u8,
    operand: u32,
    shift: ImmShift,
    carry_in: bool,
    setflags: bool,
) {
    let (imm, carry_from_imm) = apply_imm_shift_c(shift, operand, carry_in);
    let n = state.read_reg(rn);
    let c = state.apsr.c;

    match op {
        // --- Logical ops (carry_out from ThumbExpandImm, no V update) ---
        DataProcOp::And | DataProcOp::Tst => {
            let result = n & imm;
            if !matches!(op, DataProcOp::Tst) {
                state.write_reg(rd, result);
            }
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry_from_imm;
                // V unchanged
            }
        }
        DataProcOp::Bic => {
            let result = n & !imm;
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry_from_imm;
            }
        }
        DataProcOp::Orr => {
            let result = n | imm;
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry_from_imm;
            }
        }
        DataProcOp::Orn => {
            let result = n | !imm;
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry_from_imm;
            }
        }
        DataProcOp::Eor | DataProcOp::Teq => {
            let result = n ^ imm;
            if !matches!(op, DataProcOp::Teq) {
                state.write_reg(rd, result);
            }
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry_from_imm;
            }
        }
        DataProcOp::Mov => {
            // MOV imm (ORR Rn=15): result = imm
            state.write_reg(rd, imm);
            if setflags {
                state.apsr.update_nz(imm);
                state.apsr.c = carry_from_imm;
            }
        }
        DataProcOp::Mvn => {
            let result = !imm;
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry_from_imm;
            }
        }

        // --- Arithmetic ops (compute own carry/overflow via AddWithCarry) ---
        DataProcOp::Add | DataProcOp::Cmn => {
            let (result, carry, overflow) = add_with_carry(n, imm, false);
            if !matches!(op, DataProcOp::Cmn) {
                state.write_reg(rd, result);
            }
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.apsr.v = overflow;
            }
        }
        DataProcOp::Adc => {
            let (result, carry, overflow) = add_with_carry(n, imm, c);
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.apsr.v = overflow;
            }
        }
        DataProcOp::Sbc => {
            let (result, carry, overflow) = add_with_carry(n, !imm, c);
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.apsr.v = overflow;
            }
        }
        DataProcOp::Sub | DataProcOp::Cmp => {
            let (result, carry, overflow) = add_with_carry(n, !imm, true);
            if !matches!(op, DataProcOp::Cmp) {
                state.write_reg(rd, result);
            }
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.apsr.v = overflow;
            }
        }
        DataProcOp::Rsb => {
            // RSB: Rd = imm - Rn = AddWithCarry(NOT(Rn), imm, 1)
            let (result, carry, overflow) = add_with_carry(!n, imm, true);
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry;
                state.apsr.v = overflow;
            }
        }
    }
}

/// Security Extension branches are rare (the RP2350 boot ROM and NS
/// calls); keeping them out of `execute_hot_body` keeps that match, which
/// the fused quiet loops inline, the size it was before these instructions
/// were decoded (dual-core `b .` loops measured +4.5 host instructions per
/// emulated instruction with the arms inline).
#[cold]
#[inline(never)]
fn execute_security<P: MainlineProfile>(
    state: &mut CpuState<P>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    let rm = match *insn {
        DecodedInsn::Bxns { rm } | DecodedInsn::Blxns { rm } => rm,
        _ => return Ok(true),
    };
    if !state.coproc.enabled() {
        let addr = state.read_reg(rm);
        if matches!(insn, DecodedInsn::Bxns { .. }) {
            bx_write_pc(state, addr)?;
        } else {
            if addr & 1 == 0 {
                return Err(CpuError::InvalidState { target: addr });
            }
            let next = state.pc().wrapping_add(2) | 1;
            state.set_lr(next);
            state.set_pc(addr & !1);
        }
        return Ok(false);
    }
    let addr = state.read_reg(rm);
    if addr & !1 == 0xFEFF_FFFE {
        return Err(CpuError::NonSecureExecution { target: addr & !1 });
    }
    if addr & 1 == 0 {
        return Err(CpuError::NonSecureExecution { target: addr & !1 });
    }
    if matches!(insn, DecodedInsn::Blxns { .. }) {
        let next = state.pc().wrapping_add(2) | 1;
        state.set_lr(next);
    }
    state.set_pc(addr & !1);
    Ok(false)
}

#[cfg(test)]
mod tests {
    use crate::mainline::test_profile::TestProfile;
    type DecodeCache = super::DecodeCache<TestProfile>;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    struct InterworkingProfile;

    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    struct InterworkingSecurity(bool);

    impl super::SecurityState for InterworkingSecurity {
        fn enabled(&self) -> bool {
            self.0
        }
    }

    impl super::MainlineProfile for InterworkingProfile {
        const ARCH: super::MainlineArch = super::MainlineArch::V8MMainline;
        const FPU: crate::mainline::FpExtension = crate::mainline::FpExtension::FPv5Sp;
        type CoprocState = InterworkingSecurity;
        type CoprocFaultKind = crate::mainline::cortex_m33::CortexM33CoprocFault;
        type Ports<'a> = ();

        fn coproc_execute<Ctx, B: BusAccessor<Ctx>>(
            _state: &mut super::CpuState<Self>,
            _bus: &mut B,
            _ctx: &Ctx,
            _ports: &mut Self::Ports<'_>,
            _insn: &DecodedInsn,
        ) -> Result<bool, super::CpuError<Self>> {
            Err(super::CpuError::NoCoprocessor)
        }
    }

    #[test]
    fn interworking_targets_preserve_branch_and_fault_semantics() {
        use super::{CpuError, ExecMode};

        for (name, words) in [
            ("bx", [0x4708, 0]),
            ("blx", [0x4788, 0]),
            ("pop", [0xbd00, 0]),
            ("ldr", [0xf8d1, 0xf000]),
        ] as [(&str, [u16; 2]); 4]
        {
            for handler in [false, true] {
                for security in [false, true] {
                    for value in [
                        BUS_BASE + 0x40,
                        BUS_BASE + 0x41,
                        0xf000_0040,
                        0xf000_0041,
                        0xffff_ffe0,
                        0xffff_ffe1,
                        0xfeff_fffe,
                        0xfeff_ffff,
                    ] {
                        let mut state = super::CpuState::<InterworkingProfile> {
                            coproc: InterworkingSecurity(security),
                            ..Default::default()
                        };
                        state.set_pc(BUS_BASE);
                        state.set_sp_main(BUS_BASE + 0x300);
                        state.set_lr(0x1234_5679);
                        if handler {
                            state.set_mode(ExecMode::Handler);
                        }
                        let mut bus = MockBus::new(BUS_BASE, BUS_SIZE);
                        bus.load(BUS_BASE, &words[0].to_le_bytes());
                        if words[1] != 0 {
                            bus.load(BUS_BASE + 2, &words[1].to_le_bytes());
                        }
                        state.r[1] = if name == "ldr" {
                            BUS_BASE + 0x200
                        } else {
                            value
                        };
                        if name == "pop" {
                            bus.load(BUS_BASE + 0x300, &value.to_le_bytes());
                        } else if name == "ldr" {
                            bus.load(BUS_BASE + 0x200, &value.to_le_bytes());
                        }
                        let result = super::execute_one(&mut state, &mut bus, &());
                        let fnc_fault = security && value & !1 == 0xfeff_fffe;
                        let exc_return = handler && super::exc_return::is_exc_return(value);
                        let expected_error = if fnc_fault {
                            Some(CpuError::NonSecureExecution { target: value & !1 })
                        } else if value & 1 == 0 && (name == "blx" || !exc_return) {
                            Some(CpuError::InvalidState { target: value })
                        } else {
                            None
                        };
                        let faulted = expected_error.is_some();
                        assert_eq!(
                            result.map(|_| ()),
                            expected_error.map_or(Ok(()), Err),
                            "{name} handler={handler} security={security} value={value:#010x}"
                        );
                        if faulted {
                            assert_eq!(state.pc(), BUS_BASE);
                            assert_eq!(state.lr(), 0x1234_5679);
                            if name == "pop" {
                                assert_eq!(state.sp(), BUS_BASE + 0x300);
                            }
                        } else {
                            let expected_pc = if exc_return && name != "blx" {
                                value
                            } else {
                                value & !1
                            };
                            assert_eq!(state.pc(), expected_pc, "{name} value={value:#010x}");
                            assert_eq!(
                                state.lr(),
                                if name == "blx" {
                                    BUS_BASE + 3
                                } else {
                                    0x1234_5679
                                }
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn immediate_shift_matches_register_shifter_for_legal_amounts() {
        let words = [
            0,
            1,
            0x8000_0000,
            u32::MAX,
            0x7fff_ffff,
            0x1234_5678,
            0xdead_beef,
            0xa5c3_17e9,
        ];
        let mut shifts = vec![
            (ImmShift::None, ShiftType::Lsl, 0),
            (ImmShift::Rrx, ShiftType::Rrx, 1),
        ];
        for n in 1..=31 {
            shifts.push((ImmShift::Lsl(n), ShiftType::Lsl, n));
            shifts.push((ImmShift::Ror(n), ShiftType::Ror, n));
        }
        for n in 1..=32 {
            shifts.push((ImmShift::Lsr(n), ShiftType::Lsr, n));
            shifts.push((ImmShift::Asr(n), ShiftType::Asr, n));
        }
        for (shift, kind, amount) in shifts {
            for value in words {
                for carry in [false, true] {
                    assert_eq!(
                        apply_imm_shift_c(shift, value, carry),
                        apply_shift_c(kind, value, amount as u32, carry),
                        "{shift:?} {value:#x} C={carry}"
                    );
                }
            }
        }
    }

    use crate::mainline::fused;

    fn execute_one_cached_classified_result<const INLINE_HOT: bool, Ctx, B: BusAccessor<Ctx>>(
        state: &mut CpuState,
        bus: &mut B,
        ctx: &Ctx,
        ports: &mut (),
        cache: &mut DecodeCache,
        fast_fetch: &mut impl FetchPolicy<Ctx, B>,
        fp_ready: &mut bool,
    ) -> Result<InsnFlags, CpuError> {
        if !state.epsr_t {
            return Err(CpuError::InvalidState { target: state.pc() });
        }
        let mut fused = FusedState::new();
        fused.fp_ready = *fp_ready;
        let outcome = fused::execute_one_cached_classified::<INLINE_HOT, _, _, _>(
            state, bus, ctx, ports, cache, fast_fetch, &mut fused,
        );
        *fp_ready = fused.fp_ready;
        fused.finish(outcome).map(|()| outcome.flags())
    }
    use super::*;
    type CpuError = super::CpuError<TestProfile>;
    type CpuState = super::CpuState<TestProfile>;
    type Registers = super::Registers<TestProfile>;
    use mimop_core::bus::{AccessWidth, BusAccessKind, BusError, MockBus};

    const BUS_BASE: u32 = 0x2000_0000;
    const BUS_SIZE: usize = 0x1000;

    struct FastBus {
        inner: FpSweepBus,
        hit: bool,
    }

    impl BusAccessor<()> for FastBus {
        fn probe(
            &self,
            ctx: &(),
            addr: u32,
            width: AccessWidth,
            kind: BusAccessKind,
        ) -> Result<(), BusError> {
            self.inner.probe(ctx, addr, width, kind)
        }
        fn read_sysreg32(&mut self, ctx: &(), addr: u32) -> Result<u32, BusError> {
            self.inner.read_sysreg32(ctx, addr)
        }
        fn read8(&mut self, ctx: &(), addr: u32) -> Result<u8, BusError> {
            self.inner.read8(ctx, addr)
        }
        fn read16(&mut self, ctx: &(), addr: u32) -> Result<u16, BusError> {
            self.inner.read16(ctx, addr)
        }
        fn read32(&mut self, ctx: &(), addr: u32) -> Result<u32, BusError> {
            self.inner.read32(ctx, addr)
        }
        fn write8(&mut self, ctx: &(), addr: u32, v: u8) -> Result<(), BusError> {
            self.inner.write8(ctx, addr, v)
        }
        fn write16(&mut self, ctx: &(), addr: u32, v: u16) -> Result<(), BusError> {
            self.inner.write16(ctx, addr, v)
        }
        fn write32(&mut self, ctx: &(), addr: u32, v: u32) -> Result<(), BusError> {
            self.inner.write32(ctx, addr, v)
        }

        fn read_words_fast(&mut self, ctx: &(), addr: u32, out: &mut [u32]) -> bool {
            assert!(addr.is_multiple_of(4) && (1..=16).contains(&out.len()));
            if self
                .inner
                .probe_words(ctx, addr, out.len() as u32, BusAccessKind::Read)
                .is_err()
            {
                return false;
            }
            self.hit = true;
            for (i, w) in out.iter_mut().enumerate() {
                *w = self.inner.read32(ctx, addr + 4 * i as u32).unwrap();
            }
            true
        }
        fn write_words_fast(&mut self, ctx: &(), addr: u32, words: &[u32]) -> bool {
            assert!(addr.is_multiple_of(4) && (1..=16).contains(&words.len()));
            if self
                .inner
                .probe_words(ctx, addr, words.len() as u32, BusAccessKind::Write)
                .is_err()
            {
                return false;
            }
            self.hit = true;
            for (i, &w) in words.iter().enumerate() {
                self.inner.write32(ctx, addr + 4 * i as u32, w).unwrap();
            }
            true
        }
    }

    proptest::proptest! {
        #[test]
        fn multiword_matches_mock(
            mask in 1u16..=255, seed: u32, count in 1u16..=16,
            wb: bool, db: bool, extra: bool,
        ) {
            check_multiword(mask, seed, count, wb, db, extra);
        }
    }

    fn check_multiword(mask: u16, seed: u32, count: u16, wb: bool, db: bool, extra: bool) {
        let wide = (mask & !2) | 0x101;
        let mode = if db { 0xe901 } else { 0xe881 } | (u16::from(wb) << 5);
        let opt = u16::from(extra) << 8;
        for (hw1, hw2) in [
            (0xc900 | mask, 0),
            (0xc100 | mask, 0),
            (0xb400 | opt | mask, 0),
            (0xbc00 | opt | mask, 0),
            (mode, wide),
            (mode | 0x10, wide | (u16::from(extra) << 15)),
            (0xe92d, wide | 0x4000),
            (0xe8bd, wide | 0x8000),
            (0xecb1, 0x0a01),
            (0xeca1, 0x0a00 | count),
            (0xecb1, 0x0a00 | count),
            (0xed2d, 0x0a00 | count),
            (0xecbd, 0x0a00 | count),
            (0xecb1, 0x0a20),
        ] {
            let fp = hw1 >= 0xec00;
            for case in 0..5 {
                let base = BUS_BASE
                    + match case {
                        2 => 0xffc,
                        3 => 0x101,
                        _ => 0x200,
                    };
                let mut state = CpuState::default();
                state.set_pc(BUS_BASE);
                state.set_sp_main(base);
                state.set_control_bits(CONTROL_FPCA);
                if case == 4 {
                    state.msplim = base;
                }
                for (i, r) in state.r[..13].iter_mut().enumerate() {
                    *r = seed.wrapping_add(i as u32);
                }
                state.r[1] = base;
                state.s = std::array::from_fn(|i| (!seed).wrapping_add(i as u32));
                state.fpscr = seed;
                let before = state.clone();
                let mut actual = state.clone();
                let make_bus = || {
                    let mut bus = MockBus::new(BUS_BASE, BUS_SIZE);
                    bus.load(BUS_BASE, &hw1.to_le_bytes());
                    bus.load(BUS_BASE + 2, &hw2.to_le_bytes());
                    let start = base.wrapping_sub(128) & !3;
                    let end = (base + 128).min(BUS_BASE + BUS_SIZE as u32);
                    for addr in (start..end).step_by(4) {
                        let value = (seed ^ addr) & !1 | u32::from(case != 1);
                        bus.load(addr, &value.to_le_bytes());
                    }
                    FpSweepBus(bus, false.into(), 0.into())
                };
                let mut slow = make_bus();
                let mut fast = FastBus {
                    inner: make_bus(),
                    hit: false,
                };
                // Bare MockBus has no CPACR. FpSweepBus grants CP10 access.
                let expected = if fp {
                    execute_one(&mut state, &mut slow, &())
                } else {
                    execute_one(&mut state, &mut slow.0, &())
                };
                let result = execute_one(&mut actual, &mut fast, &());
                assert_eq!(result, expected, "{hw1:x} {hw2:x} case {case}");
                assert_eq!(actual, state);
                assert_eq!(
                    fast.inner.0.peek(BUS_BASE, BUS_SIZE),
                    slow.0.peek(BUS_BASE, BUS_SIZE)
                );
                // Fast halfword fetches bypass the MockBus log.
                let data = |a: &&mimop_core::bus::BusAccess| a.width == AccessWidth::Word;
                assert!(
                    fast.inner.0.access_log().iter().filter(data).eq(slow
                        .0
                        .access_log()
                        .iter()
                        .filter(data))
                );
                if case == 1 && (hw1 & 0xff00 == 0xbd00 || hw2 & 0x8000 != 0) {
                    assert!(matches!(result, Err(CpuError::InvalidState { .. })));
                    assert!(fast.hit);
                }
                if case == 0 {
                    assert!(result.is_ok(), "{hw1:x} {hw2:x} {result:?}");
                    assert_eq!(fast.hit, hw2 != 0x0a20, "{hw1:x} {hw2:x}");
                }
                if result.is_err() {
                    assert_eq!(actual.r, before.r);
                    assert_eq!(actual.s, before.s);
                    assert_eq!(actual.fpscr, before.fpscr);
                    assert!(
                        fast.inner
                            .0
                            .access_log()
                            .iter()
                            .all(|a| a.kind != BusAccessKind::Write)
                    );
                }
                if case == 4 && matches!(hw1, 0xb400..=0xb5ff | 0xe92d | 0xed2d) {
                    assert!(matches!(result, Err(CpuError::StackLimit { .. })));
                    assert!(!fast.hit);
                }
            }
        }
    }

    struct FpSweepBus(MockBus, std::cell::Cell<bool>, std::cell::Cell<u32>);

    #[derive(Default)]
    struct TestFetch;

    impl FetchPolicy<(), FpSweepBus> for TestFetch {
        fn word(&mut self, bus: &FpSweepBus, _: &(), addr: u32) -> Option<u32> {
            (addr & 1 == 0 && addr.wrapping_sub(BUS_BASE) <= BUS_SIZE as u32 - 4)
                .then(|| bus.0.peek_u32(addr))
        }

        fn halfword(&mut self, bus: &FpSweepBus, ctx: &(), addr: u32) -> Option<u16> {
            bus.fetch16_fast(ctx, addr)
        }
    }

    impl BusAccessor<()> for FpSweepBus {
        fn fetch16_fast(&self, _: &(), address: u32) -> Option<u16> {
            if address & 1 == 0 && (BUS_BASE..BUS_BASE + BUS_SIZE as u32).contains(&address) {
                Some(self.0.peek_u16(address))
            } else {
                None
            }
        }
        fn fetch16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
            self.0.fetch16(ctx, address)
        }
        // Default exclusive accesses go through the recorded reads and writes.
        fn probe(
            &self,
            ctx: &(),
            address: u32,
            width: AccessWidth,
            kind: BusAccessKind,
        ) -> Result<(), BusError> {
            self.1.set(true);
            self.0.probe(ctx, address, width, kind)
        }
        fn read8(&mut self, ctx: &(), address: u32) -> Result<u8, BusError> {
            self.1.set(true);
            self.0.read8(ctx, address)
        }
        fn read16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
            self.1.set(true);
            self.0.read16(ctx, address)
        }
        fn read32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
            self.1.set(true);
            self.0.read32(ctx, address)
        }
        fn read_sysreg32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
            match address {
                0xE000_ED88 => Ok(0x00F0_0000), // CP10/CP11 full access
                0xE000_EF34 => Ok(self.2.get()),
                0xE000_EF3C => Ok(0), // default FPSCR
                _ => self.0.read32(ctx, address),
            }
        }
        fn write8(&mut self, ctx: &(), address: u32, value: u8) -> Result<(), BusError> {
            self.1.set(true);
            self.0.write8(ctx, address, value)
        }
        fn write16(&mut self, ctx: &(), address: u32, value: u16) -> Result<(), BusError> {
            self.1.set(true);
            self.0.write16(ctx, address, value)
        }
        fn write32(&mut self, ctx: &(), address: u32, value: u32) -> Result<(), BusError> {
            self.1.set(true);
            self.0.write32(ctx, address, value)
        }
    }

    // Probe always succeeds. The chosen real word transfer then fails.
    struct FpNthAccessBus {
        inner: FpSweepBus,
        nth: usize,
        accesses: usize,
        probe_nth: usize,
        probes: std::cell::Cell<usize>,
    }

    impl FpNthAccessBus {
        fn new(nth: usize, code: [u16; 2]) -> Self {
            let mut inner = FpSweepBus(
                MockBus::new(BUS_BASE, BUS_SIZE),
                Default::default(),
                std::cell::Cell::new(fpccr::ASPEN),
            );
            inner.0.load(BUS_BASE, &code[0].to_le_bytes());
            inner.0.load(BUS_BASE + 2, &code[1].to_le_bytes());
            Self {
                inner,
                nth,
                accesses: 0,
                probe_nth: 0,
                probes: std::cell::Cell::new(0),
            }
        }
        fn access(&mut self, address: u32) -> Result<(), BusError> {
            self.accesses += 1;
            if self.accesses == self.nth {
                Err(BusError::AccessViolation { address })
            } else {
                Ok(())
            }
        }
    }

    impl BusAccessor<()> for FpNthAccessBus {
        fn fetch16_fast(&self, ctx: &(), address: u32) -> Option<u16> {
            self.inner.fetch16_fast(ctx, address)
        }
        fn fetch16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
            self.inner.fetch16(ctx, address)
        }
        fn probe(
            &self,
            ctx: &(),
            address: u32,
            width: AccessWidth,
            kind: BusAccessKind,
        ) -> Result<(), BusError> {
            self.probes.set(self.probes.get() + 1);
            if self.probes.get() == self.probe_nth {
                return Err(BusError::AccessViolation { address });
            }
            self.inner.probe(ctx, address, width, kind)
        }
        fn read8(&mut self, ctx: &(), address: u32) -> Result<u8, BusError> {
            self.inner.read8(ctx, address)
        }
        fn read16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
            self.inner.read16(ctx, address)
        }
        fn read32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
            self.access(address)?;
            self.inner.read32(ctx, address)
        }
        fn read_sysreg32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
            self.inner.read_sysreg32(ctx, address)
        }
        fn write8(&mut self, ctx: &(), address: u32, value: u8) -> Result<(), BusError> {
            self.inner.write8(ctx, address, value)
        }
        fn write16(&mut self, ctx: &(), address: u32, value: u16) -> Result<(), BusError> {
            self.inner.write16(ctx, address, value)
        }
        fn write32(&mut self, ctx: &(), address: u32, value: u32) -> Result<(), BusError> {
            self.access(address)?;
            self.inner.write32(ctx, address, value)
        }
    }

    #[test]
    fn fp_ready_multiword_access_fault_matches_reference() {
        for (name, code) in [
            ("vldm_single", [0xecb1, 0x0a01]),
            ("vldm", [0xecb1, 0x0a03]), // VLDMIA R1!, {S0-S2}
            ("vstm", [0xeca1, 0x0a03]), // VSTMIA R1!, {S0-S2}
        ] {
            let insn = decode::decode(code[0], Some(code[1])).unwrap();
            assert!(InsnFlags::of(&insn).fp_ready_commit(), "{name}");
            for nth in 1..=usize::from(code[1] & 0xff) {
                let mut state = CpuState {
                    reg: {
                        let mut reg = Registers {
                            ..Default::default()
                        };
                        reg.set_sp_main(BUS_BASE + 0x800);
                        reg.set_sp_process(BUS_BASE + 0x900);
                        reg.set_pc(BUS_BASE);
                        reg
                    },
                    ..Default::default()
                };
                state.r[1] = BUS_BASE + 0x100;
                state.set_control_bits(CONTROL_FPCA);
                state.s[0..3].copy_from_slice(&[11, 22, 33]);
                let mut fused = state.clone();
                let mut reference_bus = FpNthAccessBus::new(nth, code);
                let mut fused_bus = FpNthAccessBus::new(nth, code);
                for bus in [&mut reference_bus, &mut fused_bus] {
                    bus.inner.0.load(BUS_BASE + 0x100, &[0x5a; 12]);
                }
                let expected = execute_one_cached(
                    &mut state,
                    &mut reference_bus,
                    &(),
                    &mut (),
                    &mut DecodeCache::new(),
                );
                let actual = execute_one_cached_classified_result::<true, _, _>(
                    &mut fused,
                    &mut fused_bus,
                    &(),
                    &mut (),
                    &mut DecodeCache::new(),
                    &mut DirectFetch,
                    &mut true,
                );
                assert_eq!(actual.map(|_| ()), expected, "{name} N={nth}");
                assert_eq!(format!("{fused:?}"), format!("{state:?}"), "{name} N={nth}");
                assert_eq!(
                    fused_bus.inner.0.peek(BUS_BASE, BUS_SIZE),
                    reference_bus.inner.0.peek(BUS_BASE, BUS_SIZE),
                    "{name} N={nth}"
                );
            }
        }
    }

    #[test]
    fn integer_multiword_faults_leave_no_register_trace() {
        // A successful probe gives no guarantee about a later real access.
        // Exercise every word, then every probe, against the snapshot path.
        let cases = [
            ("ldm", [0xc9fc, 0], 6),
            ("ldm_rn_in_list", [0xc906, 0], 2),
            ("stm_rn_in_list", [0xc106, 0], 2),
            ("push", [0xb5f0, 0], 5),
            ("pop_pc", [0xbdf0, 0], 5),
            ("ldm_w_pc", [0xe8bd, 0x81f0], 6),
            ("stm_w_sp", [0xe92d, 0x41f0], 6),
        ];
        for (name, code, words) in cases {
            let insn = decode::decode(code[0], decode::is_32bit_prefix(code[0]).then_some(code[1]))
                .unwrap();
            let flags = InsnFlags::of(&insn);
            assert!(flags.has(InsnFlags::ROLLBACK_FREE), "{name}");
            assert!(flags.has(InsnFlags::FAST), "{name}");
            assert!(flags.has(InsnFlags::MEM), "{name}");
            assert!(!flags.has(InsnFlags::EXIT), "{name}");
            for probe_fault in [false, true] {
                for nth in 1..=words {
                    let mut original = CpuState {
                        reg: {
                            let mut reg = Registers {
                                ..Default::default()
                            };
                            reg.set_sp_main(BUS_BASE + 0x300);
                            reg.set_sp_process(BUS_BASE + 0x500);
                            reg.set_pc(BUS_BASE);
                            reg
                        },
                        ..Default::default()
                    };
                    original.r[1] = BUS_BASE + 0x100;
                    original.r[2] = 0x1234_5678;
                    original.s[0] = 0xfeed_beef;
                    original.apsr.z = true;
                    let mut reference = original.clone();
                    let mut fused = original.clone();
                    let mut reference_bus =
                        FpNthAccessBus::new(if probe_fault { 0 } else { nth }, code);
                    let mut fused_bus =
                        FpNthAccessBus::new(if probe_fault { 0 } else { nth }, code);
                    for bus in [&mut reference_bus, &mut fused_bus] {
                        bus.inner.0.load(BUS_BASE + 0x100, &[0x5a; 0x400]);
                        if probe_fault {
                            bus.probe_nth = nth;
                        }
                    }
                    let expected = execute_one_cached(
                        &mut reference,
                        &mut reference_bus,
                        &(),
                        &mut (),
                        &mut DecodeCache::new(),
                    );
                    let actual = execute_one_cached_classified_result::<true, _, _>(
                        &mut fused,
                        &mut fused_bus,
                        &(),
                        &mut (),
                        &mut DecodeCache::new(),
                        &mut DirectFetch,
                        &mut false,
                    );
                    assert_eq!(
                        actual.map(|_| ()),
                        expected,
                        "{name} probe={probe_fault} N={nth}"
                    );
                    assert_eq!(
                        format!("{fused:?}"),
                        format!("{original:?}"),
                        "{name} N={nth}"
                    );
                    assert_eq!(
                        format!("{fused:?}"),
                        format!("{reference:?}"),
                        "{name} N={nth}"
                    );
                    assert_eq!(
                        fused_bus.inner.0.peek(BUS_BASE, BUS_SIZE),
                        reference_bus.inner.0.peek(BUS_BASE, BUS_SIZE),
                        "{name} probe={probe_fault} N={nth}",
                    );
                }
            }
        }
    }

    #[test]
    fn integer_multiword_limit_and_list_edges() {
        for (name, code) in [
            ("empty_ldm", [0xc900, 0]),
            ("ldm_base_in_list", [0xc906, 0]),
            ("stm_base_in_list", [0xc106, 0]),
            ("push_stkof", [0xb510, 0]),
            ("pop_stkof", [0xbc10, 0]),
            ("ldm_w_stkof", [0xe8bd, 0x81f0]),
            ("stm_w_stkof", [0xe92d, 0x41f0]),
            ("pop_even_pc", [0xbd00, 0]),
        ] {
            let insn = decode::decode(code[0], decode::is_32bit_prefix(code[0]).then_some(code[1]))
                .unwrap();
            if matches!(name, "pop_even_pc" | "ldm_w_stkof") {
                assert!(InsnFlags::of(&insn).has(InsnFlags::MAY_WRITE_PC));
            }
            let mut state = CpuState {
                reg: {
                    let mut reg = Registers {
                        ..Default::default()
                    };
                    reg.set_sp_main(BUS_BASE + 0x300);
                    reg.set_sp_process(BUS_BASE + 0x500);
                    reg.set_pc(BUS_BASE);
                    reg
                },
                ..Default::default()
            };
            state.r[1] = BUS_BASE + 0x100;
            state.r[2] = 0x1234_5678;
            if name.ends_with("stkof") {
                state.msplim = state.sp_main()
                    + if name == "ldm_w_stkof" || name == "pop_stkof" {
                        0x20
                    } else {
                        0
                    };
            }
            let mut reference = state.clone();
            let mut fused = state.clone();
            let mut reference_bus = FpNthAccessBus::new(0, code);
            let mut fused_bus = FpNthAccessBus::new(0, code);
            for bus in [&mut reference_bus, &mut fused_bus] {
                bus.inner.0.load(BUS_BASE + 0x100, &[0x5a; 0x400]);
                bus.inner.0.load(BUS_BASE + 0x300, &[0; 4]);
            }
            let expected = execute_one_cached(
                &mut reference,
                &mut reference_bus,
                &(),
                &mut (),
                &mut DecodeCache::new(),
            );
            let actual = execute_one_cached_classified_result::<true, _, _>(
                &mut fused,
                &mut fused_bus,
                &(),
                &mut (),
                &mut DecodeCache::new(),
                &mut DirectFetch,
                &mut false,
            );
            assert_eq!(actual.map(|_| ()), expected, "{name}");
            assert_eq!(format!("{fused:?}"), format!("{reference:?}"), "{name}");
            assert_eq!(
                fused_bus.inner.0.peek(BUS_BASE, BUS_SIZE),
                reference_bus.inner.0.peek(BUS_BASE, BUS_SIZE),
                "{name}"
            );
            match name {
                "empty_ldm" => assert_eq!(reference.r[1], BUS_BASE + 0x100),
                "ldm_base_in_list" => assert_eq!(reference.r[1], 0x5a5a_5a5a),
                "stm_base_in_list" => assert_eq!(
                    reference_bus.inner.0.peek_u32(BUS_BASE + 0x100),
                    BUS_BASE + 0x100
                ),
                "push_stkof" | "pop_stkof" | "ldm_w_stkof" | "stm_w_stkof" => assert!(
                    matches!(expected, Err(CpuError::StackLimit { .. })),
                    "{name}: {expected:?}"
                ),
                "pop_even_pc" => assert_eq!(expected, Err(CpuError::InvalidState { target: 0 })),
                _ => unreachable!(),
            }
        }
    }

    fn random_word(seed: &mut u32) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed
    }

    // Each word stores hw1 above hw2. Keep a small, reproducible corpus so the
    // three executor tests do not each need to search for rare wide encodings.
    // Most rows sample distinct decoder inputs. Sparse rows such as VCMP,
    // VCVT half and acquire/release enumerate the operand forms explicitly.
    macro_rules! sweep_seeds {
        ($($kind:ident => [$($word:expr),+]),+ $(,)?) => {
            const SWEEP_KINDS: &[decode::InsnKind] = &[$(decode::InsnKind::$kind),+];
            fn seeds_for(kind: decode::InsnKind) -> &'static [u32] {
                match kind {
                    decode::InsnKind::Fp64 => unreachable!("profile-only kind in neutral sweep"),
                    $(decode::InsnKind::$kind => &[$($word),+]),+
                }
            }
        };
    }

    sweep_seeds! {
        LslImm => [0x0000_0000, 0x008b_0000, 0x0116_0000, 0x01a1_0000],
        LsrImm => [0x0825_0000, 0x08b0_0000, 0x093b_0000, 0x09c6_0000],
        AsrImm => [0x11ee_0000, 0x1279_0000, 0x1304_0000, 0x138f_0000],
        AddReg3 => [0x1872_0000, 0x18fd_0000, 0x1988_0000, 0x186f_0000],
        SubReg3 => [0x1a13_0000, 0x1a9e_0000, 0x1b29_0000, 0x1bb4_0000],
        AddImm3 => [0x1c3f_0000, 0x1cca_0000, 0x1d55_0000, 0x1de0_0000],
        SubImm3 => [0x1e6b_0000, 0x1ef6_0000, 0x1f81_0000, 0x1e68_0000],
        MovsImm8 => [0x23dc_0000, 0x2467_0000, 0x24f2_0000, 0x257d_0000],
        CmpImm8 => [0x2834_0000, 0x28bf_0000, 0x294a_0000, 0x29d5_0000],
        AddImm8 => [0x35ca_0000, 0x3655_0000, 0x36e0_0000, 0x376b_0000],
        SubImm8 => [0x3881_0000, 0x390c_0000, 0x3997_0000, 0x3a22_0000],
        AndReg => [0x401b_0000, 0x4018_0000, 0x4015_0000, 0x4012_0000],
        EorReg => [0x407f_0000, 0x407c_0000, 0x4079_0000, 0x4076_0000],
        LslReg => [0x40a6_0000, 0x40a3_0000, 0x40a0_0000, 0x409d_0000],
        LsrReg => [0x40fe_0000, 0x40fb_0000, 0x40f8_0000, 0x40f5_0000],
        AsrReg => [0x4131_0000, 0x412e_0000, 0x412b_0000, 0x4128_0000],
        AdcReg => [0x417d_0000, 0x417a_0000, 0x4177_0000, 0x4174_0000],
        SbcReg => [0x41bc_0000, 0x41b9_0000, 0x41b6_0000, 0x41b3_0000],
        RorReg => [0x41ff_0000, 0x41fc_0000, 0x41f9_0000, 0x41f6_0000],
        TstReg => [0x423e_0000, 0x423b_0000, 0x4238_0000, 0x4235_0000],
        RsbImm => [0x4247_0000, 0x4244_0000, 0x4241_0000, 0x427e_0000],
        CmpReg => [0x42bd_0000, 0x42ba_0000, 0x42b7_0000, 0x42b4_0000],
        CmnReg => [0x42d2_0000, 0x42cf_0000, 0x42cc_0000, 0x42c9_0000],
        OrrReg => [0x433f_0000, 0x433c_0000, 0x4339_0000, 0x4336_0000],
        MulReg => [0x435d_0000, 0x435a_0000, 0x4357_0000, 0x4354_0000],
        BicReg => [0x43be_0000, 0x43bb_0000, 0x43b8_0000, 0x43b5_0000],
        MvnReg => [0x43e8_0000, 0x43e5_0000, 0x43e2_0000, 0x43df_0000],
        AddRegHigh => [0x4473_0000, 0x44fe_0000, 0x4470_0000, 0x44fb_0000],
        CmpRegHigh => [0x4589_0000, 0x4586_0000, 0x4583_0000, 0x4580_0000],
        MovRegHigh => [0x4614_0000, 0x469f_0000, 0x4611_0000, 0x469c_0000],
        Sxth => [0xb233_0000, 0xb230_0000, 0xb22d_0000, 0xb22a_0000],
        Sxtb => [0xb27f_0000, 0xb27c_0000, 0xb279_0000, 0xb276_0000],
        Uxth => [0xb2be_0000, 0xb2bb_0000, 0xb2b8_0000, 0xb2b5_0000],
        Uxtb => [0xb2c1_0000, 0xb2fe_0000, 0xb2fb_0000, 0xb2f8_0000],
        Rev => [0xba3d_0000, 0xba3a_0000, 0xba37_0000, 0xba34_0000],
        Rev16 => [0xba5b_0000, 0xba58_0000, 0xba55_0000, 0xba52_0000],
        Revsh => [0xbae6_0000, 0xbae3_0000, 0xbae0_0000, 0xbadd_0000],
        StrReg => [0x5068_0000, 0x50f3_0000, 0x517e_0000, 0x5065_0000],
        StrhReg => [0x5209_0000, 0x5294_0000, 0x531f_0000, 0x53aa_0000],
        StrbReg => [0x5435_0000, 0x54c0_0000, 0x554b_0000, 0x55d6_0000],
        LdrsbReg => [0x5661_0000, 0x56ec_0000, 0x5777_0000, 0x565e_0000],
        LdrReg => [0x59a6_0000, 0x5802_0000, 0x588d_0000, 0x5918_0000],
        LdrhReg => [0x5a31_0000, 0x5abc_0000, 0x5b47_0000, 0x5bd2_0000],
        LdrbReg => [0x5c5d_0000, 0x5ce8_0000, 0x5d73_0000, 0x5dfe_0000],
        LdrshReg => [0x5e89_0000, 0x5f14_0000, 0x5f9f_0000, 0x5e86_0000],
        StrImm => [0x602a_0000, 0x60b5_0000, 0x6140_0000, 0x61cb_0000],
        LdrImm => [0x6b94_0000, 0x6c1f_0000, 0x6caa_0000, 0x6d35_0000],
        StrbImm => [0x7077_0000, 0x7102_0000, 0x718d_0000, 0x7218_0000],
        LdrbImm => [0x7cf7_0000, 0x7d82_0000, 0x7e0d_0000, 0x7e98_0000],
        StrhImm => [0x8039_0000, 0x80c4_0000, 0x814f_0000, 0x81da_0000],
        LdrhImm => [0x8ee5_0000, 0x8f70_0000, 0x8ffb_0000, 0x885e_0000],
        StrSpImm => [0x9086_0000, 0x9111_0000, 0x919c_0000, 0x9227_0000],
        LdrSpImm => [0x9820_0000, 0x98ab_0000, 0x9936_0000, 0x99c1_0000],
        LdrLiteral => [0x4843_0000, 0x48ce_0000, 0x4959_0000, 0x49e4_0000],
        Adr => [0xa0d3_0000, 0xa15e_0000, 0xa1e9_0000, 0xa274_0000],
        AddSpImm => [0xa86d_0000, 0xa8f8_0000, 0xa983_0000, 0xaa0e_0000],
        AddSpSp => [0xb007_0000, 0xb004_0000, 0xb001_0000, 0xb07d_0000],
        SubSpSp => [0xb092_0000, 0xb08f_0000, 0xb08c_0000, 0xb089_0000],
        Ldm => [0xc87c_0000, 0xc907_0000, 0xc992_0000, 0xca1d_0000],
        Stm => [0xc4af_0000, 0xc53a_0000, 0xc5c5_0000, 0xc650_0000],
        Push => [0xb462_0000, 0xb4ed_0000, 0xb578_0000, 0xb45f_0000],
        Pop => [0xbc87_0000, 0xbd12_0000, 0xbd9d_0000, 0xbc84_0000],
        BranchCond => [0xd69d_0000, 0xd728_0000, 0xd7b3_0000, 0xd83e_0000],
        BranchUncond => [0xe063_0000, 0xe0ee_0000, 0xe179_0000, 0xe204_0000],
        Bx => [0x4728_0000, 0x4720_0000, 0x4718_0000, 0x4710_0000],
        Blx => [0x47b8_0000, 0x47b0_0000, 0x47a8_0000, 0x47a0_0000],
        Bxns => [0x470c_0000],
        Blxns => [0x478c_0000],
        Sg => [0xe97f_e97f],
        Bl => [0xf6c5_df43, 0xf166_d3c5, 0xf70b_f1f0, 0xf059_d3ae],
        BranchCondWide => [0xf5b4_8a05, 0xf06b_86b0, 0xf35a_ac89, 0xf739_a454],
        BranchUncondWide => [0xf6b6_bfa5, 0xf388_9cb2, 0xf6d7_b6b7, 0xf733_93a9],
        Cbz => [0xb34c_0000, 0xb3d7_0000, 0xb11d_0000, 0xb1a8_0000],
        Cbnz => [0xb945_0000, 0xb9d0_0000, 0xbb71_0000, 0xbbfc_0000],
        Svc => [0xdf4d_0000, 0xdfd8_0000, 0xdf4a_0000, 0xdfd5_0000],
        Bkpt => [0xbe28_0000, 0xbeb3_0000, 0xbe25_0000, 0xbeb0_0000],
        Nop => [0xbfc0_0000, 0xbf90_0000, 0xbf60_0000, 0xbfd0_0000],
        Yield => [0xbf10_0000],
        Wfe => [0xbf20_0000],
        Wfi => [0xbf30_0000],
        Sev => [0xbf40_0000],
        It => [0xbf3e_0000, 0xbfc9_0000, 0xbf3b_0000, 0xbfc6_0000],
        Cpsie => [0xb66a_0000, 0xb661_0000, 0xb66b_0000, 0xb662_0000],
        Cpsid => [0xb679_0000, 0xb673_0000, 0xb67a_0000, 0xb671_0000],
        Mrs => [0xf3ee_8db7, 0xf3e0_8416, 0xf3e4_8e0d, 0xf3e5_84ba],
        Msr => [0xf380_8856, 0xf380_886f, 0xf38e_88bc, 0xf389_88d6],
        Dmb => [0xf3bf_8f5f, 0xf3bf_8f5e, 0xf3bf_8f5b, 0xf3bf_8f5a],
        Dsb => [0xf3bf_8f41, 0xf3bf_8f42, 0xf3bf_8f43, 0xf3bf_8f44],
        Isb => [0xf3bf_8f6f, 0xf3bf_8f6e, 0xf3bf_8f6b, 0xf3bf_8f6a],
        MovwImm16 => [0xf241_2121, 0xf649_59ce, 0xf24a_4c84, 0xf24a_2ca4],
        MovtImm16 => [0xf2c8_4fae, 0xf6c0_1862, 0xf6c5_3074, 0xf6c5_0a79],
        AddwImm => [0xf208_6a1d, 0xf202_68ad, 0xf204_5563, 0xf60d_7eed],
        SubwImm => [0xf2a6_08ca, 0xf2a4_4899, 0xf6ab_4ef7, 0xf2ae_41bc],
        DataProcImm => [0xf54d_4a86, 0xf5c9_0aa5, 0xf55e_5c7f, 0xf028_7021],
        DataProcReg => [0xebcc_031d, 0xebad_5fd0, 0xea5d_696e, 0xea90_17d6],
        Clz => [0xfab0_f38b, 0xfabf_fd81, 0xfaba_f78e, 0xfab3_f889],
        Rbit => [0xfa91_f0a1, 0xfa92_f1a2, 0xfa93_f2a3, 0xfa94_f3a4],
        Sdiv => [0xfb91_f0f0, 0xfb92_f1f1, 0xfb93_f2f2, 0xfb94_f3f3],
        Udiv => [0xfbb2_f7f1, 0xfbbf_f1f4, 0xfbb2_f4fe, 0xfbb8_fff3],
        Bfi => [0xf369_1e7b, 0xf760_0445, 0xf367_1092, 0xf766_4358],
        Bfc => [0xf36f_21f3, 0xf76f_1209, 0xf36f_4c7b, 0xf36f_6d5b],
        Ubfx => [0xf3cd_430a, 0xf3c8_06a5, 0xf3c2_181d, 0xf3cf_3804],
        Sbfx => [0xf344_191c, 0xf34e_4c46, 0xf749_2b85, 0xf741_488c],
        LoadStoreImm => [0xf81a_8b2e, 0xf897_6f75, 0xf8d1_330a, 0xf9be_0f39],
        LoadStoreReg => [0xf853_c03b, 0xf936_2013, 0xf82a_c01d, 0xf849_c01a],
        LoadStoreLiteral => [0xf99f_a0d0, 0xf8bf_ee56, 0xf91f_962c, 0xf83f_ea83],
        PreloadHint => [0xf991_fd2e, 0xf81b_fb2a, 0xf81a_fdc7, 0xf816_fdbb],
        ShiftRegW => [0xfa7c_f605, 0xfa48_f805, 0xfa3c_f602, 0xfa35_f604],
        ExtendW => [0xfa06_f8b9, 0xfa0a_fc84, 0xfa42_fba6, 0xfa10_f985],
        ReverseW => [0xfa91_f081, 0xfa92_f192, 0xfa93_f2b3, 0xfa94_f384],
        MulW => [0xfb0c_e015, 0xfb09_8a0a, 0xfb06_6801, 0xfb0b_5507],
        LongMul => [0xfbe5_746e, 0xfb85_2c02, 0xfb8b_8006, 0xfbce_8c08],
        LdmW => [0xe8bd_1713, 0xe8bc_8a64, 0xe899_9559, 0xe919_1a0d],
        StmW => [0xe90a_5aa5, 0xe926_0dac, 0xe90d_1b66, 0xe885_5550],
        LoadStoreDual => [0xe9e3_cc73, 0xe9db_3e33, 0xe947_1be5, 0xe97e_39ac],
        LdrdLiteral => [0xe95f_27f9, 0xe9df_0a0d, 0xe95f_6c87, 0xe95f_2475],
        LoadExclusive => [0xe8d1_0fcf, 0xe8d2_1fdf, 0xe8d3_2fef, 0xe8d4_3fcf],
        StoreExclusive => [0xe8c1_0fc6, 0xe8c2_1fd6, 0xe8c3_2fe6, 0xe8c4_3fc6],
        LoadAcquire => [0xe8d1_0f8f, 0xe8d2_1f9f, 0xe8d3_2faf, 0xe8d4_3f8f],
        StoreRelease => [0xe8c1_0f8f, 0xe8c2_1f9f, 0xe8c3_2faf, 0xe8c4_3f8f],
        Clrex => [0xf3bf_8f2f],
        TableBranch => [0xe8d1_f000, 0xe8d2_f011, 0xe8d3_f002, 0xe8d4_f013],
        Tt => [0xe841_f100, 0xe842_f240, 0xe843_f380, 0xe844_f4c0],
        HintW => [0xf3af_8001, 0xf3af_8002, 0xf3af_8003, 0xf3af_8004],
        Ssat => [0xf303_55ca, 0xf30a_474b, 0xf30b_4541, 0xf305_7e56],
        Usat => [0xf383_3340, 0xf382_3e98, 0xf381_2344, 0xf3a2_5591],
        Dsp => [0xfb52_5a11, 0xfbca_3ec2, 0xeac7_31c6, 0xfb79_950c],
        CoprocStub => [0xfc61_6ea3, 0xef14_c159, 0xec3a_0cc2, 0xfddc_80e5],
        Mcr => [0xee2e_6d1c, 0xfe25_4cbe, 0xfe66_dc94, 0xfec7_61bd],
        Mrc => [0xeefc_38b1, 0xee39_85f3, 0xfe7d_acbf, 0xfedc_4951],
        Mcrr => [0xfc4e_04f9, 0xec40_3035, 0xfc48_a008, 0xfc43_fcf8],
        Mrrc => [0xec5f_5ccc, 0xfc57_8f23, 0xfc5d_9643, 0xfc54_97f9],
        Cdp => [0xee5a_f38a, 0xeee2_a7cc, 0xeea1_a9a1, 0xee74_a5a6],
        VmovSingleReg => [0xee19_aa57, 0xee0c_da1e, 0xee06_8ada, 0xee15_5a9c],
        Vldr => [0xed14_5ab7, 0xed18_6a04, 0xed53_6a09, 0xed11_7a57],
        Vstr => [0xed44_4a1b, 0xed8c_0a7b, 0xed87_7a44, 0xed04_6a90],
        VaddF32 => [0xee3a_aaa0, 0xee71_3a84, 0xee36_9a24, 0xee33_8a25],
        VsubF32 => [0xee7b_7ae6, 0xee74_fae2, 0xee71_2ac5, 0xee74_aae3],
        VmulF32 => [0xee61_6a0d, 0xee63_8aa6, 0xee2a_8a08, 0xee69_2aab],
        VdivF32 => [0xee88_ba82, 0xeecb_3a86, 0xeecc_8a2d, 0xee82_da29],
        VmovImmF32 => [0xeebb_6a05, 0xeebb_8a09, 0xeef0_0a06, 0xeef9_6a01],
        Vmrs => [0xeef1_fa10, 0xeef1_0a10, 0xeef1_1a10, 0xeef1_2a10, 0xeef1_3a10],
        Vmsr => [0xeee1_1a10, 0xeee1_2a10, 0xeee1_3a10, 0xeee1_4a10],
        VcmpF32 => [0xeeb4_0a61, 0xeeb4_1ae1, 0xeeb5_2a40, 0xeeb5_3ac0],
        VcvtF32ToInt => [0xeebd_1ae9, 0xeebd_3ac7, 0xeefc_4ac1, 0xeefc_0ae0],
        VcvtIntToF32 => [0xeeb8_bacd, 0xeeb8_0a65, 0xeef8_3a40, 0xeeb8_7a6f],
        VmovRegF32 => [0xeeb0_0a40, 0xeeb0_1a41, 0xeeb0_2a42, 0xeeb0_3a43],
        VabsF32 => [0xeeb0_1ae0, 0xeeb0_2ae1, 0xeeb0_3ae2, 0xeeb0_4ae3],
        VnegF32 => [0xeeb1_1a60, 0xeeb1_2a61, 0xeeb1_3a62, 0xeeb1_4a63],
        VsqrtF32 => [0xeeb1_0ac0, 0xeeb1_1ac1, 0xeeb1_2ac2, 0xeeb1_3ac3],
        VmlaF32 => [0xee06_3a26, 0xee02_4a23, 0xee4f_7a83, 0xee01_ea2b],
        VmlsF32 => [0xee44_aae0, 0xee03_5ae1, 0xee02_2ae9, 0xee08_eae4],
        VnmulF32 => [0xee64_5aca, 0xee23_2ac3, 0xee6d_aaef, 0xee6a_9ae9],
        VnmlaF32 => [0xee50_7aec, 0xee14_fa66, 0xee14_7a42, 0xee5a_7ac8],
        VnmlsF32 => [0xee14_ba8c, 0xee14_2a25, 0xee10_0a01, 0xee5a_2a2f],
        VfmaF32 => [0xeee3_6a24, 0xeea0_ea2c, 0xeeac_0a08, 0xeeec_5a07],
        VfmsF32 => [0xeea0_7a6a, 0xeeef_1acb, 0xeee0_cae1, 0xeee8_eae0],
        VfnmaF32 => [0xee95_4a64, 0xee96_4ae2, 0xeed8_6ac6, 0xee99_5aed],
        VfnmsF32 => [0xeed3_5a85, 0xee91_fa05, 0xeede_ea04, 0xee96_ea8f],
        Vldr64 => [0xed1b_ab65, 0xed9a_fbba, 0xed15_9be7, 0xed18_4b47],
        Vstr64 => [0xed82_fb45, 0xed0d_9b20, 0xed8e_1b36, 0xed8a_dbfa],
        Vlazy => [0xec20_0a00, 0xec3d_0a00],
        Vldm => [0xecb0_7a01, 0xed76_4a0b, 0xecfe_7a0f, 0xed7d_4a17, 0xecb2_5b0f],
        Vstm => [0xecab_5b08, 0xec86_2a06, 0xec8b_5b13, 0xed26_0b05],
        Vmov2 => [0xec52_6a14, 0xec5b_ca13, 0xec46_ca30, 0xec51_cb1c],
        VcvtFixed => [0xeebf_1ac4, 0xeefa_3aca, 0xeebe_3a61, 0xeefa_da67],
        VcvtF32ToIntRm => [0xeefd_6a46, 0xeebc_2a42, 0xfebc_1acc, 0xfefc_ca63],
        VrintF32 => [0xeef6_7a4a, 0xfefa_9a6e, 0xfefa_8a6b, 0xfebb_9a42],
        VcvtHalf => [0xeeb2_1a41, 0xeeb2_2ac2, 0xeeb3_3a43, 0xeeb3_4ac4],
        VselF32 => [0xfe3d_7a81, 0xfe1c_aa0f, 0xfe32_da22, 0xfe20_ea0a],
        VmaxnmF32 => [0xfec8_9a24, 0xfecd_6a02, 0xfe8c_4a0a, 0xfe8c_5aa8],
        VminnmF32 => [0xfec3_2ae3, 0xfe84_aa49, 0xfec4_fa6f, 0xfecd_5ae0],
        Undefined => [0xb603_0000, 0xb68e_0000, 0xb719_0000, 0xb7a4_0000],
    }

    fn encoding_sweep() -> impl Iterator<Item = (u16, u16)> {
        let mut seed = 0x6a09_e667;
        let mut multiword_seed = 0xa54f_f53a;
        (0..185_536)
            .map(move |sample| {
                let word = random_word(&mut seed);
                let hw1 = if sample < 65_536 {
                    sample as u16
                } else {
                    0xe800 + ((word >> 16) % 0x1800) as u16
                };
                (
                    hw1,
                    if decode::is_32bit_prefix(hw1) {
                        word as u16
                    } else {
                        0
                    },
                )
            })
            .chain(SWEEP_KINDS.iter().flat_map(|&kind| {
                seeds_for(kind)
                    .iter()
                    .map(|&word| ((word >> 16) as u16, word as u16))
            }))
            .chain((0..2048).map(move |sample| {
                let word = random_word(&mut multiword_seed);
                let list = word as u8;
                let rn = ((word >> 8) & 7) as u16;
                match sample % 13 {
                    0 => (0xc800 | (rn << 8) | u16::from(list), 0),
                    1 => (0xc000 | (rn << 8) | u16::from(list), 0),
                    2 => (0xb400 | ((word >> 9) as u16 & 0x100) | u16::from(list), 0),
                    3 => (0xbc00 | ((word >> 9) as u16 & 0x100) | u16::from(list), 0),
                    4 => (0xe8bd, ((word as u16) & 0x0fff) | 0x8003),
                    5 => (0xe92d, ((word as u16) & 0x0fff) | 0x4003),
                    6 => (0xe8bd, ((word as u16) & 0x0fff) | 0x0003),
                    7 => (0xe890 | rn, ((word as u16) & 0x0fff) | 0x0003),
                    8 => (0xe8b0 | rn, ((word as u16) & 0x0fff) | 0x0003),
                    9 => (0xe910 | rn, ((word as u16) & 0x0fff) | 0x0003),
                    10 => (0xe930 | rn, ((word as u16) & 0x0fff) | 0x0003),
                    11 => (0xe880 | rn, ((word as u16) & 0x0fff) | 0x0003),
                    _ => (0xe8a0 | rn, ((word as u16) & 0x0fff) | 0x0003),
                }
            }))
    }

    #[test]
    fn encoding_sweep_covers_every_decoded_kind() {
        use std::collections::BTreeSet;
        let kind = |hw1, hw2| {
            decode::decode(hw1, decode::is_32bit_prefix(hw1).then_some(hw2))
                .ok()
                .map(|insn| insn.kind())
        };
        let covered: BTreeSet<_> = encoding_sweep().filter_map(|(a, b)| kind(a, b)).collect();
        let mut sampled = BTreeSet::new();
        for hw1 in 0..=u16::MAX {
            if decode::is_32bit_prefix(hw1) {
                for hw2 in (0..=u16::MAX).step_by(509) {
                    sampled.extend(kind(hw1, hw2));
                }
            } else {
                sampled.extend(kind(hw1, 0));
            }
        }
        assert!(
            sampled.is_subset(&covered),
            "missing {:?}",
            sampled.difference(&covered)
        );
        for &expected in SWEEP_KINDS {
            assert!(covered.contains(&expected), "{expected:?}");
            for &word in seeds_for(expected) {
                assert_eq!(
                    kind((word >> 16) as u16, word as u16),
                    Some(expected),
                    "{word:08x}"
                );
            }
        }
    }

    #[test]
    fn fused_executor_matches_reference_on_encoding_sweep() {
        let mut reference_cache = DecodeCache::new();
        let mut fused_cache = DecodeCache::new();
        let mut seed = 0xbb67_ae85;
        let mut it_covered = [false; 2];
        let mut ready_vfp_it_covered = [false; 2];
        let mut ready_vfp_it_last_covered = false;
        let mut ready_commit_covered = [0usize; 2];
        // Random IT placement can skip every seed of a rare FAST_VFP kind.
        let vfp_seeds = SWEEP_KINDS
            .iter()
            .flat_map(|&kind| seeds_for(kind))
            .filter_map(|&word| {
                let pair = ((word >> 16) as u16, word as u16);
                let insn = decode::decode(pair.0, Some(pair.1)).unwrap();
                InsnFlags::of(&insn)
                    .has(InsnFlags::FAST_VFP)
                    .then_some(pair)
            });
        let cases = encoding_sweep()
            .map(|pair| (pair, None))
            .chain(vfp_seeds.flat_map(|pair| [(pair, Some(0)), (pair, Some(0x08))]));
        for (sample, ((hw1, hw2), forced_it)) in cases.enumerate() {
            let mut state = CpuState {
                reg: {
                    let mut reg = Registers {
                        ..Default::default()
                    };
                    reg.set_sp_main(BUS_BASE + 0x400 + (random_word(&mut seed) & 0x3fc));
                    reg.set_sp_process(BUS_BASE + 0x800 + (random_word(&mut seed) & 0x3fc));
                    reg.set_lr(random_word(&mut seed));
                    reg.set_pc(BUS_BASE);
                    reg
                },
                ..Default::default()
            };
            for r in &mut state.r[..13] {
                let word = random_word(&mut seed);
                *r = if word & 1 == 0 {
                    BUS_BASE + (word & 0xffc)
                } else {
                    word
                };
            }
            for s in &mut state.s {
                *s = random_word(&mut seed);
            }
            let flags = random_word(&mut seed);
            state.apsr.n = flags & 1 != 0;
            state.apsr.z = flags & 2 != 0;
            state.apsr.c = flags & 4 != 0;
            state.apsr.v = flags & 8 != 0;
            if let Some(it) = forced_it {
                state.it_state = it;
                state.apsr.z = true;
                state.fpscr = 0x9000_0000 | softfp::DZC;
                state.r[..13].fill(BUS_BASE + 0x800);
                state.set_lr(BUS_BASE + 0x800);
            } else if sample % 4 == 0 {
                state.it_state = [0x08, 0x18, 0x04][sample / 4 % 3];
            }
            if matches!(decode::decode(hw1, None), Ok(DecodedInsn::It { .. })) {
                it_covered[usize::from(in_it_block(&state))] = true;
            }
            let decoded_flags = decode::decode(hw1, decode::is_32bit_prefix(hw1).then_some(hw2))
                .ok()
                .map(|insn| InsnFlags::of(&insn));
            let is_vfp = decoded_flags.is_some_and(|flags| flags.has(InsnFlags::VFP));
            let multiword = decode::decode(hw1, decode::is_32bit_prefix(hw1).then_some(hw2))
                .ok()
                .is_some_and(|insn| {
                    matches!(
                        insn,
                        DecodedInsn::Ldm { .. }
                            | DecodedInsn::Stm { .. }
                            | DecodedInsn::Push { .. }
                            | DecodedInsn::Pop { .. }
                            | DecodedInsn::LdmW { .. }
                            | DecodedInsn::StmW { .. }
                    )
                });
            if multiword {
                let base = match sample % 5 {
                    0 => BUS_BASE + 0x100,
                    1 => BUS_BASE + 0xffc, // crosses the mock SRAM end
                    2 => BUS_BASE + 0x101, // UNALIGNED before any probe
                    3 => 0x3000_0000,      // unmapped
                    _ => BUS_BASE + 0x200,
                };
                for reg in &mut state.r[..8] {
                    *reg = base;
                }
                state.set_sp_main(BUS_BASE + 0x800 + if sample % 7 == 0 { 2 } else { 0 });
                state.set_sp_process(BUS_BASE + 0x900);
                state.msplim = if sample % 7 == 0 {
                    state.sp_main() - 4
                } else {
                    state.sp_main() - 0x100
                };
                state.psplim = if sample % 11 == 0 {
                    state.sp_process() - 4
                } else {
                    state.sp_process() - 0x100
                };
                if sample % 2 == 0 {
                    state.set_control_bits(2); // use PSP in Thread mode
                }
                if sample % 13 == 0 {
                    state.faultmask = true; // negative execution priority
                }
            }
            for ready_case in 0..3 {
                let mut state = state.clone();
                let mut fused = state.clone();
                let mut unfused = state.clone();
                let fpccr = if ready_case == 2 { 0 } else { fpccr::ASPEN };
                if ready_case == 1 {
                    state.set_control_bits(CONTROL_FPCA);
                    fused.set_control_bits(CONTROL_FPCA);
                    unfused.set_control_bits(CONTROL_FPCA);
                }
                let mut bus = FpSweepBus(
                    MockBus::new(BUS_BASE, BUS_SIZE),
                    Default::default(),
                    std::cell::Cell::new(fpccr),
                );
                bus.0.load(BUS_BASE, &hw1.to_le_bytes());
                bus.0.load(BUS_BASE + 2, &hw2.to_le_bytes());
                let mut fused_bus = FpSweepBus(
                    MockBus::new(BUS_BASE, BUS_SIZE),
                    Default::default(),
                    std::cell::Cell::new(fpccr),
                );
                fused_bus.0.load(BUS_BASE, bus.0.peek(BUS_BASE, BUS_SIZE));
                let mut unfused_bus = FpSweepBus(
                    MockBus::new(BUS_BASE, BUS_SIZE),
                    Default::default(),
                    std::cell::Cell::new(fpccr),
                );
                unfused_bus.0.load(BUS_BASE, bus.0.peek(BUS_BASE, BUS_SIZE));
                let mut fetch = TestFetch;
                let mut unfused_cache = fused_cache.clone();
                let mut fused_ready = ready_case != 0;
                let mut unfused_ready = fused_ready;
                if ready_case != 0 && decoded_flags.is_some_and(|flags| flags.fp_ready_commit()) {
                    ready_commit_covered[usize::from(in_it_block(&state))] += 1;
                }
                if ready_case != 0 && is_vfp && in_it_block(&state) {
                    let cond = (state.it_state >> 4) & 0xf;
                    ready_vfp_it_covered[usize::from(eval_condition(cond, &state.apsr))] = true;
                    ready_vfp_it_last_covered |= state.it_state & 0xf == 0x8;
                }
                let reference =
                    execute_one_cached(&mut state, &mut bus, &(), &mut (), &mut reference_cache);
                let result = execute_one_cached_classified_result::<true, _, _>(
                    &mut fused,
                    &mut fused_bus,
                    &(),
                    &mut (),
                    &mut fused_cache,
                    &mut fetch,
                    &mut fused_ready,
                );
                let unfused_result = execute_one_cached_classified_result::<false, _, _>(
                    &mut unfused,
                    &mut unfused_bus,
                    &(),
                    &mut (),
                    &mut unfused_cache,
                    &mut fetch,
                    &mut unfused_ready,
                );
                let result_debug = format!("{result:?}");
                assert_eq!(
                    result.map(|_| ()),
                    reference,
                    "{hw1:04x} {hw2:04x} ready={ready_case}"
                );
                assert_eq!(
                    format!("{fused:?}"),
                    format!("{state:?}"),
                    "{hw1:04x} {hw2:04x} ready={ready_case}"
                );
                assert_eq!(
                    fused_bus.0.peek(BUS_BASE, BUS_SIZE),
                    bus.0.peek(BUS_BASE, BUS_SIZE),
                    "{hw1:04x} {hw2:04x} ready={ready_case}"
                );
                assert_eq!(
                    format!("{unfused_result:?}"),
                    result_debug,
                    "{hw1:04x} {hw2:04x} ready={ready_case}"
                );
                assert_eq!(
                    format!("{unfused:?}"),
                    format!("{fused:?}"),
                    "{hw1:04x} {hw2:04x} ready={ready_case}"
                );
                assert_eq!(
                    unfused_bus.0.peek(BUS_BASE, BUS_SIZE),
                    fused_bus.0.peek(BUS_BASE, BUS_SIZE),
                    "{hw1:04x} {hw2:04x} ready={ready_case}"
                );
                assert_eq!(
                    unfused_ready, fused_ready,
                    "{hw1:04x} {hw2:04x} ready={ready_case}"
                );
            }
        }
        assert_eq!(it_covered, [true, true]);
        assert_eq!(ready_vfp_it_covered, [true, true]);
        assert!(ready_vfp_it_last_covered);
        assert!(ready_commit_covered.into_iter().all(|count| count > 0));
    }

    #[test]
    fn fused_fp_ready_only_after_retired_vfp() {
        for (encoding, it_state, expect_ready) in [
            ([0xee00u16, 0x0a10], 0, true),  // VMOV S0,R0
            ([0xee00, 0x0a10], 0x08, false), // skipped EQ
            ([0xee00, 0x0a10], 0x18, true),  // executed NE (Z clear)
            // VADD.F32 S0,S0,S1 is rollback-free, so inside IT it takes
            // execute_fast_in_it even before fp_ready: that path must run the
            // full gate (ExecuteFPCheck opens the context) and record fp_ready.
            ([0xee30, 0x0a20], 0, true),
            ([0xee30, 0x0a20], 0x18, true),  // executed NE
            ([0xee30, 0x0a20], 0x08, false), // skipped EQ
            ([0xed91, 0x0a00], 0, false),    // VLDR S0,[R1], invalid address
            ([0x3401, 0], 0, false),         // ADDS R4,#1
        ] {
            let mut state = CpuState {
                reg: {
                    let mut reg = Registers {
                        ..Default::default()
                    };
                    reg.set_pc(BUS_BASE);
                    reg
                },
                ..Default::default()
            };
            state.it_state = it_state;
            state.r[1] = 0x3000_0000;
            let mut bus = FpSweepBus(
                MockBus::new(BUS_BASE, BUS_SIZE),
                Default::default(),
                std::cell::Cell::new(fpccr::ASPEN),
            );
            bus.0.load(BUS_BASE, &encoding[0].to_le_bytes());
            bus.0.load(BUS_BASE + 2, &encoding[1].to_le_bytes());
            let mut fetch = TestFetch;
            let mut fp_ready = false;
            let _ = execute_one_cached_classified_result::<true, _, _>(
                &mut state,
                &mut bus,
                &(),
                &mut (),
                &mut DecodeCache::new(),
                &mut fetch,
                &mut fp_ready,
            );
            assert_eq!(fp_ready, expect_ready, "{encoding:04x?} it={it_state:#x}");
            // FPCCR.ASPEN is set and CONTROL.FPCA starts clear, so a VMOV /
            // VADD that ran the ExecuteFPCheck gate opens the context;
            // skipping the gate (fp_ready assumed) would leave FPCA clear.
            if encoding[0] & 0xff00 == 0xee00 {
                assert_eq!(
                    state.control() & CONTROL_FPCA != 0,
                    expect_ready,
                    "{encoding:04x?} it={it_state:#x}"
                );
            }
            if it_state != 0 {
                assert_eq!(state.it_state, 0, "IT block not advanced");
            }
        }
    }

    #[test]
    fn quiet_bus_access_and_pc_fallthrough_on_encoding_sweep() {
        use super::super::decode_cache::{InstructionClass, instruction_class};
        let mut seed = 0x1319_8a2e;
        let mut cache = DecodeCache::new();
        let mut bus = FpSweepBus(
            MockBus::new(BUS_BASE, BUS_SIZE),
            Default::default(),
            std::cell::Cell::new(fpccr::ASPEN),
        );
        for (hw1, hw2) in encoding_sweep() {
            let Ok(insn) = decode::decode(hw1, decode::is_32bit_prefix(hw1).then_some(hw2)) else {
                continue;
            };
            let quiet = instruction_class(&insn) == InstructionClass::Quiet;
            let may_write_pc = InsnFlags::of(&insn).has(InsnFlags::MAY_WRITE_PC);
            if !quiet && may_write_pc {
                continue;
            }
            for trial in 0..4 {
                bus.0.load(BUS_BASE, &hw1.to_le_bytes());
                bus.0.load(BUS_BASE + 2, &hw2.to_le_bytes());
                bus.1.set(false);
                let mut state = CpuState {
                    reg: {
                        let mut reg = Registers {
                            ..Default::default()
                        };
                        reg.set_pc(BUS_BASE);
                        reg
                    },
                    ..Default::default()
                };
                for reg in &mut state.r[..13] {
                    let word = random_word(&mut seed);
                    *reg = if trial % 2 == 0 {
                        BUS_BASE + (word & 0xffc)
                    } else {
                        word
                    };
                }
                state.set_lr(random_word(&mut seed));
                state.set_sp_main(BUS_BASE + (random_word(&mut seed) & 0xffc));
                state.set_sp_process(BUS_BASE + (random_word(&mut seed) & 0xffc));
                state.apsr.update_nz(random_word(&mut seed));
                state.apsr.c = random_word(&mut seed) & 1 != 0;
                state.apsr.v = random_word(&mut seed) & 1 != 0;
                if trial == 3 {
                    state.it_state = 0x08;
                }
                let result = execute_one_cached_classified_result::<true, _, _>(
                    &mut state,
                    &mut bus,
                    &(),
                    &mut (),
                    &mut cache,
                    &mut TestFetch,
                    &mut false,
                );
                if quiet {
                    assert!(!bus.1.get(), "{hw1:04x} {hw2:04x} {insn:?}");
                }
                if !may_write_pc {
                    let expected = if result.is_ok() {
                        BUS_BASE + insn.width()
                    } else {
                        BUS_BASE
                    };
                    assert_eq!(state.pc(), expected, "{hw1:04x} {hw2:04x} {insn:?}");
                }
            }
        }
    }

    #[test]
    fn decode_cache_entry_width_and_fast_flag() {
        use super::super::decode_cache::{InsnFlags, InstructionClass, instruction_class};
        assert_eq!(std::mem::size_of::<InsnFlags>(), 1);
        assert_eq!(std::mem::size_of::<Entry>(), 24);
        assert_eq!(std::mem::align_of::<Entry>(), 4);
        let mut cache = DecodeCache::new();
        for (hw1, hw2) in encoding_sweep() {
            let word = u32::from(hw1) | (u32::from(hw2) << 16);
            if let Ok(entry) = fused::resolve_word_for_test(&mut cache, BUS_BASE, word) {
                let flags = entry.flags;
                if matches!(entry.insn, DecodedInsn::It { .. }) {
                    assert!(flags.has(InsnFlags::IT) && flags.has(InsnFlags::FAST));
                }
                assert_eq!(u32::from(entry.width), entry.insn.width());
                if flags.fp_ready_commit() {
                    assert!(flags.has(InsnFlags::VFP));
                    assert!(!flags.has(InsnFlags::EXIT));
                }
                assert_eq!(
                    flags.has(InsnFlags::FAST),
                    flags.has(InsnFlags::ROLLBACK_FREE)
                        && !flags.has(InsnFlags::VFP)
                        && !matches!(entry.insn, DecodedInsn::Undefined { .. })
                        && instruction_class(&entry.insn) != InstructionClass::Exit,
                    "{hw1:04x} {hw2:04x}"
                );
                assert_eq!(
                    flags.has(InsnFlags::FAST_VFP),
                    (flags.has(InsnFlags::ROLLBACK_FREE)
                        || super::super::decode_cache::fp_ready_commit(&entry.insn))
                        && flags.has(InsnFlags::VFP)
                        && !flags.has(InsnFlags::IT)
                        && !matches!(entry.insn, DecodedInsn::Undefined { .. })
                        && instruction_class(&entry.insn) != InstructionClass::Exit,
                    "{hw1:04x} {hw2:04x}"
                );
            }
        }
    }

    #[test]
    fn every_vfp_encoding_has_mem_class() {
        use super::super::decode_cache::{InstructionClass, instruction_class};
        let mut checked = 0;
        for (hw1, hw2) in encoding_sweep() {
            if let Ok(insn) = decode::decode(hw1, decode::is_32bit_prefix(hw1).then_some(hw2))
                && is_vfp_insn(&insn)
            {
                assert!(
                    instruction_class(&insn) == InstructionClass::Mem,
                    "{hw1:04x} {hw2:04x}"
                );
                checked += 1;
            }
        }
        assert!(checked > 0);
    }

    #[test]
    fn rollback_free_decoded_encodings_preserve_stack_banks() {
        // All Thumb-16 encodings and a deterministic spread of Thumb-32
        // encodings, with changing register contents and both SP banks.
        let mut bus = FpSweepBus(
            MockBus::new(BUS_BASE, BUS_SIZE),
            Default::default(),
            std::cell::Cell::new(fpccr::ASPEN),
        );
        let mut cache = DecodeCache::new();
        let mut seed = 0x6a09_e667u32;
        let mut checked = 0;
        let mut vfp_ok = 0;
        for sample in 0..185_536u32 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let (hw1, hw2) = if sample < 65_536 {
                (sample as u16, None)
            } else {
                (0xe800 + ((seed >> 16) % 0x1800) as u16, Some(seed as u16))
            };
            let hw2 = if decode::is_32bit_prefix(hw1) {
                hw2
            } else {
                None
            };
            let Some(insn) = decode::decode(hw1, hw2).ok() else {
                continue;
            };
            let class_flags = super::super::decode_cache::InsnFlags::of(&insn);
            if !class_flags.has(InsnFlags::ROLLBACK_FREE) && !class_flags.fp_ready_commit() {
                continue;
            }
            let mut state = CpuState {
                reg: {
                    let mut reg = Registers {
                        ..Default::default()
                    };
                    reg.set_sp_main(0x2000_0800);
                    reg.set_sp_process(0x2000_0900);
                    reg.set_pc(BUS_BASE);
                    reg
                },
                ..Default::default()
            };
            for r in &mut state.r[..13] {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *r = seed;
            }
            for s in &mut state.s {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *s = seed;
            }
            if class_flags.fp_ready_commit() {
                state.set_control_bits(CONTROL_FPCA);
            }
            let before_state = state.clone();
            let before = state.reg.clone();
            let before_fp = (state.s, state.fpscr);
            let before_monitor = state.local_monitor;
            bus.0.load(BUS_BASE, &hw1.to_le_bytes());
            if let Some(hw2) = hw2 {
                bus.0.load(BUS_BASE + 2, &hw2.to_le_bytes());
            }
            let result = execute_one_cached_classified_result::<true, _, _>(
                &mut state,
                &mut bus,
                &(),
                &mut (),
                &mut cache,
                &mut DirectFetch,
                &mut class_flags.fp_ready_commit(),
            );
            match result {
                Ok(_) => {
                    if !super::super::decode_cache::sp_checked_in_body(&insn) {
                        assert_eq!(state.sp_main(), before.sp_main(), "{insn:?}");
                        assert_eq!(state.sp_process(), before.sp_process(), "{insn:?}");
                    }
                    if super::super::decode_cache::InsnFlags::of(&insn)
                        .has(super::super::decode_cache::InsnFlags::VFP)
                    {
                        vfp_ok += 1;
                    }
                }
                Err(_) => {
                    assert_eq!(state.reg, before, "{insn:?}");
                    assert_eq!((state.s, state.fpscr), before_fp, "{insn:?}");
                    assert_eq!(state.local_monitor, before_monitor, "{insn:?}");
                    assert_eq!(
                        format!("{state:?}"),
                        format!("{before_state:?}"),
                        "{insn:?}"
                    );
                }
            }
            checked += 1;
        }
        assert!(
            checked > 1_000,
            "only {checked} rollback-free encodings sampled"
        );
        assert!(vfp_ok > 100, "only {vfp_ok} VFP samples executed");
    }

    #[test]
    fn rollback_free_fast_path_vfp_gate_and_it_advance() {
        // VMOV.F32 S0,S1 is a rollback-free VFP instruction. Run the classified
        // executor directly so both the CP10 gate and ITAdvance are checked.
        let insn = decode::decode(0xeeb0, Some(0x0a60)).unwrap();
        assert!(
            super::super::decode_cache::InsnFlags::of(&insn)
                .has(super::super::decode_cache::InsnFlags::ROLLBACK_FREE)
        );

        let mut denied = MockBus::new(BUS_BASE, BUS_SIZE);
        denied.load(BUS_BASE, &[0xb0, 0xee, 0x60, 0x0a]);
        let mut state = CpuState {
            reg: {
                let mut reg = Registers {
                    ..Default::default()
                };
                reg.set_pc(BUS_BASE);
                reg
            },
            ..Default::default()
        };
        fn compare<B: BusAccessor<()>>(
            state: &mut CpuState,
            bus: &mut B,
        ) -> Result<InsnFlags, CpuError> {
            let mut reference = state.clone();
            let expected =
                execute_one_cached(&mut reference, bus, &(), &mut (), &mut DecodeCache::new());
            let result = execute_one_cached_classified_result::<true, _, _>(
                state,
                bus,
                &(),
                &mut (),
                &mut DecodeCache::new(),
                &mut DirectFetch,
                &mut false,
            );
            assert_eq!(result.as_ref().map(|_| ()), expected.as_ref().map(|_| ()));
            assert_eq!(format!("{state:?}"), format!("{reference:?}"));
            result
        }
        assert_eq!(
            compare(&mut state, &mut denied).unwrap_err(),
            CpuError::NoCoprocessor
        );
        assert_eq!(state.pc(), BUS_BASE);

        let mut allowed = FpSweepBus(
            MockBus::new(BUS_BASE, BUS_SIZE),
            Default::default(),
            std::cell::Cell::new(fpccr::ASPEN),
        );
        allowed.0.load(BUS_BASE, &[0xb0, 0xee, 0x60, 0x0a]);
        let mut outside_it = state.clone();
        outside_it.s[1] = 0x3f80_0000;
        assert!(
            compare(&mut outside_it, &mut allowed)
                .unwrap()
                .has(InsnFlags::FAST_VFP)
        );
        assert_eq!(outside_it.s[0], outside_it.s[1]);
        assert_eq!(outside_it.pc(), BUS_BASE + 4);
        state.it_state = 0x08; // final instruction of IT EQ
        state.apsr.z = true;
        state.s[1] = 0x3f80_0000;
        execute_one_cached_classified_result::<true, _, _>(
            &mut state,
            &mut allowed,
            &(),
            &mut (),
            &mut DecodeCache::new(),
            &mut DirectFetch,
            &mut false,
        )
        .unwrap();
        assert_eq!(state.s[0], 0x3f80_0000);
        assert_eq!(state.control() & CONTROL_FPCA, CONTROL_FPCA);
        assert_eq!(state.pc(), BUS_BASE + 4);
        assert_eq!(state.it_state, 0);
    }

    fn setup(instruction: u16) -> (CpuState, MockBus) {
        let state = CpuState {
            reg: {
                let mut reg = super::super::state::Registers {
                    ..Default::default()
                };
                reg.set_sp_main(0x2004_0000);
                reg.set_pc(BUS_BASE);
                reg
            },
            ..Default::default()
        };
        let mut bus = MockBus::new(BUS_BASE, BUS_SIZE);
        bus.load(state.pc(), &instruction.to_le_bytes());
        (state, bus)
    }

    // --- Unaligned single load/store (M33 LSU split emulation) ---
    //
    // Real M33 performs unaligned LDR/LDRH/LDRSH/STR/STRH to normal
    // memory (CCR.UNALIGN_TRP=0). MockBus is aligned-only, so these all
    // exercise the byte-split path in read*/write*_any.

    #[test]
    fn execute_ldr_reg_unaligned_word() {
        // LDR R0, [R1, R2] with R1+R2 = BUS_BASE+0x101 (unaligned).
        let (mut state, mut bus) = setup(0x5888);
        state.r[1] = BUS_BASE + 0x100;
        state.r[2] = 1;
        bus.load(BUS_BASE + 0x101, &[0x11, 0x22, 0x33, 0x44]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x4433_2211);
    }

    #[test]
    fn execute_str_reg_unaligned_word() {
        // STR R0, [R1, R2] at BUS_BASE+0x101 (unaligned).
        let (mut state, mut bus) = setup(0x5088);
        state.r[0] = 0xA1B2_C3D4;
        state.r[1] = BUS_BASE + 0x100;
        state.r[2] = 1;
        execute_one(&mut state, &mut bus, &()).unwrap();
        let addr = BUS_BASE + 0x101;
        assert_eq!(bus.peek_u8(addr), 0xD4);
        assert_eq!(bus.peek_u8(addr + 1), 0xC3);
        assert_eq!(bus.peek_u8(addr + 2), 0xB2);
        assert_eq!(bus.peek_u8(addr + 3), 0xA1);
    }

    #[test]
    fn execute_ldrh_reg_unaligned_halfword() {
        // LDRH R0, [R1, R2] at odd address.
        let (mut state, mut bus) = setup(0x5A88);
        state.r[1] = BUS_BASE + 0x100;
        state.r[2] = 1;
        bus.load(BUS_BASE + 0x101, &[0xCD, 0xAB]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x0000_ABCD);
    }

    #[test]
    fn execute_ldrsh_reg_unaligned_sign_extends() {
        // LDRSH R0, [R1, R2] at odd address; halfword 0x8034 sign-extends.
        let (mut state, mut bus) = setup(0x5E88);
        state.r[1] = BUS_BASE + 0x100;
        state.r[2] = 1;
        bus.load(BUS_BASE + 0x101, &[0x34, 0x80]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0xFFFF_8034);
    }

    #[test]
    fn execute_ldr_w_t3_unaligned_word() {
        // Thumb-32 LDR.W R0, [R1, #1] (T3 imm12=1) at an unaligned
        // effective address — covers the execute_load_store_at path.
        let (mut state, mut bus) = setup(0xF8D1);
        bus.load(state.pc() + 2, &0x0001u16.to_le_bytes());
        state.r[1] = BUS_BASE + 0x100;
        bus.load(BUS_BASE + 0x101, &[0xEF, 0xBE, 0xAD, 0xDE]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0xDEAD_BEEF);
        assert_eq!(state.pc(), BUS_BASE + 4);
    }

    #[test]
    fn execute_movs_r0_42() {
        let (mut state, mut bus) = setup(0x202A);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 42);
        assert_eq!(state.pc(), BUS_BASE + 2);
        assert!(!state.apsr.z);
        assert!(!state.apsr.n);
    }

    #[test]
    fn execute_movs_r3_0_sets_z() {
        let (mut state, mut bus) = setup(0x2300);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0);
        assert!(state.apsr.z);
        assert!(!state.apsr.n);
    }

    #[test]
    fn execute_movs_preserves_c_v() {
        let (mut state, mut bus) = setup(0x202A);
        state.apsr.c = true;
        state.apsr.v = true;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.c);
        assert!(state.apsr.v);
    }

    #[test]
    fn execute_adds_overflow() {
        let (mut state, mut bus) = setup(0x1C48); // ADDS R0, R1, #1
        state.r[1] = 0x7FFF_FFFF;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x8000_0000);
        assert!(state.apsr.n);
        assert!(state.apsr.v);
        assert!(!state.apsr.c);
    }

    #[test]
    fn execute_subs_underflow() {
        let (mut state, mut bus) = setup(0x1E48); // SUBS R0, R1, #1
        state.r[1] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0xFFFF_FFFF);
        assert!(state.apsr.n);
        assert!(!state.apsr.c);
    }

    #[test]
    fn execute_cmp_equal() {
        let (mut state, mut bus) = setup(0x2800); // CMP R0, #0
        state.r[0] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.z);
        assert!(state.apsr.c);
    }

    // --- IT block tests ---
    //
    // These are Rust unit tests rather than TOML fixtures because IT blocks
    // span multiple instructions and the fixture format is single-instruction.

    fn setup_stream(instructions: &[u16]) -> (CpuState, MockBus) {
        let state = CpuState {
            reg: {
                let mut reg = super::super::state::Registers {
                    ..Default::default()
                };
                reg.set_sp_main(0x2004_0000);
                reg.set_pc(BUS_BASE);
                reg
            },
            ..Default::default()
        };
        let mut bus = MockBus::new(BUS_BASE, BUS_SIZE);
        for (i, hw) in instructions.iter().enumerate() {
            bus.load(BUS_BASE + (i as u32) * 2, &hw.to_le_bytes());
        }
        (state, bus)
    }

    fn state_with_it(it: u8) -> CpuState {
        CpuState {
            reg: super::super::state::Registers {
                it_state: it,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn it_advances_itstate_correctly() {
        // IT EQ: mask = 0b1000, firstcond = 0b0000
        // ITSTATE after: 0000_1000
        // After one ITAdvance (low 3 bits = 000): ITSTATE cleared to 0
        let mut state = state_with_it(0b0000_1000);
        it_advance(&mut state);
        assert_eq!(state.it_state, 0);

        // ITE EQ: mask = 0b1100
        // ITSTATE after IT: 0000_1100
        // First ITAdvance (low 3 bits = 100): shift <4:0> left by 1
        //   0_1100 -> 1_1000 → ITSTATE = 0001_1000 (NE for second insn)
        // Second ITAdvance (low 3 bits = 000): clear
        state.it_state = 0b0000_1100;
        it_advance(&mut state);
        assert_eq!(state.it_state, 0b0001_1000);
        it_advance(&mut state);
        assert_eq!(state.it_state, 0);
    }

    // For in-IT-block tests we use MOV Rd, Rm (high register form, encoding
    // 0x46xx) which never updates flags, so the condition check for
    // subsequent instructions in the block sees a stable APSR. (16-bit
    // ADDS/MOVS/... encodings do not set flags inside an IT block either —
    // `setflags = !InITBlock()`; see tests/it_block_flags.rs.)

    #[test]
    fn it_eq_taken() {
        // IT EQ; MOV R0, R1  — with Z=1 the MOV runs
        // MOV R0, R1 = 0x4608 (special data, op=10, D=0, Rm=0001, Rd_lo=000)
        let (mut state, mut bus) = setup_stream(&[
            0xBF08, // IT EQ
            0x4608, // MOV R0, R1
        ]);
        state.r[1] = 42;
        state.apsr.z = true;

        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.it_state, 0b0000_1000);
        assert_eq!(state.pc(), BUS_BASE + 2);

        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 42);
        assert_eq!(state.pc(), BUS_BASE + 4);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn it_eq_not_taken() {
        let (mut state, mut bus) = setup_stream(&[
            0xBF08, // IT EQ
            0x4608, // MOV R0, R1
        ]);
        state.r[0] = 0xDEAD;
        state.r[1] = 42;
        state.apsr.z = false;

        execute_one(&mut state, &mut bus, &()).unwrap(); // IT
        execute_one(&mut state, &mut bus, &()).unwrap(); // skipped MOV

        assert_eq!(state.r[0], 0xDEAD);
        assert_eq!(state.pc(), BUS_BASE + 4);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn ite_eq_runs_then_branch() {
        // ITE EQ; MOV R0, R1; MOV R0, R2
        // With Z=1: first (EQ) executes → R0=R1; second (NE) skipped
        let (mut state, mut bus) = setup_stream(&[
            0xBF0C, // ITE EQ
            0x4608, // MOV R0, R1  (conditional: EQ)
            0x4610, // MOV R0, R2  (conditional: NE)
        ]);
        state.r[1] = 11;
        state.r[2] = 22;
        state.apsr.z = true;

        execute_one(&mut state, &mut bus, &()).unwrap();
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 11);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 11); // second MOV skipped
        assert_eq!(state.pc(), BUS_BASE + 6);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn ite_eq_runs_else_branch() {
        // ITE EQ; MOV R0, R1; MOV R0, R2
        // With Z=0: first (EQ) skipped; second (NE) executes → R0=R2
        let (mut state, mut bus) = setup_stream(&[
            0xBF0C, // ITE EQ
            0x4608, // MOV R0, R1
            0x4610, // MOV R0, R2
        ]);
        state.r[0] = 0xABCD;
        state.r[1] = 11;
        state.r[2] = 22;
        state.apsr.z = false;

        execute_one(&mut state, &mut bus, &()).unwrap();
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0xABCD);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 22);
        assert_eq!(state.pc(), BUS_BASE + 6);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn ittt_ne_three_instructions() {
        // ITTT NE: 3 instructions all conditional on NE
        // mask=1110, firstcond=0001 → 0xBF1E
        let (mut state, mut bus) = setup_stream(&[
            0xBF1E, // ITTT NE
            0x4608, // MOV R0, R1
            0x4611, // MOV R1, R2
            0x461A, // MOV R2, R3
        ]);
        state.r[1] = 0x11;
        state.r[2] = 0x22;
        state.r[3] = 0x33;
        state.apsr.z = false; // NE true

        for _ in 0..4 {
            execute_one(&mut state, &mut bus, &()).unwrap();
        }

        assert_eq!(state.r[0], 0x11);
        assert_eq!(state.r[1], 0x22);
        assert_eq!(state.r[2], 0x33);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn ittt_ne_all_skipped() {
        let (mut state, mut bus) = setup_stream(&[
            0xBF1E, // ITTT NE
            0x4608, 0x4611, 0x461A,
        ]);
        state.r[0] = 0xA;
        state.r[1] = 0xB;
        state.r[2] = 0xC;
        state.r[3] = 0xD;
        state.apsr.z = true; // NE false → all skipped

        for _ in 0..4 {
            execute_one(&mut state, &mut bus, &()).unwrap();
        }

        assert_eq!(state.r[0], 0xA);
        assert_eq!(state.r[1], 0xB);
        assert_eq!(state.r[2], 0xC);
        assert_eq!(state.pc(), BUS_BASE + 8);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn it_eq_with_32bit_instruction_taken() {
        // IT EQ ; ADDW R0, R1, #0x10
        // ADDW R0, R1, #0x10 = 0xF201, 0x0010 (plain imm, op5=00000, Rn=1)
        // With Z=1, the ADDW should execute; PC should advance by 4 past the 32-bit insn.
        let (mut state, mut bus) = setup_stream(&[
            0xBF08, // IT EQ
            0xF201, // ADDW R0, R1, #0x10 (hw1)
            0x0010, // (hw2)
        ]);
        state.r[1] = 0x100;
        state.apsr.z = true;

        execute_one(&mut state, &mut bus, &()).unwrap(); // IT
        assert_eq!(state.pc(), BUS_BASE + 2);
        execute_one(&mut state, &mut bus, &()).unwrap(); // ADDW (taken)
        assert_eq!(state.r[0], 0x110);
        assert_eq!(state.pc(), BUS_BASE + 6); // +4 for 32-bit insn
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn it_eq_with_32bit_instruction_skipped() {
        // IT EQ ; ADDW R0, R1, #0x10
        // With Z=0, the ADDW should be skipped; PC still advances by 4.
        let (mut state, mut bus) = setup_stream(&[
            0xBF08, // IT EQ
            0xF201, 0x0010, // ADDW R0, R1, #0x10
        ]);
        state.r[0] = 0xDEAD;
        state.r[1] = 0x100;
        state.apsr.z = false;

        execute_one(&mut state, &mut bus, &()).unwrap(); // IT
        execute_one(&mut state, &mut bus, &()).unwrap(); // ADDW (skipped)
        assert_eq!(state.r[0], 0xDEAD); // unchanged
        assert_eq!(state.pc(), BUS_BASE + 6); // +4 for skipped 32-bit insn
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn movs_outside_it_block_works_normally() {
        // Regression: ensure flag-setting MOVS still works when ITSTATE is clear
        let (mut state, mut bus) = setup(0x2001); // MOVS R0, #1
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 1);
        assert!(!state.apsr.z);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn sdiv_int_min_divided_by_neg_one_does_not_panic() {
        // Critical edge case: i32::MIN / -1 would panic with plain `/`.
        // SDIV must use wrapping_div and return INT_MIN (matches ARMv8-M).
        // SDIV R0, R1, R2 = 0xFB91 0xF0F2
        let (mut state, mut bus) = setup_stream(&[0xFB91, 0xF0F2]);
        state.r[1] = 0x8000_0000; // INT_MIN
        state.r[2] = 0xFFFF_FFFF; // -1
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x8000_0000);
    }

    #[test]
    fn sdiv_by_zero_does_not_panic() {
        // Plain Rust integer division by zero panics; the executor must
        // check m == 0 explicitly and return 0 (CCR.DIV_0_TRP = 0 default).
        let (mut state, mut bus) = setup_stream(&[0xFB91, 0xF0F2]);
        state.r[1] = 42;
        state.r[2] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0);
    }

    #[test]
    fn udiv_by_zero_does_not_panic() {
        let (mut state, mut bus) = setup_stream(&[0xFBB1, 0xF0F2]);
        state.r[1] = 0xDEAD_BEEF;
        state.r[2] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0);
    }

    // ----- Residual coprocessor stub (LDC/STC space) ----------------------
    //
    // MCR/MRC/MCRR/MRRC/CDP on the non-FP coprocessors are no longer the
    // stub: they decode losslessly and run behind the CPACR gate (tests in
    // the SoC coprocessor interface). LDC/STC stays a silent, ungated stub.

    #[test]
    fn coproc_stc_executes_as_nop() {
        // STC p4, c0, [r1, #16] — must not touch memory or registers
        // (coproc=0100, non-FPU so it stays a stub).
        let (mut state, mut bus) = setup_stream(&[0xED81, 0x0404]);
        state.r[1] = BUS_BASE + 0x200;
        let r1_before = state.r[1];
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[1], r1_before, "STC must not writeback to Rn");
        assert_eq!(state.pc(), BUS_BASE + 4);
    }

    // ----- BASEPRI / FAULTMASK MRS / MSR / CPS (ARMv8-M B5.2) -------------

    #[test]
    fn cpsid_f_sets_faultmask() {
        // CPSID f at 0xB671.
        let (mut state, mut bus) = setup(0xB671);
        assert!(!state.faultmask);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.faultmask);
        assert_eq!(state.pc(), BUS_BASE + 2);
    }

    #[test]
    fn bxns_and_blxns_use_legacy_branch_semantics_without_security() {
        for (opcode, link) in [(0x470c, false), (0x478c, true)] {
            let (mut state, mut bus) = setup(opcode);
            state.r[1] = BUS_BASE + 0x41;
            execute_one(&mut state, &mut bus, &()).unwrap();
            assert_eq!(state.pc(), BUS_BASE + 0x40);
            if link {
                assert_eq!(state.lr(), BUS_BASE + 3);
            }
            let (mut state, mut bus) = setup(opcode);
            state.r[1] = BUS_BASE + 0x40;
            assert!(matches!(
                execute_one(&mut state, &mut bus, &()),
                Err(CpuError::InvalidState { .. })
            ));
        }
    }

    #[test]
    fn cpsie_f_clears_faultmask() {
        let (mut state, mut bus) = setup(0xB661);
        state.faultmask = true;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(!state.faultmask);
    }

    #[test]
    fn cpsid_if_sets_both_primask_and_faultmask() {
        let (mut state, mut bus) = setup(0xB673);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.primask);
        assert!(state.faultmask);
    }

    #[test]
    fn cpsie_if_clears_both_primask_and_faultmask() {
        let (mut state, mut bus) = setup(0xB663);
        state.primask = true;
        state.faultmask = true;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(!state.primask);
        assert!(!state.faultmask);
    }

    #[test]
    fn msr_basepri_writes_upper_nibble_only() {
        // MSR BASEPRI, R0  (sysm=17): encoding F380 8811
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8811]);
        state.r[0] = 0x4F; // lower nibble must be discarded
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(
            state.basepri, 0x40,
            "BASEPRI low nibble must be RES0 on RP2350"
        );
    }

    #[test]
    fn msr_control_writes_fpca_from_source() {
        // MSR CONTROL, R0 (sysm=20): encoding F380 8814. Per ARMv8-M, FPCA
        // (bit2) IS writable from Rn<2> (software manages the FP context):
        // Rn<2>=1 sets it, Rn<2>=0 clears it. The old code clobbered FPCA
        // unconditionally (always-clear), which was wrong in both directions.
        // Source bit2=1 → FPCA set.
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8814]);
        state.set_control(0x00);
        state.r[0] = 0x05; // nPRIV + FPCA
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.control() & 0x04, 0x04, "FPCA set from Rn<2>=1");
        assert_eq!(state.control() & 0x01, 0x01, "nPRIV written");
        // Source bit2=0 → FPCA cleared (firmware clearing the FP context).
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8814]);
        state.set_control(0x04); // FPCA active
        state.r[0] = 0x01; // nPRIV, FPCA bit clear
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.control() & 0x04, 0x00, "FPCA cleared from Rn<2>=0");
    }

    // DDI0403E B5.2.2 / B5.2.3 / B5.2.1: unprivileged Thread mode reads the
    // stack pointers and mask registers as zero and cannot write them, CPS
    // is ignored, while APSR and CONTROL stay accessible. Zephyr's
    // arm_interrupt suite relies on irq_lock() being a no-op in user mode.
    fn unprivileged(stream: &[u16]) -> (CpuState, MockBus) {
        let (mut state, bus) = setup_stream(stream);
        state.set_control(0x01);
        (state, bus)
    }

    #[test]
    fn unprivileged_msr_to_masks_and_stack_pointers_is_ignored() {
        for (sysm, check) in [
            (0x08u16, 0usize),
            (0x09, 1),
            (0x10, 2),
            (0x11, 3),
            (0x12, 3),
            (0x13, 4),
        ] {
            let (mut state, mut bus) = unprivileged(&[0xF380, 0x8800 | sysm]);
            state.r[0] = 0x2000_0100 | 0x41;
            let before = (
                state.sp_main(),
                state.sp_process(),
                state.primask,
                state.basepri,
                state.faultmask,
            );
            execute_one(&mut state, &mut bus, &()).unwrap();
            let after = (
                state.sp_main(),
                state.sp_process(),
                state.primask,
                state.basepri,
                state.faultmask,
            );
            assert_eq!(before, after, "sysm {sysm:#x} (field {check}) changed");
        }
    }

    #[test]
    fn unprivileged_msr_control_cannot_regain_privilege() {
        let (mut state, mut bus) = unprivileged(&[0xF380, 0x8814]);
        state.r[0] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.control() & 1, 1);
    }

    #[test]
    fn unprivileged_msr_apsr_still_writes_flags() {
        let (mut state, mut bus) = unprivileged(&[0xF380, 0x8800]);
        state.r[0] = 0xF000_0000;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.apsr.n && state.apsr.z && state.apsr.c && state.apsr.v);
    }

    #[test]
    fn unprivileged_mrs_reads_masks_and_stack_pointers_as_zero() {
        for sysm in [0x08u16, 0x09, 0x10, 0x11, 0x12, 0x13] {
            let (mut state, mut bus) = unprivileged(&[0xF3EF, 0x8000 | sysm]);
            state.set_sp_main(0x2000_1000);
            state.primask = true;
            state.basepri = 0x40;
            state.faultmask = true;
            state.r[0] = 0xdead_beef;
            execute_one(&mut state, &mut bus, &()).unwrap();
            assert_eq!(state.r[0], 0, "sysm {sysm:#x}");
        }
    }

    #[test]
    fn unprivileged_mrs_control_is_readable() {
        let (mut state, mut bus) = unprivileged(&[0xF3EF, 0x8014]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0] & 1, 1);
    }

    #[test]
    fn unprivileged_cps_is_ignored() {
        for (halfword, primask, faultmask) in [
            (0xB672u16, false, false),
            (0xB671, false, false),
            (0xB673, false, false),
            (0xB662, true, true),
            (0xB661, true, true),
            (0xB663, true, true),
        ] {
            let (mut state, mut bus) = unprivileged(&[halfword]);
            state.primask = primask;
            state.faultmask = faultmask;
            execute_one(&mut state, &mut bus, &()).unwrap();
            assert_eq!(
                (state.primask, state.faultmask),
                (primask, faultmask),
                "{halfword:#06x}"
            );
        }
    }

    #[test]
    fn privileged_thread_mrs_and_cps_still_work() {
        let (mut state, mut bus) = setup_stream(&[0xF3EF, 0x8011, 0xB672]);
        state.basepri = 0x40;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x40);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.primask);
    }

    #[test]
    fn mrs_basepri_reads_back_raw_value() {
        // MRS R0, BASEPRI  (sysm=17): encoding F3EF 8011
        let (mut state, mut bus) = setup_stream(&[0xF3EF, 0x8011]);
        state.basepri = 0x60;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], 0x60);
    }

    #[test]
    fn msr_basepri_max_only_strengthens() {
        // MSR BASEPRI_MAX, R0  (sysm=18): encoding F380 8812
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8812]);
        // Start from BASEPRI=0x40 (level 4). BASEPRI_MAX with 0x60 (level
        // 6) is *less* restrictive → must be ignored.
        state.basepri = 0x40;
        state.r[0] = 0x60;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.basepri, 0x40, "BASEPRI_MAX must not relax BASEPRI");
    }

    #[test]
    fn msr_basepri_max_strengthens_when_lower_value() {
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8812]);
        state.basepri = 0x40;
        state.r[0] = 0x20; // more restrictive (level 2 < level 4)
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.basepri, 0x20);
    }

    #[test]
    fn msr_basepri_max_writes_when_basepri_zero() {
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8812]);
        // BASEPRI=0 means "no boost"; any non-zero MAX strengthens it.
        state.basepri = 0;
        state.r[0] = 0x70;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.basepri, 0x70);
    }

    #[test]
    fn msr_basepri_max_zero_is_noop() {
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8812]);
        state.basepri = 0x40;
        state.r[0] = 0;
        execute_one(&mut state, &mut bus, &()).unwrap();
        // Writing 0 to BASEPRI_MAX never relaxes (would be a relaxation).
        assert_eq!(state.basepri, 0x40);
    }

    #[test]
    fn msr_faultmask_writes_bit0() {
        // MSR FAULTMASK, R0 (sysm=19): encoding F380 8813
        let (mut state, mut bus) = setup_stream(&[0xF380, 0x8813]);
        state.r[0] = 0x1;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert!(state.faultmask);
    }

    #[test]
    fn mrs_faultmask_reads_back_bit0() {
        // MRS R1, FAULTMASK: F3EF 8113
        let (mut state, mut bus) = setup_stream(&[0xF3EF, 0x8113]);
        state.faultmask = true;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[1], 1);
    }
}
