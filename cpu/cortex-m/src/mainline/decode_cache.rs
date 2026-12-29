//! Profile-typed decode memo for the Mainline executor.
//!
//! [`decode_for`] is a pure function of the fetched halfwords, so the
//! cache memoises *that function* instead of mapping an address to an
//! instruction: an entry is tagged with the raw encoding it decoded
//! (`hw1`, and `hw2` for a 32-bit instruction) and is used only when the
//! halfwords just fetched are identical. Every instruction still fetches live bytes.
//! The fused loop can read within a per-core executable memory window,
//! with the checked bus handling misses and fetch faults.
//!
//! Consequences of this keying:
//!
//! - **No invalidation.** A write to code memory by any path (CPU store,
//!   DMA, exception stacking, lazy FP save, debugger / RTT host writes,
//!   ELF reload, snapshot restore) changes the fetched halfwords, which
//!   then miss the stale tag. There is no hook to forget.
//! - **Shareable.** The cached value does not depend on the core, its
//!   state or the address, so both cores can use one cache.
//! - **Exactness by construction.** Every entry satisfies
//!   `entry.insn == decode_for::<P>(hw1, hw2)` for the halfwords its tag holds (the
//!   initial entries included), and its flags are a pure function of that
//!   instruction. A hit returns what `decode_for::<P>` would
//!   return, for any input. Encodings that fail to decode are never
//!   inserted. The only bus-visible change is the fetch fast path of
//!   `SystemBus::fetch16`, which returns what `read16` would.
//!
//! The index is the instruction address (`(pc >> 1) & MASK`), which
//! keeps a loop's instructions in distinct slots; the address only picks
//! the slot and is not part of the tag.

use super::decode::{self, DecodeError, DecodedInsn};
use super::profile::MainlineProfile;
use super::{FpExtension, MainlineArch};
use std::marker::PhantomData;

/// Execution decode is profile-specific so cache entries and their metadata
/// can only describe instructions admitted by that profile.
pub fn decode_for<P: MainlineProfile>(
    hw1: u16,
    hw2: Option<u16>,
) -> Result<DecodedInsn, DecodeError> {
    // Without an FPU, even CP10/11 operations outside the shared FP
    // decoder's subset fault on coprocessor access (NOCP). The Secure
    // VLSTM/VLLDM row is unallocated on Armv7-M (DDI 0403E A6.4).
    if P::FPU == FpExtension::None
        && hw1 & 0xec00 == 0xec00
        && hw2.is_some_and(|hw| hw & 0x0e00 == 0x0a00 && !(hw1 & 0xffe0 == 0xec20 && hw == 0x0a00))
    {
        return Ok(DecodedInsn::CoprocStub {
            rt: None,
            rt2: None,
        });
    }
    if P::FPU.has_double()
        && let Some(insn) = hw2.and_then(|hw| super::fp64::decode(hw1, hw))
    {
        return Ok(insn);
    }
    let insn = decode::decode(hw1, hw2)?;
    if (!P::SECURE && matches!(insn, DecodedInsn::Vlazy { .. }))
        || (P::ARCH.is_v7()
            && ((hw1 == 0xe97f && hw2 == Some(0xe97f))
                || (hw2.is_none() && (hw1 & 0xff00) == 0x4700 && hw1 & 7 != 0)))
        || ((P::ARCH.is_v7() || P::FPU == FpExtension::FPv4Sp) && rejected_by_profile::<P>(&insn))
    {
        Ok(DecodedInsn::Undefined { halfword: hw1 })
    } else {
        Ok(insn)
    }
}

fn rejected_by_profile<P: MainlineProfile>(insn: &DecodedInsn) -> bool {
    if P::ARCH == MainlineArch::V7M
        && matches!(
            insn,
            DecodedInsn::Dsp(_)
                | DecodedInsn::LongMul {
                    op: decode::LongMulOp::Umaal,
                    ..
                }
                | DecodedInsn::ExtendW { rn: Some(_), .. }
        )
    {
        return true;
    }
    if P::ARCH.is_v7()
        && (matches!(
            insn,
            DecodedInsn::LoadAcquire { .. }
                | DecodedInsn::StoreRelease { .. }
                | DecodedInsn::LoadExclusive { acquire: true, .. }
                | DecodedInsn::StoreExclusive { release: true, .. }
                | DecodedInsn::Tt { .. }
                | DecodedInsn::Mrs {
                    sysm: 0x80..=0xff,
                    ..
                }
                | DecodedInsn::Msr {
                    sysm: 0x80..=0xff,
                    ..
                }
        ))
    {
        return true;
    }
    P::FPU == FpExtension::FPv4Sp
        && matches!(
            insn,
            DecodedInsn::VselF32 { .. }
                | DecodedInsn::VmaxnmF32 { .. }
                | DecodedInsn::VminnmF32 { .. }
                | DecodedInsn::VrintF32 { .. }
                | DecodedInsn::VcvtF32ToIntRm {
                    rmode: decode::FpRounding::TiesAway
                        | decode::FpRounding::TiesEven
                        | decode::FpRounding::PlusInf
                        | decode::FpRounding::MinusInf,
                    ..
                }
        )
}

// These narrow encodings can only write low registers or condition flags.
macro_rules! low_register_alu_or_transfer {
    () => {
        DecodedInsn::LslImm { .. }
        | DecodedInsn::LsrImm { .. }
        | DecodedInsn::AsrImm { .. }
        | DecodedInsn::AddReg3 { .. }
        | DecodedInsn::SubReg3 { .. }
        | DecodedInsn::AddImm3 { .. }
        | DecodedInsn::SubImm3 { .. }
        | DecodedInsn::MovsImm8 { .. }
        | DecodedInsn::CmpImm8 { .. }
        | DecodedInsn::AddImm8 { .. }
        | DecodedInsn::SubImm8 { .. }
        | DecodedInsn::AndReg { .. }
        | DecodedInsn::EorReg { .. }
        | DecodedInsn::LslReg { .. }
        | DecodedInsn::LsrReg { .. }
        | DecodedInsn::AsrReg { .. }
        | DecodedInsn::AdcReg { .. }
        | DecodedInsn::SbcReg { .. }
        | DecodedInsn::RorReg { .. }
        | DecodedInsn::TstReg { .. }
        | DecodedInsn::RsbImm { .. }
        | DecodedInsn::CmpReg { .. }
        | DecodedInsn::CmnReg { .. }
        | DecodedInsn::OrrReg { .. }
        | DecodedInsn::MulReg { .. }
        | DecodedInsn::BicReg { .. }
        | DecodedInsn::MvnReg { .. }
        | DecodedInsn::CmpRegHigh { .. }
        | DecodedInsn::Sxth { .. }
        | DecodedInsn::Sxtb { .. }
        | DecodedInsn::Uxth { .. }
        | DecodedInsn::Uxtb { .. }
        | DecodedInsn::Rev { .. }
        | DecodedInsn::Rev16 { .. }
        | DecodedInsn::Revsh { .. }
        // Narrow single transfers perform their only register write after
        // the bus access succeeds. Their register fields are low registers.
        | DecodedInsn::LdrImm { .. }
        | DecodedInsn::StrImm { .. }
        | DecodedInsn::LdrbImm { .. }
        | DecodedInsn::StrbImm { .. }
        | DecodedInsn::LdrhImm { .. }
        | DecodedInsn::StrhImm { .. }
        | DecodedInsn::LdrReg { .. }
        | DecodedInsn::StrReg { .. }
        | DecodedInsn::LdrbReg { .. }
        | DecodedInsn::StrbReg { .. }
        | DecodedInsn::LdrhReg { .. }
        | DecodedInsn::StrhReg { .. }
        | DecodedInsn::LdrsbReg { .. }
        | DecodedInsn::LdrshReg { .. }
        | DecodedInsn::LdrSpImm { .. }
        | DecodedInsn::StrSpImm { .. }
        | DecodedInsn::LdrLiteral { .. }
    };
}

/// Facts fixed by the decoded encoding, shared by cached and uncached execution.
#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct InsnFlags(u8);

impl InsnFlags {
    #[inline(always)]
    pub(crate) fn bits(self) -> u8 {
        self.0
    }

    #[inline(always)]
    pub(crate) fn from_bits(bits: u8) -> Self {
        Self(bits)
    }
    pub const MEM: u8 = 1;
    pub const EXIT: u8 = 2;
    pub const VFP: u8 = 4;
    pub const IT: u8 = 8;
    /// VFP body eligible for fast execution: rollback-free, or safe to commit
    /// without a snapshot only when the loop's `fp_ready` fact is set.
    pub const FAST_VFP: u8 = 16;
    pub const MAY_WRITE_PC: u8 = 32;
    pub const ROLLBACK_FREE: u8 = 64;

    /// Rollback-free non-VFP instruction eligible for fast execution.
    pub const FAST: u8 = 128;

    #[inline]
    #[doc(hidden)]
    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }

    /// The body needs no snapshot once the FP gate is known to be a no-op,
    /// but may not skip it otherwise (FAST_VFP without ROLLBACK_FREE).
    #[inline]
    pub(crate) fn fp_ready_commit(self) -> bool {
        self.0 & (Self::FAST_VFP | Self::ROLLBACK_FREE) == Self::FAST_VFP
    }

    /// A checked instruction fetch may itself have accessed MMIO.
    pub(crate) fn with_bus_access(self) -> Self {
        Self(self.0 | Self::MEM)
    }

    /// Release-mode quiet_step / must_exit consult mmio_accessed only for MEM
    /// and check EXC_RETURN only for MAY_WRITE_PC. A missing bit can keep an
    /// invalid fetch window live. Debug assertions and encoding sweeps guard this.
    pub(crate) fn of(insn: &DecodedInsn) -> Self {
        let mut bits = match instruction_class(insn) {
            InstructionClass::Quiet => 0,
            InstructionClass::Mem => Self::MEM,
            InstructionClass::Exit => Self::EXIT,
        };
        if super::execute::is_vfp_insn(insn) {
            bits |= Self::VFP;
        }
        if matches!(insn, DecodedInsn::It { .. }) {
            bits |= Self::IT;
        }
        // Low-register ALU and single-transfer encodings always fall through.
        // Treat every unproven destination (including future encodings) conservatively.
        if !matches!(insn, low_register_alu_or_transfer!())
            && !matches!(
                insn,
                DecodedInsn::Nop
                    | DecodedInsn::It { .. }
                    | DecodedInsn::MovwImm16 { rd: 0..=14, .. }
                    | DecodedInsn::MovtImm16 { rd: 0..=14, .. }
            )
        {
            bits |= Self::MAY_WRITE_PC;
        }
        if bits & Self::EXIT == 0 && fp_ready_commit(insn) {
            debug_assert!(bits & Self::VFP != 0 && !rollback_free(insn));
            bits |= Self::FAST_VFP;
        }
        if rollback_free(insn) {
            bits |= Self::ROLLBACK_FREE;
            if bits & Self::EXIT == 0 {
                bits |= if bits & Self::VFP == 0 {
                    Self::FAST
                } else {
                    Self::FAST_VFP
                };
            }
        }
        Self(bits)
    }
}

/// FP bodies that leave no architectural trace on error once ExecuteFPCheck
/// is known to be a no-op. Keep them on the reference snapshot path: the
/// initial gate may set FPCA/FPSCR and must be rolled back if the body fails.
pub(crate) fn fp_ready_commit(insn: &DecodedInsn) -> bool {
    match insn {
        DecodedInsn::Vldr { .. }
        | DecodedInsn::Vstr { .. }
        | DecodedInsn::Vldr64 { .. }
        | DecodedInsn::Vstr64 { .. }
        | DecodedInsn::Vmov2 { .. }
        | DecodedInsn::Vmsr { .. }
        | DecodedInsn::VcvtF32ToIntRm { .. }
        | DecodedInsn::VcvtFixed { .. }
        | DecodedInsn::VcvtHalf { .. }
        | DecodedInsn::VmaxnmF32 { .. }
        | DecodedInsn::VminnmF32 { .. }
        | DecodedInsn::VrintF32 { .. }
        | DecodedInsn::VselF32 { .. } => true,
        // SP writeback keeps the generic post-body stack-limit check in the
        // reference path, so leave these forms on that path.
        DecodedInsn::Vldm {
            rn: 13,
            wback: true,
            ..
        }
        | DecodedInsn::Vstm {
            rn: 13,
            wback: true,
            ..
        } => false,
        DecodedInsn::Vldm { .. } | DecodedInsn::Vstm { .. } => true,
        DecodedInsn::Vmrs { rt } => *rt != 13,
        DecodedInsn::VmovSingleReg { to_arm, rt, .. } => *rt != 15 && (!*to_arm || *rt != 13),
        _ => false,
    }
}

/// Bodies that cannot fail after their first architectural write. Multiword
/// forms may write SP: they check the same new value with `check_sp_limit`
/// before preflight, so the generic post-body check cannot add a fault.
fn rollback_free(insn: &DecodedInsn) -> bool {
    match insn {
        low_register_alu_or_transfer!() => true,
        DecodedInsn::BranchCond { .. }
        | DecodedInsn::BranchUncond { .. }
        | DecodedInsn::Bl { .. }
        | DecodedInsn::BranchCondWide { .. }
        | DecodedInsn::BranchUncondWide { .. }
        | DecodedInsn::Bx { .. }
        | DecodedInsn::Blx { .. }
        | DecodedInsn::Bxns { .. }
        | DecodedInsn::Blxns { .. }
        | DecodedInsn::Sg
        | DecodedInsn::Adr { .. }
        | DecodedInsn::PreloadHint
        | DecodedInsn::Ldm { .. }
        | DecodedInsn::Stm { .. }
        | DecodedInsn::Push { .. }
        | DecodedInsn::Pop { .. }
        | DecodedInsn::LdmW { .. }
        | DecodedInsn::StmW { .. }
        // These FP bodies cannot fault after ExecuteFPCheck succeeds.
        | DecodedInsn::VaddF32 { .. }
        | DecodedInsn::VsubF32 { .. }
        | DecodedInsn::VmulF32 { .. }
        | DecodedInsn::VdivF32 { .. }
        | DecodedInsn::VmovImmF32 { .. }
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
        | DecodedInsn::Cbz { .. }
        | DecodedInsn::Cbnz { .. }
        | DecodedInsn::It { .. }
        | DecodedInsn::Nop
        | DecodedInsn::Yield
        | DecodedInsn::Dmb
        | DecodedInsn::Dsb
        | DecodedInsn::Isb => true,
        DecodedInsn::MovwImm16 { rd, .. }
        | DecodedInsn::MovtImm16 { rd, .. }
        | DecodedInsn::AddwImm { rd, .. }
        | DecodedInsn::SubwImm { rd, .. }
        | DecodedInsn::DataProcImm { rd, .. }
        | DecodedInsn::DataProcReg { rd, .. }
        | DecodedInsn::ShiftRegW { rd, .. }
        | DecodedInsn::ExtendW { rd, .. }
        | DecodedInsn::ReverseW { rd, .. }
        | DecodedInsn::MulW { rd, .. }
        | DecodedInsn::Bfi { rd, .. }
        | DecodedInsn::Bfc { rd, .. }
        | DecodedInsn::Ubfx { rd, .. }
        | DecodedInsn::Sbfx { rd, .. }
        | DecodedInsn::Clz { rd, .. }
        | DecodedInsn::Rbit { rd, .. }
        | DecodedInsn::Sdiv { rd, .. }
        | DecodedInsn::Udiv { rd, .. }
        | DecodedInsn::Ssat { rd, .. }
        | DecodedInsn::Usat { rd, .. } => *rd != 13 && *rd != 15,
        DecodedInsn::LongMul { rdlo, rdhi, .. } => {
            *rdlo != 13 && *rdlo != 15 && *rdhi != 13 && *rdhi != 15
        }
        // Single Thumb-32 transfers check their access before writing Rt.
        // Immediate writeback checks the SP limit before the access; exclude
        // SP destinations and the interworking PC-load path.
        DecodedInsn::LoadStoreImm { rt, rn, wback, .. } => {
            *rt != 13 && *rt != 15 && (!*wback || *rn != 13)
        }
        DecodedInsn::LoadStoreReg { rt, .. }
        | DecodedInsn::LoadStoreLiteral { rt, .. } => *rt != 13 && *rt != 15,
        // Dual loads commit both registers only after both reads succeed;
        // dual stores have no register write until the optional writeback.
        DecodedInsn::LoadStoreDual {
            rt,
            rt2,
            rn,
            wback,
            ..
        } => *rt != 13 && *rt != 15 && *rt2 != 13 && *rt2 != 15 && (!*wback || *rn != 13),
        DecodedInsn::LdrdLiteral { rt, rt2, .. } => {
            *rt != 13 && *rt != 15 && *rt2 != 13 && *rt2 != 15
        }
        DecodedInsn::AddRegHigh { rd, .. }
        | DecodedInsn::MovRegHigh { rd, .. } => *rd != 13,
        DecodedInsn::AddSpImm { .. }
        | DecodedInsn::AddSpSp { .. }
        | DecodedInsn::Bkpt { .. }
        | DecodedInsn::Cdp { .. }
        | DecodedInsn::Clrex
        | DecodedInsn::CoprocStub { .. }
        | DecodedInsn::Cpsid
        | DecodedInsn::CpsidF
        | DecodedInsn::CpsidIf
        | DecodedInsn::Cpsie
        | DecodedInsn::CpsieF
        | DecodedInsn::CpsieIf
        | DecodedInsn::Dsp(_)
        | DecodedInsn::HintW { .. }
        | DecodedInsn::LoadAcquire { .. }
        | DecodedInsn::LoadExclusive { .. }
        | DecodedInsn::Mcr { .. }
        | DecodedInsn::Mcrr { .. }
        | DecodedInsn::Mrc { .. }
        | DecodedInsn::Mrrc { .. }
        | DecodedInsn::Mrs { .. }
        | DecodedInsn::Msr { .. }
        | DecodedInsn::Sev
        | DecodedInsn::StoreExclusive { .. }
        | DecodedInsn::StoreRelease { .. }
        | DecodedInsn::SubSpSp { .. }
        | DecodedInsn::Svc { .. }
        | DecodedInsn::TableBranch { .. }
        | DecodedInsn::Tt { .. }
        | DecodedInsn::Vlazy { .. }
        | DecodedInsn::Undefined { .. }
        | DecodedInsn::VcvtF32ToIntRm { .. }
        | DecodedInsn::VcvtFixed { .. }
        | DecodedInsn::VcvtHalf { .. }
        | DecodedInsn::Vldm { .. }
        | DecodedInsn::Vldr { .. }
        | DecodedInsn::Vldr64 { .. }
        | DecodedInsn::VmaxnmF32 { .. }
        | DecodedInsn::VminnmF32 { .. }
        | DecodedInsn::Vmov2 { .. }
        | DecodedInsn::VmovSingleReg { .. }
        | DecodedInsn::Vmrs { .. }
        | DecodedInsn::Vmsr { .. }
        | DecodedInsn::VrintF32 { .. }
        | DecodedInsn::VselF32 { .. }
        | DecodedInsn::Fp64(_)
        | DecodedInsn::Vstm { .. }
        | DecodedInsn::Vstr { .. }
        | DecodedInsn::Vstr64 { .. }
        | DecodedInsn::Wfe
        | DecodedInsn::Wfi => false,
    }
}

/// SP writes whose in-body precheck covers the generic post-body limit check.
/// T16 LDM/STM use a low base register, so only PUSH/POP can write SP.
#[cfg(any(debug_assertions, test))]
pub(crate) fn sp_checked_in_body(insn: &DecodedInsn) -> bool {
    matches!(
        insn,
        DecodedInsn::Push { .. }
            | DecodedInsn::Pop { .. }
            | DecodedInsn::LdmW {
                rn: 13,
                wback: true,
                ..
            }
            | DecodedInsn::StmW {
                rn: 13,
                wback: true,
                ..
            }
    )
}

/// Work the fused loop must perform after an instruction.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstructionClass {
    /// Only fetches and internal system-register reads can touch the bus.
    Quiet,
    /// Memory accesses (and VFP): also checks MPU register writes, which
    /// bypass `SystemBus`.
    Mem,
    /// May change CONTROL, the masks, stack limits, sleep / event state or
    /// coprocessor state: always leaves the loop.
    Exit,
}

/// Classify the resolved encoding independently of the cache slot address.
/// In release builds Quiet must never touch the bus or change privilege.
/// FetchWindow assumes priority, privilege and MPU changes exit the loop.
/// Only debug assertions and the encoding sweeps check these invariants.
#[inline(always)]
pub(crate) fn instruction_class(insn: &DecodedInsn) -> InstructionClass {
    match insn {
        DecodedInsn::Dsp(_)
        | DecodedInsn::LslImm { .. }
        | DecodedInsn::LsrImm { .. }
        | DecodedInsn::AsrImm { .. }
        | DecodedInsn::AddReg3 { .. }
        | DecodedInsn::SubReg3 { .. }
        | DecodedInsn::AddImm3 { .. }
        | DecodedInsn::SubImm3 { .. }
        | DecodedInsn::MovsImm8 { .. }
        | DecodedInsn::CmpImm8 { .. }
        | DecodedInsn::AddImm8 { .. }
        | DecodedInsn::SubImm8 { .. }
        | DecodedInsn::AndReg { .. }
        | DecodedInsn::EorReg { .. }
        | DecodedInsn::LslReg { .. }
        | DecodedInsn::LsrReg { .. }
        | DecodedInsn::AsrReg { .. }
        | DecodedInsn::AdcReg { .. }
        | DecodedInsn::SbcReg { .. }
        | DecodedInsn::RorReg { .. }
        | DecodedInsn::TstReg { .. }
        | DecodedInsn::RsbImm { .. }
        | DecodedInsn::CmpReg { .. }
        | DecodedInsn::CmnReg { .. }
        | DecodedInsn::OrrReg { .. }
        | DecodedInsn::MulReg { .. }
        | DecodedInsn::BicReg { .. }
        | DecodedInsn::MvnReg { .. }
        | DecodedInsn::AddRegHigh { .. }
        | DecodedInsn::CmpRegHigh { .. }
        | DecodedInsn::MovRegHigh { .. }
        | DecodedInsn::Sxth { .. }
        | DecodedInsn::Sxtb { .. }
        | DecodedInsn::Uxth { .. }
        | DecodedInsn::Uxtb { .. }
        | DecodedInsn::Rev { .. }
        | DecodedInsn::Rev16 { .. }
        | DecodedInsn::Revsh { .. }
        | DecodedInsn::Adr { .. }
        | DecodedInsn::AddSpImm { .. }
        | DecodedInsn::AddSpSp { .. }
        | DecodedInsn::SubSpSp { .. }
        | DecodedInsn::BranchCond { .. }
        | DecodedInsn::BranchUncond { .. }
        | DecodedInsn::Bx { .. }
        | DecodedInsn::Blx { .. }
        | DecodedInsn::Bxns { .. }
        | DecodedInsn::Blxns { .. }
        | DecodedInsn::Sg
        | DecodedInsn::Bl { .. }
        | DecodedInsn::BranchCondWide { .. }
        | DecodedInsn::BranchUncondWide { .. }
        | DecodedInsn::Cbz { .. }
        | DecodedInsn::Cbnz { .. }
        | DecodedInsn::Nop
        | DecodedInsn::Yield
        | DecodedInsn::It { .. }
        | DecodedInsn::Mrs { .. }
        | DecodedInsn::Dmb
        | DecodedInsn::Dsb
        | DecodedInsn::Isb
        | DecodedInsn::MovwImm16 { .. }
        | DecodedInsn::MovtImm16 { .. }
        | DecodedInsn::AddwImm { .. }
        | DecodedInsn::SubwImm { .. }
        | DecodedInsn::DataProcImm { .. }
        | DecodedInsn::DataProcReg { .. }
        | DecodedInsn::Clz { .. }
        | DecodedInsn::Rbit { .. }
        | DecodedInsn::Sdiv { .. }
        | DecodedInsn::Udiv { .. }
        | DecodedInsn::Bfi { .. }
        | DecodedInsn::Bfc { .. }
        | DecodedInsn::Ubfx { .. }
        | DecodedInsn::Sbfx { .. }
        | DecodedInsn::ShiftRegW { .. }
        | DecodedInsn::ExtendW { .. }
        | DecodedInsn::ReverseW { .. }
        | DecodedInsn::MulW { .. }
        | DecodedInsn::LongMul { .. }
        | DecodedInsn::Clrex
        | DecodedInsn::Tt { .. }
        | DecodedInsn::Ssat { .. }
        | DecodedInsn::Usat { .. } => InstructionClass::Quiet,
        DecodedInsn::StrReg { .. }
        | DecodedInsn::StrhReg { .. }
        | DecodedInsn::StrbReg { .. }
        | DecodedInsn::LdrsbReg { .. }
        | DecodedInsn::LdrReg { .. }
        | DecodedInsn::LdrhReg { .. }
        | DecodedInsn::LdrbReg { .. }
        | DecodedInsn::LdrshReg { .. }
        | DecodedInsn::StrImm { .. }
        | DecodedInsn::LdrImm { .. }
        | DecodedInsn::StrbImm { .. }
        | DecodedInsn::LdrbImm { .. }
        | DecodedInsn::StrhImm { .. }
        | DecodedInsn::LdrhImm { .. }
        | DecodedInsn::StrSpImm { .. }
        | DecodedInsn::LdrSpImm { .. }
        | DecodedInsn::LdrLiteral { .. }
        | DecodedInsn::Ldm { .. }
        | DecodedInsn::Stm { .. }
        | DecodedInsn::Push { .. }
        | DecodedInsn::Pop { .. }
        | DecodedInsn::LoadStoreImm { .. }
        | DecodedInsn::LoadStoreReg { .. }
        | DecodedInsn::LoadStoreLiteral { .. }
        | DecodedInsn::PreloadHint
        | DecodedInsn::LdmW { .. }
        | DecodedInsn::StmW { .. }
        | DecodedInsn::LoadStoreDual { .. }
        | DecodedInsn::LdrdLiteral { .. }
        | DecodedInsn::LoadExclusive { .. }
        | DecodedInsn::StoreExclusive { .. }
        | DecodedInsn::LoadAcquire { .. }
        | DecodedInsn::StoreRelease { .. }
        | DecodedInsn::TableBranch { .. }
        | DecodedInsn::VmovSingleReg { .. }
        | DecodedInsn::Vldr { .. }
        | DecodedInsn::Vstr { .. }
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
        | DecodedInsn::Vldr64 { .. }
        | DecodedInsn::Vstr64 { .. }
        | DecodedInsn::Vldm { .. }
        | DecodedInsn::Vstm { .. }
        | DecodedInsn::Vmov2 { .. }
        | DecodedInsn::VcvtFixed { .. }
        | DecodedInsn::VcvtF32ToIntRm { .. }
        | DecodedInsn::VrintF32 { .. }
        | DecodedInsn::VcvtHalf { .. }
        | DecodedInsn::VselF32 { .. }
        | DecodedInsn::VmaxnmF32 { .. }
        | DecodedInsn::VminnmF32 { .. }
        | DecodedInsn::Fp64(_) => InstructionClass::Mem,
        DecodedInsn::Svc { .. }
        | DecodedInsn::Bkpt { .. }
        | DecodedInsn::Wfe
        | DecodedInsn::Wfi
        | DecodedInsn::Sev
        | DecodedInsn::Cpsie
        | DecodedInsn::Cpsid
        | DecodedInsn::CpsieF
        | DecodedInsn::CpsidF
        | DecodedInsn::CpsieIf
        | DecodedInsn::CpsidIf
        | DecodedInsn::Msr { .. }
        | DecodedInsn::HintW { .. }
        | DecodedInsn::CoprocStub { .. }
        | DecodedInsn::Mcr { .. }
        | DecodedInsn::Mrc { .. }
        | DecodedInsn::Mcrr { .. }
        | DecodedInsn::Mrrc { .. }
        | DecodedInsn::Cdp { .. }
        | DecodedInsn::Vlazy { .. }
        | DecodedInsn::Undefined { .. } => InstructionClass::Exit,
    }
}

/// Each slot holds a tag, instruction, flags, byte width and encoding mask (24 B total),
/// so 384 KiB per system covers 32 KiB of contiguous Thumb code without conflicts.
/// Most firmware fits in 8 KiB, but hot regions 8 KiB apart would collide.
pub const ENTRIES: usize = 16384;
pub(crate) const MASK: usize = ENTRIES - 1;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    /// Little-endian instruction bytes, zero-extended for a narrow encoding.
    pub(crate) tag: u32,
    pub(crate) mask: u32,
    pub(crate) insn: DecodedInsn,
    pub(crate) flags: InsnFlags,
    pub(crate) width: u8,
}

const _: () = assert!(size_of::<Entry>() <= 24);

impl Entry {
    /// The fetched encoding this entry decodes: `(hw1, hw2)`, with `hw2`
    /// zero for a 16-bit instruction (both decoders store the tag).
    #[inline(always)]
    pub(crate) fn halfwords(&self) -> (u16, u16) {
        (self.tag as u16, (self.tag >> 16) as u16)
    }
}

/// Direct-mapped decode memo (see the module docs).
#[derive(Clone)]
pub struct DecodeCache<P: MainlineProfile> {
    /// Direct-mapped slots used by the shared fused entry.
    pub(crate) entries: Box<[Entry; ENTRIES]>,
    profile: PhantomData<P>,
}

impl<P: MainlineProfile> Default for DecodeCache<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: MainlineProfile> std::fmt::Debug for DecodeCache<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecodeCache")
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl<P: MainlineProfile> DecodeCache<P> {
    /// Whether the live encoding already occupies this PC's decode slot.
    /// Poll-lap proofs use this to avoid changing the real cache on a miss.
    pub fn contains_fetched(&self, pc: u32, hw1: u16, hw2: Option<u16>) -> bool {
        let wide = decode::is_32bit_prefix(hw1);
        let Some(second) = (if wide { hw2 } else { Some(0) }) else {
            return false;
        };
        self.peek(pc).1 == (u32::from(hw1) | (u32::from(second) << 16))
    }
    /// An empty cache: every slot holds the decode of the all-zero
    /// 16-bit encoding (so the invariant holds without a valid bit).
    pub fn new() -> Self {
        let zero = decode::decode(0, None).expect("0x0000 is a 16-bit encoding");
        Self {
            entries: vec![
                Entry {
                    tag: 0,
                    mask: 0xffff,
                    insn: zero,
                    width: zero.width() as u8,
                    flags: InsnFlags::of(&zero)
                };
                ENTRIES
            ]
            .into_boxed_slice()
            .try_into()
            .expect("ENTRIES slots"),
            profile: PhantomData,
        }
    }

    /// `decode::decode(hw1, hw2)`, served from the slot of `pc` when that
    /// slot last decoded the same encoding. Equal to `decode::decode` for
    /// every input.
    #[inline]
    pub fn decode(
        &mut self,
        pc: u32,
        hw1: u16,
        hw2: Option<u16>,
    ) -> Result<DecodedInsn, DecodeError> {
        // A 32-bit prefix without its second halfword cannot decode; it
        // would share the tag of `Some(0)`, so it bypasses the cache.
        let wide = decode::is_32bit_prefix(hw1);
        if wide && hw2.is_none() {
            return decode_for::<P>(hw1, None);
        }
        self.decode_fetched(pc, hw1, if wide { hw2.unwrap_or(0) } else { 0 }, wide)
            .map(|resolved| resolved.insn)
    }

    /// [`Self::decode`] for fetched halfwords. The executor already knows
    /// whether the encoding is wide; carrying that bit and a scalar `hw2`
    /// avoids a second prefix check and `Option` unpack on every hit.
    #[inline(always)]
    fn decode_fetched(
        &mut self,
        pc: u32,
        hw1: u16,
        hw2: u16,
        wide: bool,
    ) -> Result<&Entry, DecodeError> {
        let slot = self.peek(pc);
        self.resolve(slot, hw1, hw2, wide)
    }

    /// Tag of the slot of `pc`, read *before* the fetch (see
    /// [`Decoder::peek`]).
    #[inline(always)]
    fn peek(&self, pc: u32) -> (usize, u32) {
        // `idx <= MASK < ENTRIES`: no bound check on the fixed-size array.
        let index = ((pc >> 1) as usize) & MASK;
        (index, self.entries[index].tag)
    }

    /// Finish a lookup started by [`Self::peek`] at the same `pc`.
    #[inline(always)]
    fn resolve(
        &mut self,
        (index, slot): (usize, u32),
        hw1: u16,
        hw2: u16,
        wide: bool,
    ) -> Result<&Entry, DecodeError> {
        let tag = u32::from(hw1) | (u32::from(hw2) << 16);
        if slot == tag {
            return Ok(&self.entries[index]);
        }
        Self::fill(&mut self.entries[index], hw1, wide.then_some(hw2))
    }

    /// Tag of the slot `pc` maps to (tests: proves the executor actually
    /// fills the cache instead of bypassing it).
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn tag_at(&self, pc: u32) -> u32 {
        self.peek(pc).1
    }

    /// Miss: decode and (on success) refill the slot. Out of line so the
    /// decoder does not bloat the executor's hit path.
    #[inline(never)]
    pub(crate) fn fill(
        entry: &mut Entry,
        hw1: u16,
        hw2: Option<u16>,
    ) -> Result<&Entry, DecodeError> {
        let insn = decode_for::<P>(hw1, hw2)?;
        // IT skip must advance by fetched width even after admission rejects
        // the instruction.
        entry.width = if P::ARCH.is_v7() && hw2.is_some() {
            4
        } else {
            insn.width() as u8
        };
        entry.tag = u32::from(hw1) | (u32::from(hw2.unwrap_or(0)) << 16);
        entry.mask = if hw2.is_some() { u32::MAX } else { 0xffff };
        entry.insn = insn;
        entry.flags = InsnFlags::of(&insn);
        Ok(entry)
    }
}

/// How the executor turns fetched halfwords into an instruction: directly
/// ([`NoCache`]) or through a [`DecodeCache`]. A trait (not an `Option`)
/// so the uncached executor carries no lookup code. Crate-private: its
/// callers guarantee the executor's fetch shape (`hw2` exactly for a
/// 32-bit prefix).
pub(crate) trait Decoder {
    /// What [`Self::peek`] read ahead of the fetch.
    type Slot: Copy;

    /// Read the slot tag before the instruction fetch. The fetch path
    /// (including the MPU walk) can store to the stack; issuing this load
    /// first avoids a possible false memory dependency on those stores.
    /// The decoded instruction and flags are read from the entry after a
    /// matching tag has been confirmed.
    fn peek(&self, pc: u32) -> Self::Slot;

    /// The decode and metadata of the fetched halfwords, using `slot` from
    /// [`Self::peek`] at the same `pc`. `wide` was determined at fetch time;
    /// `hw2` is zero for a narrow encoding.
    fn decode_fetched(
        &mut self,
        slot: Self::Slot,
        hw1: u16,
        hw2: u16,
        wide: bool,
    ) -> Result<&Entry, DecodeError>;
}

/// Decode every instruction from scratch.
pub(crate) struct NoCache<P: MainlineProfile> {
    entry: Option<Entry>,
    profile: PhantomData<P>,
}

impl<P: MainlineProfile> NoCache<P> {
    pub(crate) fn new() -> Self {
        Self {
            entry: None,
            profile: PhantomData,
        }
    }
}

impl<P: MainlineProfile> Decoder for NoCache<P> {
    type Slot = ();

    #[inline(always)]
    fn peek(&self, _pc: u32) {}

    #[inline(always)]
    fn decode_fetched(
        &mut self,
        _slot: (),
        hw1: u16,
        hw2: u16,
        wide: bool,
    ) -> Result<&Entry, DecodeError> {
        let insn = decode_for::<P>(hw1, wide.then_some(hw2))?;
        self.entry = Some(Entry {
            tag: u32::from(hw1) | (u32::from(hw2) << 16),
            mask: if wide { u32::MAX } else { 0xffff },
            width: if P::ARCH.is_v7() && wide {
                4
            } else {
                insn.width() as u8
            },
            insn,
            flags: InsnFlags::of(&insn),
        });
        Ok(self.entry.as_ref().expect("decoded instruction"))
    }
}

impl<P: MainlineProfile> Decoder for DecodeCache<P> {
    type Slot = (usize, u32);

    #[inline(always)]
    fn peek(&self, pc: u32) -> (usize, u32) {
        DecodeCache::peek(self, pc)
    }

    #[inline(always)]
    fn decode_fetched(
        &mut self,
        slot: Self::Slot,
        hw1: u16,
        hw2: u16,
        wide: bool,
    ) -> Result<&Entry, DecodeError> {
        self.resolve(slot, hw1, hw2, wide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::mainline::fused;
    use crate::mainline::test_profile::TestProfile;
    type DecodeCache = super::DecodeCache<TestProfile>;
    use proptest::prelude::*;

    #[test]
    fn double_precision_uses_generic_fp_path() {
        let insn = decode_for::<crate::mainline::CortexM7>(0xee31, Some(0x0b02)).unwrap();
        assert_eq!(insn.kind(), decode::InsnKind::Fp64);
        assert_eq!(insn.width(), 4);
        let flags = InsnFlags::of(&insn);
        assert!(flags.has(InsnFlags::MEM));
        assert!(flags.has(InsnFlags::VFP));
        assert!(!flags.has(InsnFlags::FAST_VFP | InsnFlags::FAST));
    }

    /// `movs r0, #1` / `movs r0, #2` (16-bit).
    const MOVS_R0_1: u16 = 0x2001;
    const MOVS_R0_2: u16 = 0x2002;
    /// `mov.w r0, #1` (Thumb-32 MOV immediate T2): F04F 0001.
    const MOVW_HW1: u16 = 0xF04F;
    const MOVW_HW2_R0_1: u16 = 0x0001;
    const MOVW_HW2_R1_1: u16 = 0x0101;

    fn hw2_for(hw1: u16, hw2: u16) -> Option<u16> {
        decode::is_32bit_prefix(hw1).then_some(hw2)
    }

    fn assert_resident(offsets: impl Iterator<Item = u32> + Clone) {
        let mut cache = DecodeCache::new();
        // Distinct 16-bit encodings expose eviction even though tags omit the PC.
        let encoding = |offset: u32| 0x2000 + (offset / 2) as u16;
        for offset in offsets.clone() {
            cache
                .decode(0x2000_0000 + offset, encoding(offset), None)
                .unwrap();
        }
        for offset in offsets {
            assert!(
                cache.contains_fetched(0x2000_0000 + offset, encoding(offset), None),
                "offset {offset:#x}"
            );
        }
    }

    #[test]
    fn hot_regions_eight_kib_apart_stay_cached() {
        assert_resident((0..4).map(|i| i * 8192));
    }

    #[test]
    fn contiguous_32_kib_stays_cached() {
        assert_resident((0..32768).step_by(2));
    }

    #[test]
    fn hit_returns_the_decode_of_the_fetched_encoding() {
        let mut cache = DecodeCache::new();
        let pc = 0x2000_0000;
        let first = cache.decode(pc, MOVS_R0_1, None).unwrap();
        assert_eq!(first, decode::decode(MOVS_R0_1, None).unwrap());
        assert_eq!(cache.decode(pc, MOVS_R0_1, None).unwrap(), first);
    }

    #[test]
    fn same_address_new_encoding_is_redecoded() {
        // Self-modifying code: the slot of `pc` holds the old encoding, the
        // fetch returns the new one — the tag mismatch forces a decode.
        let mut cache = DecodeCache::new();
        let pc = 0x2000_0100;
        cache.decode(pc, MOVS_R0_1, None).unwrap();
        assert_eq!(
            cache.decode(pc, MOVS_R0_2, None).unwrap(),
            decode::decode(MOVS_R0_2, None).unwrap()
        );
    }

    #[test]
    fn thumb32_second_halfword_is_part_of_the_tag() {
        let mut cache = DecodeCache::new();
        let pc = 0x1000_0040;
        let a = cache.decode(pc, MOVW_HW1, Some(MOVW_HW2_R0_1)).unwrap();
        let b = cache.decode(pc, MOVW_HW1, Some(MOVW_HW2_R1_1)).unwrap();
        assert_eq!(a, decode::decode(MOVW_HW1, Some(MOVW_HW2_R0_1)).unwrap());
        assert_eq!(b, decode::decode(MOVW_HW1, Some(MOVW_HW2_R1_1)).unwrap());
        assert_ne!(a, b);
    }

    #[test]
    fn aliasing_addresses_share_a_slot_without_mixing_encodings() {
        let mut cache = DecodeCache::new();
        let pc_a = 0x2000_0000;
        let pc_b = pc_a + 2 * ENTRIES as u32; // same slot
        cache.decode(pc_a, MOVS_R0_1, None).unwrap();
        assert_eq!(
            cache.decode(pc_b, MOVS_R0_2, None).unwrap(),
            decode::decode(MOVS_R0_2, None).unwrap()
        );
        assert_eq!(
            cache.decode(pc_a, MOVS_R0_1, None).unwrap(),
            decode::decode(MOVS_R0_1, None).unwrap()
        );
    }

    #[test]
    fn initial_slots_hold_the_decode_of_0000() {
        // Tag 0 is valid from the start: it must decode exactly as 0x0000.
        let mut cache = DecodeCache::new();
        assert_eq!(
            cache.decode(0x2000_0000, 0x0000, None).unwrap(),
            decode::decode(0x0000, None).unwrap()
        );
    }

    #[test]
    fn decode_error_is_returned_and_not_cached() {
        let mut cache = DecodeCache::new();
        let pc = 0x2000_0000;
        // `mov.w r0, #0` (F04F 0000) shares the tag of a bare F04F prefix
        // with no second halfword; the latter must still fail to decode.
        assert!(cache.decode(pc, MOVW_HW1, Some(0)).is_ok());
        assert_eq!(
            cache.decode(pc, MOVW_HW1, None),
            Err(DecodeError::Need32BitHalfword)
        );
        // The failed decode did not replace the slot's entry.
        assert_eq!(
            cache.decode(pc, MOVW_HW1, Some(0)),
            decode::decode(MOVW_HW1, Some(0))
        );
    }

    proptest! {
        #[test]
        fn fetched_word_matches_decode(hw1: u16, hw2: u16, following: u16) {
            let mut cache = DecodeCache::new();
            for high in [hw2, hw2, following] {
                let word = u32::from(hw1) | (u32::from(high) << 16);
                let expected = decode::decode(hw1, hw2_for(hw1, high));
                let actual = fused::resolve_word_for_test(&mut cache, 0, word).map(|entry| entry.insn);
                prop_assert_eq!(actual, expected);
                let entry = &cache.entries[0];
                prop_assert_eq!(word & entry.mask, entry.tag);
                if !decode::is_32bit_prefix(hw1) {
                    prop_assert_eq!((word ^ 0xffff_0000) & entry.mask, entry.tag);
                }
            }
        }

        /// The cache is observationally `decode::decode`: any sequence of
        /// (address, encoding) lookups — few addresses and encodings so
        /// hits, misses and slot aliasing all occur — returns exactly
        /// what the decoder returns.
        #[test]
        fn cache_is_equivalent_to_decode(
            ops in prop::collection::vec(
                (
                    prop::sample::select(vec![
                        0x0000_0000u32, 0x1000_0000, 0x2000_0000,
                        0x2000_0000 + 2 * ENTRIES as u32, 0x2000_0002,
                    ]),
                    prop_oneof![
                        any::<u16>(),
                        prop::sample::select(vec![
                            0x0000u16, MOVS_R0_1, MOVS_R0_2, MOVW_HW1, 0xE7FE, 0xBF00,
                        ]),
                    ],
                    prop_oneof![any::<u16>(), Just(0u16), Just(MOVW_HW2_R0_1)],
                    // Mostly the executor's shape (hw2 exactly for a
                    // prefix), sometimes any `Option`.
                    prop::bool::weighted(0.8),
                    any::<bool>(),
                ),
                1..64,
            )
        ) {
            let mut cache = DecodeCache::new();
            for (pc, hw1, hw2, executor_shape, some) in ops {
                let hw2 = if executor_shape {
                    hw2_for(hw1, hw2)
                } else {
                    some.then_some(hw2)
                };
                prop_assert_eq!(cache.decode(pc, hw1, hw2), decode::decode(hw1, hw2));
            }
        }
    }
}
