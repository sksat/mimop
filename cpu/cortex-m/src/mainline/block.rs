//! Content-validated Thumb basic blocks (DESIGN.md §12.1).
//!
//! A PC hit only selects a candidate. Before use, compare its entire encoding
//! with the current executable window. This covers stores, DMA, debugger writes
//! and restores without invalidation hooks. The caller must keep that window
//! stable, report overlapping stores, and start outside an IT block.

use super::MainlineProfile;
use super::decode::{DataProcOp, DecodedInsn, is_32bit_prefix};
use super::decode_cache::{InsnFlags, decode_for};
#[cfg(debug_assertions)]
use super::execute::IntRegisters;
use super::execute::{
    CpuError, FusedOutcome, FusedState, blx_write_pc, bx_write_pc, check_sp_limit, eval_condition,
    execute_hot_body, execute_insn, execute_vfp_body, in_it_block, it_advance, next_it_state,
};
use super::state::CpuState;
use super::uop::{self, Uop, UopClass};
use essiun_core::bus::BusAccessor;
use std::{fmt, marker::PhantomData};

pub const MAX_BLOCK_INSNS: usize = 16;
pub const MAX_BLOCK_BYTES: usize = MAX_BLOCK_INSNS * 4;
const SLOTS: usize = 1024;

#[derive(Clone, Copy)]
pub struct BlockInsn {
    pub insn: DecodedInsn,
    pub width: u8,
    flags: u8,
    offset: u8,
    // Zero is reserved for fallthrough instructions and the terminator.
    target_index: u8,
}

/// Internal forward jumps stay in the body and use BlockInsn::target_index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockEnd {
    Fallthrough,
    Direct(u32),
    Indirect,
}

// Direct targets exclude return tokens, leaving room for both tags.
const FALLTHROUGH: u32 = u32::MAX;
const INDIRECT: u32 = u32::MAX - 1;

// Keep the tag, branch information and first comparison word together.
#[repr(C)]
#[derive(Clone)]
pub struct Block {
    pc: u32,
    // A nonzero stamp proves validation only within one chain. Fetch permissions
    // must stay fixed and every writer must stop the chain on any overlap with
    // the hull of all stamped checked_len ranges, including evicted slots.
    stamp: u32,
    len: u8,
    count: u8,
    words: u8,
    has_internal_branch: bool,
    target: u32,
    checked_len: u8,
    mask_shift: u8,
    // The window ended before a terminator or a rejected encoding.
    window_cut: bool,
    body_flags: u8,
    lowered: bool,
    fast_loop: Option<FastLoop>,
    // Only generic lowered blocks can join a chain with the same IT mode.
    chain_it: Option<bool>,
    saved: [u64; MAX_BLOCK_BYTES / 8],
    classes: [UopClass; MAX_BLOCK_INSNS],
    uops: [Uop; MAX_BLOCK_INSNS],
    fallthrough: u32,
    target_slot: u16,
    fallthrough_slot: u16,
    entries: [BlockInsn; MAX_BLOCK_INSNS],
    // Zero is unconditional. Otherwise the high nibble is the current condition.
    it_before: [u8; MAX_BLOCK_INSNS],
}

const _: () = assert!(MAX_BLOCK_INSNS.is_power_of_two());
const _: () = assert!(size_of::<Uop>() == 8);
const _: () = assert!(size_of::<BlockInsn>() <= 16);
const _: () = assert!(size_of::<Block>() <= 512);

fn eligible(flags: InsnFlags) -> bool {
    flags.has(InsnFlags::FAST | InsnFlags::FAST_VFP) && !flags.has(InsnFlags::IT | InsnFlags::EXIT)
}

// These bodies can change only the active SP and APSR. Unlike PUSH/POP,
// their limit check belongs to the executor, so they cannot use FAST.
fn sp_arithmetic(insn: &DecodedInsn) -> bool {
    use DecodedInsn::*;
    matches!(
        insn,
        AddSpSp { .. }
            | SubSpSp { .. }
            | AddwImm { rd: 13, .. }
            | SubwImm { rd: 13, .. }
            | DataProcImm {
                op: DataProcOp::Add | DataProcOp::Sub,
                rn: 13,
                rd: 13,
                ..
            }
            | DataProcReg {
                op: DataProcOp::Add | DataProcOp::Sub,
                rn: 13,
                rd: 13,
                rm: 0..=14,
                ..
            }
    )
}

/// Non-branch instructions must fall through.
/// A decline must precede all effects. Singles (including literals) have one
/// access or probe_unaligned before splitting. Dual, multiple and FP transfers
/// preflight the full span with probe_words or use an all-or-nothing fast path.
/// FAST checks wide single/dual destinations and SP writeback. FAST_VFP
/// excludes SP writeback and VMRS to SP. The decoder excludes PC bases
/// with writeback, and SP in wide register lists.
fn block_body(insn: &DecodedInsn, flags: InsnFlags) -> bool {
    use DecodedInsn::*;
    if !eligible(flags) {
        return matches!(insn, AddSpImm { .. }) || sp_arithmetic(insn);
    }
    if flags.has(InsnFlags::FAST_VFP) {
        return ready_fp_body(insn);
    }
    match insn {
        Adr { .. }
        | LdrImm { .. }
        | StrImm { .. }
        | LdrbImm { .. }
        | StrbImm { .. }
        | LdrhImm { .. }
        | StrhImm { .. }
        | LdrReg { .. }
        | StrReg { .. }
        | LdrbReg { .. }
        | StrbReg { .. }
        | LdrhReg { .. }
        | StrhReg { .. }
        | LdrsbReg { .. }
        | LdrshReg { .. }
        | LdrSpImm { .. }
        | StrSpImm { .. }
        | LdrLiteral { .. }
        | LoadStoreImm { .. }
        | LoadStoreReg { .. }
        | LoadStoreLiteral { .. }
        | LoadStoreDual { .. }
        | LdrdLiteral { .. }
        | Ldm { .. }
        | Stm { .. }
        | Push { .. }
        | Pop { pc: false, .. } => true,
        StmW {
            rn: 13,
            wback: true,
            decrement_before: true,
            register_list,
        }
        | LdmW {
            rn: 13,
            wback: true,
            decrement_before: false,
            register_list,
        } => register_list & 0xa000 == 0,
        LdmW {
            rn, register_list, ..
        }
        | StmW {
            rn, register_list, ..
        } => *rn != 13 && register_list & 0x8000 == 0,
        Nop
        | LslImm { .. }
        | LsrImm { .. }
        | AsrImm { .. }
        | AddReg3 { .. }
        | SubReg3 { .. }
        | AddImm3 { .. }
        | SubImm3 { .. }
        | MovsImm8 { .. }
        | CmpImm8 { .. }
        | AddImm8 { .. }
        | SubImm8 { .. }
        | AndReg { .. }
        | EorReg { .. }
        | LslReg { .. }
        | LsrReg { .. }
        | AsrReg { .. }
        | AdcReg { .. }
        | SbcReg { .. }
        | RorReg { .. }
        | TstReg { .. }
        | RsbImm { .. }
        | CmpReg { .. }
        | CmnReg { .. }
        | OrrReg { .. }
        | MulReg { .. }
        | BicReg { .. }
        | MvnReg { .. }
        | CmpRegHigh { .. }
        | Sxth { .. }
        | Sxtb { .. }
        | Uxth { .. }
        | Uxtb { .. }
        | Rev { .. }
        | Rev16 { .. }
        | Revsh { .. } => !flags.has(InsnFlags::MAY_WRITE_PC),
        AddRegHigh { rd, .. } | MovRegHigh { rd, .. } => *rd != 15,
        DataProcImm { .. }
        | DataProcReg { .. }
        | ShiftRegW { .. }
        | ExtendW { .. }
        | ReverseW { .. }
        | MulW { .. }
        | LongMul { .. }
        | Bfi { .. }
        | Bfc { .. }
        | Ubfx { .. }
        | Sbfx { .. }
        | Clz { .. }
        | Rbit { .. }
        | Sdiv { .. }
        | Udiv { .. }
        | Ssat { .. }
        | Usat { .. }
        | AddwImm { .. }
        | SubwImm { .. }
        | MovwImm16 { .. }
        | MovtImm16 { .. } => true,
        _ => false,
    }
}

fn ready_fp_body(insn: &DecodedInsn) -> bool {
    use DecodedInsn::*;
    match insn {
        Vmov2 {
            to_arm: true,
            rt,
            rt2,
            ..
        } => !matches!(rt, 13 | 15) && !matches!(rt2, 13 | 15),
        // MAY_WRITE_PC is conservative here. VMRS Rt=15 only updates APSR.NZCV.
        Vmrs { .. }
        | Vmsr { .. }
        | VmovSingleReg { .. }
        | Vmov2 { .. }
        | Vldm { .. }
        | Vstm { .. }
        | Vldr { .. }
        | Vstr { .. }
        | Vldr64 { .. }
        | Vstr64 { .. }
        | VaddF32 { .. }
        | VsubF32 { .. }
        | VmulF32 { .. }
        | VdivF32 { .. }
        | VmovImmF32 { .. }
        | VcmpF32 { .. }
        | VcvtF32ToInt { .. }
        | VcvtIntToF32 { .. }
        | VmovRegF32 { .. }
        | VabsF32 { .. }
        | VnegF32 { .. }
        | VsqrtF32 { .. }
        | VmlaF32 { .. }
        | VmlsF32 { .. }
        | VnmulF32 { .. }
        | VnmlaF32 { .. }
        | VnmlsF32 { .. }
        | VfmaF32 { .. }
        | VfmsF32 { .. }
        | VfnmaF32 { .. }
        | VfnmsF32 { .. }
        | VcvtF32ToIntRm { .. }
        | VcvtFixed { .. }
        | VcvtHalf { .. }
        | VmaxnmF32 { .. }
        | VminnmF32 { .. }
        | VrintF32 { .. }
        | VselF32 { .. } => true,
        _ => false,
    }
}

fn indirect_end(insn: &DecodedInsn, flags: InsnFlags) -> bool {
    use DecodedInsn::*;
    eligible(flags)
        && match insn {
            Bx { rm } | Blx { rm } => *rm != 15,
            Pop { pc: true, .. } => true,
            LdmW { register_list, .. } => register_list & 0xa000 == 0x8000,
            _ => false,
        }
}

fn terminator_target(pc: u32, insn: &DecodedInsn) -> Option<u32> {
    use DecodedInsn::*;
    let offset = match *insn {
        BranchCond { imm8, .. } => imm8,
        BranchUncond { imm11 } => imm11,
        BranchCondWide { offset, .. }
        | BranchUncondWide { offset }
        | Cbz { offset, .. }
        | Cbnz { offset, .. }
        | Bl { offset } => offset,
        _ => return None,
    };
    // Keep all potential Handler-mode return tokens on the checked path.
    let target = pc.wrapping_add(4).wrapping_add_signed(offset);
    (target < 0xf000_0000 && eligible(InsnFlags::of(insn))).then_some(target)
}

fn padded_word(bytes: &[u8]) -> u64 {
    let mut word = [0; 8];
    word[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(word)
}

impl Block {
    fn set_uop(&mut self, index: usize, op: Uop) {
        self.classes[index] = op.class();
        self.uops[index] = op;
    }

    const EMPTY: Self = Self {
        pc: 1,
        stamp: 0,
        len: 0,
        count: 0,
        words: 0,
        has_internal_branch: false,
        target: FALLTHROUGH,
        checked_len: 0,
        mask_shift: 0,
        window_cut: false,
        body_flags: 0,
        lowered: false,
        fast_loop: None,
        chain_it: None,
        it_before: [0; MAX_BLOCK_INSNS],
        fallthrough: 0,
        target_slot: SLOTS as u16,
        fallthrough_slot: SLOTS as u16,
        classes: [UopClass::Register; MAX_BLOCK_INSNS],
        uops: [Uop::Nop; MAX_BLOCK_INSNS],
        saved: [0; MAX_BLOCK_BYTES / 8],
        entries: [BlockInsn {
            insn: DecodedInsn::Nop,
            width: 2,
            flags: 0,
            offset: 0,
            target_index: 0,
        }; MAX_BLOCK_INSNS],
    };

    #[cold]
    #[inline(never)]
    fn build<P: MainlineProfile>(pc: u32, live: &[u8]) -> Self {
        let mut block = Self { pc, ..Self::EMPTY };
        let mut forwards = [(0, 0); MAX_BLOCK_INSNS];
        let mut pending = 0;
        let mut it_start = 0;
        let mut it = 0;
        let mut halfwords = live
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes(b.try_into().unwrap()));
        for entry in &mut block.entries {
            let Some(hw) = halfwords.next() else {
                block.window_cut = true;
                break;
            };
            let second = if is_32bit_prefix(hw) {
                let second = halfwords.next();
                block.window_cut = second.is_none();
                second
            } else {
                None
            };
            // A rejected encoding can become a branch after a write, even
            // when the admitted prefix is empty.
            let width = if second.is_some() { 4 } else { 2 };
            block.checked_len += width;
            let Ok(insn) = decode_for::<P>(hw, second) else {
                break;
            };
            let flags = InsnFlags::of(&insn);
            let addr = pc.wrapping_add(block.len.into());
            let branch = terminator_target(addr, &insn);
            let indirect = indirect_end(&insn, flags);
            block.it_before[block.count as usize] = it;
            if it != 0 {
                if !block_body(&insn, flags) {
                    break;
                }
                it = next_it_state(it);
            } else if let DecodedInsn::It { firstcond, mask } = insn {
                it_start = block.count;
                it = (firstcond << 4) | mask;
            } else if branch.is_none() && !indirect && !block_body(&insn, flags) {
                break;
            }
            *entry = BlockInsn {
                offset: block.len,
                target_index: 0,
                flags: flags.bits(),
                insn,
                width,
            };
            block.count += 1;
            block.len = block.checked_len;
            if indirect {
                block.target = INDIRECT;
                break;
            }
            if let Some(target) = branch {
                if target <= addr
                    || target.wrapping_sub(pc) >= MAX_BLOCK_BYTES as u32
                    || matches!(insn, DecodedInsn::Bl { .. })
                {
                    block.target = target;
                    break;
                }
                forwards[pending] = (block.count - 1, target);
                pending += 1;
            }
        }
        // An incomplete group must leave the IT itself for the per-tick path.
        if it != 0 {
            block.count = it_start;
            block.len = block.entries[it_start as usize].offset;
        }
        // Resolve backwards so a truncation cannot strand an earlier jump.
        // Keep checked_len and window_cut from the full scan: a change in the
        // discarded suffix or a longer window can extend the admitted prefix.
        for &(index, target) in forwards[..pending].iter().rev() {
            if let Some(dest) = block.entry_index(target) {
                block.entries[index as usize].target_index = dest as u8;
                block.has_internal_branch = true;
            } else {
                block.count = index + 1;
                let last = &block.entries[index as usize];
                block.len = last.offset + last.width;
                block.target = target;
                block.has_internal_branch = false;
            }
        }
        block.body_flags = block
            .instructions()
            .iter()
            .fold(0, |flags, entry| flags | entry.flags);
        // Only the final prefix determines which jumps stay inside the block.
        block.fallthrough = pc.wrapping_add(block.len.into());
        block.target_slot = BlockCache::<P>::chain_slot(block.target);
        block.fallthrough_slot = BlockCache::<P>::chain_slot(block.fallthrough);
        if block.runnable() {
            let end = if block.self_loop() { 0 } else { uop::EXIT };
            block.lowered = (0..block.count as usize).all(|i| {
                let entry = &block.entries[i];
                // A jump past IT would enter the group with a different ITSTATE.
                if block.it_before[entry.target_index as usize] != 0 {
                    return false;
                }
                let dest = if entry.target_index == 0 {
                    end
                } else {
                    entry.target_index
                };
                let addr = pc.wrapping_add(entry.offset.into());
                let Some(op) = uop::lower(
                    &entry.insn,
                    addr,
                    entry.width,
                    dest,
                    block.it_before[i] != 0,
                ) else {
                    return false;
                };
                block.set_uop(i, op);
                true
            });
        }
        debug_assert!(
            block
                .uops
                .iter()
                .zip(&block.classes)
                .all(|(op, class)| op.class() == *class)
        );
        if block.lowered && block.self_loop() && !block.has_it() {
            block.fast_loop = FastLoop::classify(&block.uops[..block.count as usize]);
        }
        block.refresh_chain_it();
        block.words = block.checked_len.div_ceil(8);
        block.mask_shift = (block.words * 8 - block.checked_len) * 8;
        for (word, bytes) in block
            .saved
            .iter_mut()
            .zip(live[..block.checked_len as usize].chunks(8))
        {
            *word = padded_word(bytes);
        }
        block
    }

    pub fn instructions(&self) -> &[BlockInsn] {
        &self.entries[..self.count as usize]
    }

    /// Excludes padding used only for word-sized comparisons.
    pub fn code_range(&self) -> std::ops::Range<u32> {
        self.pc..self.pc.wrapping_add(u32::from(self.checked_len))
    }

    pub fn byte_len(&self) -> usize {
        self.len as usize
    }

    #[inline(always)]
    pub fn runnable(&self) -> bool {
        self.count != 0
    }

    #[inline(always)]
    pub fn end(&self) -> BlockEnd {
        match self.target {
            FALLTHROUGH => BlockEnd::Fallthrough,
            INDIRECT => BlockEnd::Indirect,
            target => BlockEnd::Direct(target),
        }
    }

    #[inline(always)]
    pub fn self_loop(&self) -> bool {
        self.end() == BlockEnd::Direct(self.pc)
    }

    #[inline(always)]
    pub fn lowered(&self) -> bool {
        self.lowered
    }

    /// Any admitted memory or VFP instruction requires the mixed executor.
    #[inline(always)]
    pub fn mixed(&self) -> bool {
        InsnFlags::from_bits(self.body_flags).has(InsnFlags::MEM | InsnFlags::FAST_VFP)
    }

    fn refresh_chain_it(&mut self) {
        self.chain_it = (self.lowered && self.fast_loop.is_none()).then(|| self.has_it());
    }

    #[cfg(test)]
    fn set_lowered(&mut self, lowered: bool) {
        self.lowered = lowered;
        self.refresh_chain_it();
    }

    fn has_it(&self) -> bool {
        InsnFlags::from_bits(self.body_flags).has(InsnFlags::IT)
    }

    /// Linear passes need neither internal jumps nor IT predication.
    #[inline(always)]
    pub fn linear(&self) -> bool {
        !self.has_internal_branch && !self.has_it()
    }

    #[inline(always)]
    pub fn validation_len(&self) -> u32 {
        u32::from(self.words) * 8
    }

    /// A deadline may leave the next chain looking at just a loop suffix.
    #[inline]
    pub fn loop_head_hint(&self) -> Option<u32> {
        (self.target < self.pc && self.pc - self.target < MAX_BLOCK_BYTES as u32)
            .then_some(self.target)
    }

    /// A branch into the second halfword of a wide instruction is a distinct stream.
    pub fn entry_index(&self, pc: u32) -> Option<usize> {
        let offset = pc.wrapping_sub(self.pc);
        self.instructions()
            .iter()
            .position(|entry| u32::from(entry.offset) == offset)
    }

    /// Include the first rejected encoding even for an empty prefix, but ignore padding.
    #[inline(always)]
    pub fn matches(&self, live: &[u8]) -> bool {
        // A grown window may complete the cut encoding or append a back edge.
        if self.window_cut && live.len() > usize::from(self.checked_len) {
            return false;
        }
        if self.words == 1 {
            let Some(word) = live.first_chunk::<8>() else {
                return self.matches_window_end(live);
            };
            return (u64::from_le_bytes(*word) ^ self.saved[0]) << self.mask_shift == 0;
        }
        let (words, _) = live.as_chunks::<8>();
        let n = self.words as usize;
        if words.len() < n || n == 0 {
            return self.matches_window_end(live);
        }
        let last = n - 1;
        let mut i = 0;
        while i < last {
            if u64::from_le_bytes(words[i]) != self.saved[i] {
                return false;
            }
            i += 1;
        }
        (u64::from_le_bytes(words[last]) ^ self.saved[last]) << self.mask_shift == 0
    }

    #[cold]
    #[inline(never)]
    fn matches_window_end(&self, live: &[u8]) -> bool {
        let Some(bytes) = live.get(..self.checked_len as usize) else {
            return false;
        };
        bytes
            .chunks(8)
            .zip(&self.saved)
            .all(|(chunk, saved)| padded_word(chunk) == *saved)
    }
}

/// Each run starts with clear flags. Declines are effect-free and overlapping stores
/// invalidate the rest of the run, even when they store unchanged bytes.
pub trait BlockMemory<Ctx, const MIXED: bool = true>: BusAccessor<Ctx> {
    fn declined(&self) -> bool;
    fn code_written(&self) -> bool;
}

// ALU blocks use the ordinary bus, including for the divide-by-zero CCR read.
impl<Ctx, B: BusAccessor<Ctx>> BlockMemory<Ctx, false> for B {
    fn declined(&self) -> bool {
        unreachable!("ALU instructions cannot decline")
    }
    fn code_written(&self) -> bool {
        unreachable!("ALU instructions cannot store")
    }
}

pub struct BlockRun {
    pub retired: u64,
    pub stop: BlockStop,
}

pub enum BlockStop {
    Budget,
    /// A completed pass needs a successor at the architectural PC.
    Ended,
    CodeWritten,
    Declined,
    FpNotReady,
    /// The shared exit tail owns the completed terminator’s tick.
    Exit {
        pc_before: u32,
    },
    Fault(FusedOutcome),
}

/// The caller must validate the full block and enter at the current PC’s index.
/// Every tail before the budget expires must be empty and no other writer
/// can run. Faults and declines leave PC at the first unretired instruction.
#[inline(always)]
pub fn execute_block<const MIXED: bool, Ctx, B: BlockMemory<Ctx, MIXED>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    block: &Block,
    start: usize,
    budget: u64,
    fused: &mut FusedState<P>,
) -> BlockRun {
    if block.linear() {
        execute_passes::<MIXED, true, _, _, _>(state, bus, ctx, ports, block, start, budget, fused)
    } else {
        execute_passes::<MIXED, false, _, _, _>(state, bus, ctx, ports, block, start, budget, fused)
    }
}

// Match the per-tick post-check, including no-op writes below the limit.
#[inline(always)]
pub(super) fn check_sp_result<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    old_sp: u32,
    old_apsr: super::state::Apsr<P>,
) -> Result<(), CpuError<P>> {
    let main = state.sp_is_main();
    if state.sp() < state.sp_limit(main)
        && state.sp() != old_sp
        && let Err(error) = check_sp_limit(state, bus, ctx, main, state.sp())
    {
        state.set_sp(old_sp);
        state.apsr = old_apsr;
        return Err(error);
    }
    Ok(())
}

/// Like [`execute_block`] when the caller has already dispatched on [`Block::linear`].
/// Share the jump and IT checks so each bus needs only two loop bodies.
#[inline(always)]
pub fn execute_passes<
    const MIXED: bool,
    const LINEAR: bool,
    Ctx,
    B: BlockMemory<Ctx, MIXED>,
    P: MainlineProfile,
>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    block: &Block,
    start: usize,
    budget: u64,
    fused: &mut FusedState<P>,
) -> BlockRun {
    if block.mixed() != MIXED {
        return BlockRun {
            retired: 0,
            stop: BlockStop::Declined,
        };
    }
    debug_assert_eq!(state.it_state, 0);
    debug_assert_eq!(block.entry_index(state.pc()), Some(start));
    debug_assert!(state.epsr_t);
    debug_assert!(budget > 0 && block.runnable());
    debug_assert_eq!(block.linear(), LINEAR);
    if block.lowered {
        if let Some(fast_loop) = block.fast_loop {
            return fast_loop.execute(state, block, start, budget);
        }
        if LINEAR || !block.has_it() {
            return execute_lowered::<MIXED, false, _, _, _>(
                state, bus, ctx, None, block, start, budget, fused,
            );
        }
        // Entry with ITSTATE zero bypasses the IT and its flag suppression.
        if block.it_before[start] == 0 {
            return execute_lowered::<MIXED, true, _, _, _>(
                state, bus, ctx, None, block, start, budget, fused,
            );
        }
    }
    let body = block.instructions();
    let mut pass = &body[start..];
    let mut retired = 0;
    'passes: loop {
        let n = (pass.len() as u64).min(budget - retired);
        for (i, entry) in pass[..n as usize].iter().enumerate() {
            #[cfg(debug_assertions)]
            let saved = IntRegisters::save(&state.reg);
            #[cfg(debug_assertions)]
            let fp = (state.s, state.fpscr);
            #[cfg(debug_assertions)]
            let monitor = state.local_monitor;
            // A forward jump or mid-block entry can bypass the IT instruction.
            let predicated = !LINEAR && in_it_block(state);
            let skipped = predicated && !eval_condition(state.it_state >> 4, &state.apsr);
            let vfp = MIXED && InsnFlags::from_bits(entry.flags).has(InsnFlags::FAST_VFP);
            let result = if skipped {
                Ok(true)
            } else if vfp {
                if !fused.fp_ready {
                    return BlockRun {
                        retired: retired + i as u64,
                        stop: BlockStop::FpNotReady,
                    };
                }
                execute_vfp_body(state, bus, ctx, ports, &entry.insn)
            } else if !InsnFlags::from_bits(entry.flags).has(InsnFlags::FAST)
                && sp_arithmetic(&entry.insn)
            {
                let (sp, apsr) = (state.sp(), state.apsr);
                execute_insn(state, bus, ctx, ports, &entry.insn).and_then(|advanced| {
                    check_sp_result(state, bus, ctx, sp, apsr)?;
                    Ok(advanced)
                })
            } else if predicated {
                execute_insn(state, bus, ctx, ports, &entry.insn)
            } else {
                execute_hot_body::<true, _, _, _>(state, bus, ctx, ports, &entry.insn)
            };
            #[cfg(debug_assertions)]
            {
                if skipped || !vfp || result.is_err() {
                    debug_assert_eq!((state.s, state.fpscr), fp);
                }
                // A decline that a body recovered from would hide a skipped access.
                if MIXED {
                    debug_assert!(result.is_err() || !bus.declined());
                }
                if result.is_err() {
                    debug_assert!(IntRegisters::save(&state.reg) == saved);
                    debug_assert_eq!(state.local_monitor, monitor);
                } else if skipped
                    || (!sp_arithmetic(&entry.insn)
                        && !super::decode_cache::sp_checked_in_body(&entry.insn))
                {
                    debug_assert_eq!(state.sp_main(), saved.sp_main());
                    debug_assert_eq!(state.sp_process(), saved.sp_process());
                }
            }
            match result {
                Ok(true) => {
                    let pc = state.pc().wrapping_add(u32::from(entry.width));
                    state.set_pc(pc);
                }
                // Both branch outcomes write PC. Only a skip changes the
                // remaining slice and requires a fresh budget calculation.
                Ok(false) if !LINEAR && entry.target_index != 0 => {
                    let next = block.pc.wrapping_add(u32::from(entry.offset + entry.width));
                    if state.pc() != next {
                        let dest = entry.target_index as usize;
                        debug_assert_eq!(block.entry_index(state.pc()), Some(dest));
                        retired += i as u64 + 1;
                        pass = &body[dest..];
                        if predicated {
                            it_advance(state);
                        }
                        continue 'passes;
                    }
                }
                Ok(false) => debug_assert_eq!(i + 1, pass.len()),
                Err(error) => {
                    return BlockRun {
                        retired: retired + i as u64,
                        stop: if MIXED && bus.declined() {
                            BlockStop::Declined
                        } else {
                            BlockStop::Fault(fused.fault(error))
                        },
                    };
                }
            }
            if predicated {
                it_advance(state);
            }
            if MIXED && InsnFlags::from_bits(entry.flags).has(InsnFlags::MEM) && bus.code_written()
            {
                return BlockRun {
                    retired: retired + i as u64 + 1,
                    stop: BlockStop::CodeWritten,
                };
            }
        }
        retired += n;
        if retired == budget || state.pc() != block.pc {
            return finish_pass(block, state.pc(), retired, budget, n == pass.len() as u64);
        }
        pass = body;
    }
}

#[inline]
fn finish_pass(block: &Block, pc: u32, retired: u64, budget: u64, complete: bool) -> BlockRun {
    // Only an executed indirect end can hand its tick to the shared exit
    // tail, even when it consumed the last tick in the budget.
    if pc >= 0xf000_0000 && block.end() == BlockEnd::Indirect && complete {
        let end = block.instructions().last().unwrap();
        return BlockRun {
            retired: retired - 1,
            stop: BlockStop::Exit {
                pc_before: block.pc.wrapping_add(end.offset.into()),
            },
        };
    }
    BlockRun {
        retired,
        stop: if retired == budget {
            BlockStop::Budget
        } else {
            BlockStop::Ended
        },
    }
}

/// Run a validated lowered block and follow only lowered successors already
/// protected by the current chain's code hull. The bus must guard the entire
/// hull even when the first block contains no memory operations.
#[inline(always)]
pub fn execute_lowered_chain<Ctx, B: BlockMemory<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    cache: &BlockCache<P>,
    block: &Block,
    start: usize,
    budget: u64,
    fused: &mut FusedState<P>,
) -> BlockRun {
    debug_assert!(block.lowered && budget > 0 && state.epsr_t);
    debug_assert_eq!(state.it_state, 0);
    debug_assert_eq!(block.entry_index(state.pc()), Some(start));
    if let Some(fast_loop) = block.fast_loop {
        return fast_loop.execute(state, block, start, budget);
    }
    if block.has_it() {
        // RP2350 chains enter at zero, so their caller can omit both fallback bodies.
        if start != 0 && block.it_before[start] != 0 {
            return if block.mixed() {
                execute_passes::<true, false, _, _, _>(
                    state, bus, ctx, ports, block, start, budget, fused,
                )
            } else {
                execute_passes::<false, false, _, _, _>(
                    state, bus, ctx, ports, block, start, budget, fused,
                )
            };
        }
        return execute_lowered::<true, true, _, _, _>(
            state,
            bus,
            ctx,
            Some(cache),
            block,
            start,
            budget,
            fused,
        );
    }
    execute_lowered::<true, false, _, _, _>(
        state,
        bus,
        ctx,
        Some(cache),
        block,
        start,
        budget,
        fused,
    )
}

#[derive(Clone, Copy)]
enum FastLoop {
    IdleSpin,
    Countdown(Countdown),
}

impl FastLoop {
    fn classify(ops: &[Uop]) -> Option<Self> {
        match ops {
            [Uop::Jump(0)] => Some(Self::IdleSpin),
            _ => Countdown::classify(ops).map(Self::Countdown),
        }
    }

    fn execute<P: MainlineProfile>(
        self,
        state: &mut CpuState<P>,
        block: &Block,
        start: usize,
        budget: u64,
    ) -> BlockRun {
        match self {
            // A validated unconditional B to itself leaves even the PC unchanged.
            Self::IdleSpin => BlockRun {
                retired: budget,
                stop: BlockStop::Budget,
            },
            Self::Countdown(countdown) => countdown.execute(state, block, start, budget),
        }
    }
}

#[derive(Clone, Copy)]
enum Countdown {
    Unsigned,
    Signed,
}

impl Countdown {
    fn classify(ops: &[Uop]) -> Option<Self> {
        let &[Uop::SubI(d, n, true, k), Uop::Cond(cond, 0)] = ops else {
            return None;
        };
        if d != n || matches!(d, 13 | 15) || k == 0 {
            return None;
        }
        match cond {
            1 | 2 | 8 => Some(Self::Unsigned),
            5 | 10 | 12 => Some(Self::Signed),
            _ => None,
        }
    }

    fn execute<P: MainlineProfile>(
        self,
        state: &mut CpuState<P>,
        block: &Block,
        start: usize,
        budget: u64,
    ) -> BlockRun {
        let mut index = start as u8;
        let mut retired = 0;
        let Uop::SubI(d, _, _, k) = block.uops[0] else {
            unreachable!()
        };
        while index < 2 && retired < budget {
            let remaining = budget - retired;
            if index == 0 && remaining >= 4 {
                let r = state.read_reg(d);
                // For i <= (r-1)/k, r-i*k is nonzero without borrow.
                // NE: !Z     CS: C       HI: C && !Z
                // With r < 2^31 and k < r, results stay positive without overflow.
                // PL: !N     GE: N == V  GT: N == V && !Z
                if r > k && (matches!(self, Self::Unsigned) || r < 1 << 31) {
                    let m = (r - 1) / k;
                    // Reserve a full iteration so SUBS restores NZCV before any stop.
                    let j = u64::from(m - 1).min((remaining - 2) / 2);
                    if j != 0 {
                        state.write_reg(d, r - j as u32 * k);
                        retired += 2 * j;
                    }
                }
            }
            index = block.uops[index as usize].execute(&mut state.reg, index + 1);
            retired += 1;
        }
        let pc = if index == block.count {
            block.fallthrough
        } else {
            block
                .pc
                .wrapping_add(block.entries[index as usize].offset.into())
        };
        state.set_pc(pc);
        finish_pass(block, pc, retired, budget, false)
    }
}

#[inline(never)]
fn execute_lowered<
    'a,
    const MIXED: bool,
    const IT: bool,
    Ctx,
    B: BlockMemory<Ctx, MIXED>,
    P: MainlineProfile,
>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    cache: Option<&'a BlockCache<P>>,
    mut block: &'a Block,
    start: usize,
    budget: u64,
    fused: &mut FusedState<P>,
) -> BlockRun {
    let mut index = start as u8;
    let mut retired = 0;
    let stop = 'blocks: loop {
        let indirect = block.target == INDIRECT;
        let limit = block.count - u8::from(indirect);
        // Keep calls off the common register path. On V8 even a rare call
        // forces spills because there are no callee saves.
        // Jumps can skip instructions or loop back to zero within this pass.
        while index < limit && retired < budget {
            if IT {
                let it = block.it_before[index as usize & (MAX_BLOCK_INSNS - 1)];
                if it != 0 && !eval_condition(it >> 4, &state.apsr) {
                    index += 1;
                    retired += 1;
                    continue;
                }
            }
            let slot = index as usize & (MAX_BLOCK_INSNS - 1);
            let op = &block.uops[slot];
            let class = block.classes[slot];
            if MIXED && class <= UopClass::Vfp {
                let vfp = class == UopClass::Vfp;
                if vfp && !fused.fp_ready {
                    break 'blocks BlockStop::FpNotReady;
                }
                #[cfg(debug_assertions)]
                let saved = IntRegisters::save(&state.reg);
                #[cfg(debug_assertions)]
                let monitor = state.local_monitor;
                #[cfg(debug_assertions)]
                let fp = (state.s, state.fpscr);
                let result = op.execute_memory(state, bus, ctx);
                #[cfg(debug_assertions)]
                {
                    if !vfp || result.is_err() {
                        debug_assert_eq!((state.s, state.fpscr), fp);
                    }
                    debug_assert!(result.is_err() || !bus.declined());
                    if result.is_err() {
                        debug_assert!(IntRegisters::save(&state.reg) == saved);
                        debug_assert_eq!(state.local_monitor, monitor);
                    } else if !super::decode_cache::sp_checked_in_body(
                        &block.entries[index as usize].insn,
                    ) {
                        debug_assert_eq!(state.sp_main(), saved.sp_main());
                        debug_assert_eq!(state.sp_process(), saved.sp_process());
                    }
                }
                if let Err(error) = result {
                    let stop = if bus.declined() {
                        BlockStop::Declined
                    } else {
                        BlockStop::Fault(fused.fault(error))
                    };
                    break 'blocks stop;
                }
                index += 1;
                if bus.code_written() {
                    retired += 1;
                    break 'blocks BlockStop::CodeWritten;
                }
            } else if class == UopClass::CheckedSp {
                if let Err(error) = op.execute_checked_sp(state, bus, ctx) {
                    break 'blocks BlockStop::Fault(fused.fault(error));
                }
                index += 1;
            } else {
                index = op.execute(&mut state.reg, index + 1);
            }
            retired += 1;
        }

        // Only complete groups reach a terminator or fallthrough. ITSTATE
        // stays zero across transitions, including indirect exits.
        let (pc, slot) = if retired == budget {
            break BlockStop::Budget;
        } else if indirect {
            debug_assert_eq!(index, limit);
            if let Err(stop) = execute_indirect_end(state, bus, ctx, block, limit, fused) {
                break stop;
            }
            retired += 1;
            if MIXED && block.classes[usize::from(limit)] <= UopClass::Vfp && bus.code_written() {
                if IT {
                    state.it_state = 0;
                }
                return BlockRun {
                    retired,
                    stop: BlockStop::CodeWritten,
                };
            }
            let pc = state.pc();
            if retired == budget {
                if IT {
                    state.it_state = 0;
                }
                return finish_pass(block, pc, retired, budget, true);
            }
            (pc, BlockCache::<P>::chain_slot(pc))
        } else if index == uop::EXIT {
            (block.target, block.target_slot)
        } else {
            (block.fallthrough, block.fallthrough_slot)
        };

        debug_assert!(IT || state.it_state == 0);
        if slot as usize >= SLOTS || (IT && state.it_state != 0) {
            state.set_pc(pc);
            if IT {
                state.it_state = 0;
            }
            return finish_pass(block, pc, retired, budget, indirect);
        }
        index = 0;
        if pc == block.pc {
            continue;
        }
        // A stamp hit cannot enlarge the hull. Leave validation and hull
        // changes to the caller, keeping PC implicit on direct transitions.
        if let Some(cache) = cache {
            let next = &cache.slots[slot as usize];
            if next.pc == pc && next.stamp == cache.epoch && next.chain_it == Some(IT) {
                debug_assert!(next.lowered);
                block = next;
                continue;
            }
        }
        state.set_pc(pc);
        if IT {
            state.it_state = 0;
        }
        return BlockRun {
            retired,
            stop: BlockStop::Ended,
        };
    };
    // The index still identifies the first unretired instruction on faults
    // and when the budget expires on a taken jump.
    let pc = match index {
        uop::EXIT => block.target,
        i if i == block.count => block.fallthrough,
        i => block
            .pc
            .wrapping_add(block.entries[i as usize].offset.into()),
    };
    state.set_pc(pc);
    if IT {
        state.it_state = if index < block.count {
            block.it_before[index as usize]
        } else {
            0
        };
    }
    BlockRun { retired, stop }
}

#[inline(always)]
fn execute_indirect_end<const MIXED: bool, Ctx, B: BlockMemory<Ctx, MIXED>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    block: &Block,
    index: u8,
    fused: &mut FusedState<P>,
) -> Result<(), BlockStop> {
    let op = block.uops[usize::from(index)];
    #[cfg(debug_assertions)]
    let saved = IntRegisters::save(&state.reg);
    #[cfg(debug_assertions)]
    let monitor = state.local_monitor;
    #[cfg(debug_assertions)]
    let fp = (state.s, state.fpscr);
    let result = match op {
        Uop::Bx(rm) => bx_write_pc(state, state.read_reg(rm)),
        Uop::Blx(rm, link) => blx_write_pc(state, state.read_reg(rm), link),
        Uop::Multiple(_) if MIXED => op.execute_memory(state, bus, ctx),
        _ => unreachable!("expected indirect terminator"),
    };
    #[cfg(debug_assertions)]
    {
        debug_assert_eq!((state.s, state.fpscr), fp);
        debug_assert!(!MIXED || result.is_err() || !bus.declined());
        if result.is_err() {
            debug_assert!(IntRegisters::save(&state.reg) == saved);
            debug_assert_eq!(state.local_monitor, monitor);
        }
    }
    result.map(|_| ()).map_err(|error| {
        if MIXED && bus.declined() {
            BlockStop::Declined
        } else {
            BlockStop::Fault(fused.fault(error))
        }
    })
}

/// Profile-specific derived data. Exclude from snapshot serialization and
/// equality, since replacement history has no architectural significance.
pub struct BlockCache<P: MainlineProfile> {
    slots: Box<[Block; SLOTS]>,
    epoch: u32,
    profile: PhantomData<P>,
}

impl<P: MainlineProfile> Default for BlockCache<P> {
    fn default() -> Self {
        Self {
            epoch: 1,
            slots: vec![Block::EMPTY; SLOTS]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!()),
            profile: PhantomData,
        }
    }
}

impl<P: MainlineProfile> fmt::Debug for BlockCache<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlockCache").finish_non_exhaustive()
    }
}

impl<P: MainlineProfile> BlockCache<P> {
    fn index(pc: u32) -> usize {
        (pc >> 1) as usize & (SLOTS - 1)
    }

    // SLOTS keeps non-chainable exits distinct without losing the architectural PC.
    fn chain_slot(pc: u32) -> u16 {
        const { assert!(SLOTS <= u16::MAX as usize) };
        if pc >= 0xf000_0000 || pc & 1 != 0 {
            SLOTS as u16
        } else {
            Self::index(pc) as u16
        }
    }

    /// Odd tags cannot match an aligned Thumb PC.
    pub fn clear(&mut self) {
        for block in self.slots.iter_mut() {
            block.pc = Block::EMPTY.pc;
        }
    }

    /// Tag hit only. Call [`Block::matches`] with live executable bytes at `pc` before use.
    #[inline(always)]
    pub fn lookup(&self, pc: u32) -> Option<&Block> {
        let block = &self.slots[Self::index(pc)];
        (pc & 1 == 0 && block.pc == pc).then_some(block)
    }

    /// Start a new validation lifetime after any possible external change.
    #[inline]
    pub fn begin_chain(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            for slot in self.slots.iter_mut() {
                slot.stamp = 0;
            }
            self.epoch = 1;
        }
    }

    /// Start reuse after plain validation of the probe and, on a successful
    /// redirect, the loop head. Both ranges must have been protected from
    /// writes since validation, just as for [`Self::chain_block`].
    #[inline]
    pub fn begin_chain_with_entry(&mut self, probe: u32, head: u32) {
        self.begin_chain();
        for pc in [probe, head] {
            let slot = &mut self.slots[Self::index(pc)];
            if slot.pc == pc && slot.runnable() {
                slot.stamp = self.epoch;
            }
        }
    }

    /// Returns a runnable block and whether validation was reused. Until the next
    /// `begin_chain`, keep fetch permissions fixed and stop after any store
    /// overlapping the hull of all runnable candidates' [`Block::code_range`]s.
    #[inline(always)]
    pub fn chain_block<'b>(
        &mut self,
        pc: u32,
        live: impl FnOnce() -> Option<&'b [u8]>,
    ) -> Option<(&Block, bool)> {
        self.chain_block_if(pc, live, |_| true)
    }

    /// Apply a chain-wide admission rule before stamping a new successor.
    /// A stamp also proves admission for direct jumps in `execute_lowered_chain`,
    /// so the rule must stay fixed and cover any pre-stamped entry blocks.
    #[inline(always)]
    pub fn chain_block_if<'b>(
        &mut self,
        pc: u32,
        live: impl FnOnce() -> Option<&'b [u8]>,
        admit: impl FnOnce(&Block) -> bool,
    ) -> Option<(&Block, bool)> {
        debug_assert_eq!(pc & 1, 0);
        let slot = &mut self.slots[Self::index(pc)];
        if slot.pc == pc && slot.stamp == self.epoch {
            return Some((slot, true));
        }
        Self::validate(slot, pc, live()?);
        if !slot.runnable() || !admit(slot) {
            return None;
        }
        slot.stamp = self.epoch;
        Some((slot, false))
    }

    /// Both positive and negative hits require the current executable window.
    #[inline(always)]
    pub fn validated(&mut self, pc: u32, live: &[u8]) -> &Block {
        debug_assert_eq!(pc & 1, 0);
        let slot = &mut self.slots[Self::index(pc)];
        Self::validate(slot, pc, live);
        slot
    }

    #[inline(always)]
    fn validate(slot: &mut Block, pc: u32, live: &[u8]) {
        if slot.pc != pc || !slot.matches(live) {
            Self::rebuild(slot, pc, live);
        }
    }

    // Keep the replacement block off the validation hit path's stack frame.
    #[cold]
    #[inline(never)]
    fn rebuild(slot: &mut Block, pc: u32, live: &[u8]) {
        *slot = Block::build::<P>(pc, live);
    }

    /// Build from the current executable window starting at the aligned Thumb PC.
    pub fn fill(&mut self, pc: u32, live: &[u8]) -> &Block {
        let slot = &mut self.slots[Self::index(pc)];
        Self::rebuild(slot, pc, live);
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CortexM3, CortexM4F, state::ExecMode, test_profile::TestProfile};
    use super::*;
    use essiun_core::bus::{AccessWidth, BusAccessKind, BusError, MockBus, width_bytes};
    use proptest::prelude::*;

    fn differential(block: &Block, initial: &CpuState<TestProfile>, max_budget: u64) {
        assert!(block.lowered && block.runnable());
        let mut reference = block.clone();
        reference.set_lowered(false);
        differential_budgets(block, &reference, initial, 1..=max_budget);
    }

    fn differential_budgets(
        block: &Block,
        reference: &Block,
        initial: &CpuState<TestProfile>,
        budgets: impl Iterator<Item = u64> + Clone,
    ) {
        let mut bus = MockBus::new(0, 4);
        for entry in block.instructions() {
            let pc = block.pc.wrapping_add(entry.offset.into());
            let start = block.entry_index(pc).unwrap();
            for budget in budgets.clone() {
                let mut run = |b: &Block| {
                    let mut state = initial.clone();
                    state.set_pc(pc);
                    let mut fused = FusedState::new();
                    let result = execute_block::<false, _, _, _>(
                        &mut state,
                        &mut bus,
                        &(),
                        &mut (),
                        b,
                        start,
                        budget,
                        &mut fused,
                    );
                    (state, result.retired, test_stop(result.stop, &mut fused))
                };
                assert_eq!(
                    run(block),
                    run(reference),
                    "pc={pc:#x} budget={budget} {:?}",
                    entry.insn
                );
            }
        }
    }

    fn countdown_block(cond: u8, k: u8) -> Block {
        let branch = 0xd0fd | (u16::from(cond) << 8);
        Block::build::<TestProfile>(RAM, &bytes(&[0x3800 | u16::from(k), branch]))
    }

    #[test]
    fn uop_countdown_boundaries() {
        for cond in 0..14 {
            for k in [1u32, 3, 7, 0x8000_0000, 0x8000_0001] {
                let mut block = if k < 256 {
                    countdown_block(cond, k as u8)
                } else {
                    // SUBS.W r0,r0,#0x80000000
                    Block::build::<TestProfile>(
                        RAM,
                        &bytes(&[0xf1b0, 0x4000, 0xd0fc | (u16::from(cond) << 8)]),
                    )
                };
                assert!(block.lowered && block.self_loop());
                assert_eq!(
                    block.fast_loop.is_some(),
                    matches!(cond, 1 | 2 | 5 | 8 | 10 | 12)
                );
                let mut reference = block.clone();
                if k == 0x8000_0001 {
                    // ThumbExpandImm cannot encode this step. Use individual
                    // register uops as the oracle for the synthetic immediate.
                    block.set_uop(0, Uop::SubI(0, 0, true, k));
                    reference.set_uop(0, block.uops[0]);
                    reference.fast_loop = None;
                    reference.refresh_chain_it();
                } else {
                    assert!(matches!(block.uops[0], Uop::SubI(0, 0, true, v) if v == k));
                    reference.set_lowered(false);
                }
                for r in [
                    0,
                    1,
                    k - 1,
                    k,
                    k + 1,
                    k.wrapping_mul(2),
                    0x7fff_ffff,
                    0x8000_0000,
                    u32::MAX,
                    0xc53a_1847,
                ] {
                    let mut state = alu_state([0; 16], r.rotate_left(29));
                    state.r[0] = r;
                    differential_budgets(&block, &reference, &state, (1..=12).chain([1024, 4097]));
                }
            }
        }
        assert!(countdown_block(1, 0).fast_loop.is_none());
        for code in [
            &[0x1e48, 0xd1fd][..],
            &[0x3801, 0xd1fe],
            &[0x3801, 0x3101, 0xd1fc],
        ] {
            assert!(
                Block::build::<TestProfile>(RAM, &bytes(code))
                    .fast_loop
                    .is_none()
            );
        }
    }

    proptest! {
        #[test]
        fn uop_countdown(r: u32, k: u8, cond in 0u8..14, budget in 1u64..8192, flags: u32) {
            let block = countdown_block(cond, k);
            let mut reference = block.clone();
            reference.set_lowered(false);
            let mut state = alu_state([0; 16], flags);
            state.r[0] = r;
            differential_budgets(&block, &reference, &state, std::iter::once(budget));
        }
    }

    #[test]
    fn uop_countdown_across_two_wraps() {
        // The first zero for 1 - 3*i occurs at 3*i = 2*2^32 + 1.
        let block = countdown_block(1, 3);
        let mut state = CpuState::<TestProfile>::default();
        state.set_pc(RAM);
        state.r[0] = 1;
        let run = execute_block::<false, _, _, _>(
            &mut state,
            &mut MockBus::new(0, 4),
            &(),
            &mut (),
            &block,
            0,
            u64::MAX,
            &mut FusedState::new(),
        );
        assert_eq!(run.retired, 2 * 0xaaaa_aaab);
        assert!(matches!(run.stop, BlockStop::Ended));
        assert_eq!(state.pc(), RAM + 4);
        assert_eq!(state.r[0], 0);
        assert!(state.apsr.z && state.apsr.c && !state.apsr.n && !state.apsr.v);
    }

    #[test]
    fn lowered_chain_countdown() {
        let cache = stamped(&[
            (RAM, &[0x221e, 0xe7ff]),
            (RAM + 4, &[0x3a03, 0xd8fd]),
            (RAM + 8, &[0x3401, 0xe7f9]),
        ]);
        assert!(cache.lookup(RAM + 4).unwrap().fast_loop.is_some());
        let mut state = CpuState::default();
        assert_eq!(compare_chain(&cache, &state), (RAM + 4, 2, Stop::Ended));
        state.r[2] = 30;
        assert_eq!(
            compare_chain_from(&cache, &state, RAM + 4),
            (RAM + 8, 20, Stop::Ended)
        );
    }

    fn alu_state(r: [u32; 16], flags: u32) -> CpuState<TestProfile> {
        let mut state = CpuState::default();
        state.r = r;
        state.apsr = super::super::state::Apsr::from_xpsr_bits(flags);
        state
    }

    proptest! {
        #[test]
        fn uop_single(r in any::<[u32;16]>(), flags: u32, bits: u32, pc: u16) {
            let mut state = alu_state(r, flags);
            state.set_sp_process(bits);
            state.set_control(flags as u8 & 2);
            if flags & 1 != 0 {
                state.set_mode(ExecMode::Handler);
            }
            let pc = u32::from(pc) & !1;
            // Bias towards rare opcodes while varying operands and immediate fields.
            let check = |hw: u16, second: u16| {
                let code = [hw, second];
                let len = if is_32bit_prefix(hw) { 2 } else { 1 };
                let block = Block::build::<TestProfile>(pc, &bytes(&code[..len]));
                if block.lowered && block.mixed() {
                    mixed_differential(&block, &state, 3);
                } else if block.lowered {
                    differential(&block, &state, 3);
                }
            };
            for base in [0xa000, 0xa800, 0xb000, 0xb080] {
                let hw = base | (bits as u16 & if base < 0xb000 { 0x7ff } else { 0x7f });
                let block = Block::build::<TestProfile>(pc, &bytes(&[hw]));
                differential(&block, &state, 1);
            }
            for hw in [0xf10d, 0xf1ad, 0xf11d, 0xf1bd, 0xf20d, 0xf2ad, 0xf204, 0xf2a4, 0xf20f, 0xf2af, 0xeb0d, 0xebbd] {
                let second = 0x0d00 | (bits as u16 & if hw < 0xf000 { 0x70ee } else { 0x70ff });
                let block = Block::build::<TestProfile>(pc, &bytes(&[hw, second]));
                differential(&block, &state, 1);
            }
            check(bits as u16, (bits >> 16) as u16);
            for base in [0,0x800,0x1000,0x1800,0x1a00,0x1c00,0x1e00,0x2000,0x2800,0x3000,0x3800,
                         0x4400,0x4500,0x4600,0xb100,0xb900,0xd000,0xe000] {
                check(base | (bits as u16 & 0xff), 0);
            }
            for base in (0x4000..0x4400).step_by(64).chain([0xb200,0xb240,0xb280,0xb2c0,0xba00,0xba40,0xbac0]) {
                check(base | (bits as u16 & 63), 0);
            }
            for (base, mask) in [
                (0xea00_0000,0x01ff_7fff), (0xf000_0000,0x05ff_7fff),
                (0xf000_8000,0x07ff_2fff), (0xf000_9000,0x07ff_2fff), (0xf000_d000,0x07ff_2fff),
                (0xf200_0000,0x040f_7fff), (0xf2a0_0000,0x040f_7fff),
                (0xf240_0000,0x040f_7fff), (0xf2c0_0000,0x040f_7fff),
                (0xf360_0000,0x000f_7fdf), (0xf36f_0000,0x0000_7fdf),
                (0xf340_0000,0x000f_7fdf), (0xf3c0_0000,0x000f_7fdf),
                (0xfa00_f000,0x007f_0f0f), (0xfa0f_f080,0x0050_0f3f),
                (0xfb00_0000,0x000f_ff1f), (0xfb80_0000,0x006f_ff0f),
                (0xfbe0_0060,0x000f_ff0f), (0xfab0_f080,0x000f_0f0f),
                (0xfa90_f080,0x000f_0f3f), (0xfa00_f080,0x005f_0f3f),
            ] {
                let word = base | (bits & mask);
                check((word >> 16) as u16, word as u16);
            }
        }

        #[test]
        fn uop_passes(r in any::<[u32;16]>(), flags: u32, target in indirect_target(),
            mut code in prop::collection::vec(0u16..0x4400, 1..16), end in 0..7u8, jump: bool) {
            if jump && code.len() >= 3 {
                code[0] = 0xd000 | ((flags as u16 % 14) << 8);
            }
            let back = 0u16.wrapping_sub(code.len() as u16 + 2);
            match end {
                0 => code.push(0xe000 | (back & 0x7ff)),
                1 => code.push(0xd100 | (back & 0xff)),
                2 => code.extend([0xf000,0xf802]),
                3 => code.push(0xe023),
                4 => code.push(0x4770),
                5 => code.push(0x47f0),
                _ => code.extend([0xf240,0x0123]),
            }
            let block = Block::build::<TestProfile>(0x1000, &bytes(&code));
            let mut state = alu_state(r, flags);
            state.set_lr(target);
            if flags & 1 != 0 {
                state.set_mode(ExecMode::Handler);
            }
            differential(&block, &state, 40);
        }
    }

    #[test]
    fn uop_boundaries() {
        let check = |code: &[u16], state: &CpuState<TestProfile>| {
            let block = Block::build::<TestProfile>(0x1002, &bytes(code));
            assert_eq!(block.byte_len(), code.len() * 2);
            differential(&block, state, 40);
        };
        for flags in [0, u32::MAX] {
            let mut state = alu_state([0x8000_0001; 16], flags);
            for amount in [0, 1, 31, 32, 33, 255] {
                state.r[1] = amount;
                for hw in (0xfa00..=0xfa70).step_by(0x10) {
                    check(&[hw, 0xf201], &state);
                }
                for hw in [0x4088, 0x40c8, 0x4108, 0x41c8] {
                    check(&[hw], &state);
                }
            }
            for imm in [0x0042, 0x3142, 0x4000, 0x5081] {
                check(&[0xf05f, imm], &state);
            }
            check(&[0xbf00, 0xf20f, 0x0017, 0xf2af, 0x0112], &state);
            check(&[0xf000, 0xb800, 0xf000, 0x8000, 0xe7fa], &state);
            check(&[0xf7ff, 0xfffe], &state);
            check(&[0x4680, 0x4488, 0x45c0, 0xf000, 0xf802], &state);
            check(&[0x3001, 0xf240, 0x0123, 0xe7fb], &state);
            for value in [0, 1] {
                state.r[0] = value;
                for cb in [0xb100, 0xb900] {
                    check(&[cb], &state);
                    check(&[cb, 0x3101, 0x3201, 0xe7fb], &state);
                }
            }
        }
    }

    #[test]
    fn uop_it_flags_and_entry_phases() {
        for code in [
            &[0xbf08, 0x2001, 0xe7fc][..],
            &[0xbf0c, 0x3101, 0x3a01, 0xe7fb],
            &[0xbf04, 0x2801, 0x3101, 0xe7fb],
            &[0xbf02, 0x4008, 0x0049, 0x3a01, 0xe7fa],
            &[0xbf0b, 0x2001, 0x3101, 0x3a01, 0x2801, 0xe7f9],
            &[0xbf04, 0xf111, 0x0101, 0x3201, 0xe7fa],
            &[0xbf1c, 0xf05f, 0x0100, 0x3201, 0xe7fa],
            &[0xb900, 0x3201, 0xbf18, 0x3101, 0xe7fa],
            &[0xbf08, 0xb081, 0x4770],
        ] {
            let block = Block::build::<TestProfile>(RAM, &bytes(code));
            assert_eq!(block.byte_len(), 2 * code.len());
            assert!(block.lowered(), "{code:x?}");
            for z in [false, true] {
                let mut state = CpuState::default();
                state.apsr.z = z;
                state.set_sp_main(0x1180);
                state.msplim = 0x1180;
                state.set_lr(0xffff_fff9);
                differential(&block, &state, 40);
            }
        }
    }

    #[test]
    fn uop_it_memory_stops() {
        let block = memory_block(RAM, &[0xbf02, 0xcc03, 0x6028, 0x3101, 0xe7fa]);
        for addr in [0x1100, 0x1101, 0x4000_0000] {
            for z in [false, true] {
                let mut state = CpuState::default();
                state.apsr.z = z;
                state.r[4] = addr;
                state.r[5] = RAM;
                mixed_differential(&block, &state, 40);
                let (s, n, stop, _) = mixed_run(&block, &state, 0, 4, None, false);
                if !z {
                    assert_eq!((n, stop), (4, Stop::Budget));
                } else if addr == 0x1100 {
                    assert_eq!((s.it_state, n, stop), (8, 3, Stop::CodeWritten));
                } else {
                    assert_eq!((s.it_state, n), (2, 1));
                    assert!(matches!(
                        (addr, stop),
                        (0x1101, Stop::Fault(_)) | (0x4000_0000, Stop::Declined)
                    ));
                }
            }
        }
    }

    #[test]
    fn uop_it_vfp_and_fp_loop() {
        let block = memory_block(RAM, &[0xbf04, 0xee31, 0x0a02, 0x3101]);
        let mut state = CpuState::default();
        for z in [false, true] {
            state.apsr.z = z;
            mixed_differential(&block, &state, 40);
            let (s, n, stop, _) = mixed_run(&block, &state, 0, 40, None, false);
            assert_eq!(
                (s.it_state, n, stop),
                if z {
                    (4, 1, Stop::FpNotReady)
                } else {
                    (0, 3, Stop::Ended)
                }
            );
        }
        let block = memory_block(
            RAM,
            &[
                0xecb0, 0x7a01, 0xeef0, 0x7a46, 0xeee7, 0x7a07, 0xeef4, 0x7ae6, 0xeef1, 0xfa10,
                0xbfc8, 0xee77, 0x7ae6, 0x4298, 0xed40, 0x7a01, 0xd1ee,
            ],
        );
        assert!(block.self_loop());
        state.r[0] = 0x1100;
        state.r[3] = 0x1110;
        state.s[13] = 1.0f32.to_bits();
        mixed_differential(&block, &state, 40);
    }

    #[test]
    fn uop_fallback_is_whole_block() {
        for tail in [
            &[0xbf08, 0xfbb1, 0xf2f0][..], // predicated UDIV
            &[0xb900, 0xbf08, 0x3101],     // CBNZ bypasses IT
            &[0xf851, 0x0e04],             // LDRT
            &[0xf841, 0x0e04],             // STRT
            &[0x6808, 0xfbb1, 0xf2f0],     // load and UDIV
            &[0xfbb1, 0xf2f0, 0x4770],     // UDIV and BX LR
            &[0x4678],                     // MOV from PC
            &[0xfbb1, 0xf2f0],             // UDIV
            &[0xfb91, 0xf2f0],             // SDIV
            &[0xea81, 0x020f],             // EOR with PC
        ] {
            let mut code = vec![0x3001];
            code.extend(tail);
            let block = Block::build::<TestProfile>(0x1000, &bytes(&code));
            assert_eq!(block.byte_len(), 2 * code.len(), "{code:x?}");
            assert!(!block.lowered, "{code:x?}");
        }
    }

    fn bytes(code: &[u16]) -> Vec<u8> {
        code.iter().flat_map(|hw| hw.to_le_bytes()).collect()
    }

    fn check<P: MainlineProfile>(pc: u32, code: &[u16]) {
        let mut live = bytes(code);
        let block = Block::build::<P>(pc, &live);
        let mut pos = 0;
        let mut ended = false;
        for (i, entry) in block.instructions().iter().enumerate() {
            assert!(!ended);
            let hw = code[pos];
            let second = is_32bit_prefix(hw).then(|| code[pos + 1]);
            assert_eq!(entry.insn, decode_for::<P>(hw, second).unwrap());
            assert_eq!(entry.width, if second.is_some() { 4 } else { 2 });
            let addr = pc.wrapping_add(2 * pos as u32);
            if let Some(target) = terminator_target(addr, &entry.insn) {
                ended = i + 1 == block.instructions().len();
                if ended {
                    assert_eq!(block.end(), BlockEnd::Direct(target));
                } else {
                    assert!(target > addr && !matches!(entry.insn, DecodedInsn::Bl { .. }));
                    assert_eq!(block.entry_index(target), Some(entry.target_index as usize));
                }
            } else if indirect_end(&entry.insn, InsnFlags::of(&entry.insn)) {
                ended = true;
                assert_eq!(block.end(), BlockEnd::Indirect);
            } else if let DecodedInsn::It { mask, .. } = entry.insn {
                let n = 4 - mask.trailing_zeros() as usize;
                for covered in &block.instructions()[i + 1..=i + n] {
                    assert!(block_body(&covered.insn, InsnFlags::of(&covered.insn)));
                }
            } else {
                assert!(block_body(&entry.insn, InsnFlags::of(&entry.insn)));
            }
            pos += entry.width as usize / 2;
        }
        if !ended {
            assert_eq!(block.end(), BlockEnd::Fallthrough);
        }
        assert_eq!(block.runnable(), pos != 0);
        assert_eq!(block.byte_len(), pos * 2);
        assert!(block.instructions().len() <= MAX_BLOCK_INSNS);
        if !ended && block.instructions().len() < MAX_BLOCK_INSNS && pos < code.len() {
            let hw = code[pos];
            let second = code.get(pos + 1).copied().filter(|_| is_32bit_prefix(hw));
            if let Ok(next) = decode_for::<P>(hw, second) {
                assert!(!block_body(&next, InsnFlags::of(&next)));
                assert!(terminator_target(pc.wrapping_add(2 * pos as u32), &next).is_none());
                assert!(!indirect_end(&next, InsnFlags::of(&next)));
            }
        }
        assert!(block.matches(&live));
        let checked = block.checked_len as usize;
        assert!(block.matches(&live[..checked]));
        for i in 0..checked {
            live[i] ^= 1;
            assert!(!block.matches(&live), "byte {i}");
            live[i] ^= 1;
        }
    }

    #[test]
    fn validation_masks_padding_and_requires_every_admitted_byte() {
        for code in [
            vec![0x3a01, 0xd1fd],
            vec![0x3401; 4],
            vec![0x3401; 5],
            vec![0x3401; 8],
            [0xf240, 0x1234].repeat(16),
        ] {
            let mut live = bytes(&code);
            let len = live.len();
            let block = Block::build::<TestProfile>(0, &live);
            assert_eq!(block.byte_len(), len);
            assert_eq!(block.validation_len() as usize, len.next_multiple_of(8));
            live.resize(len.next_multiple_of(8), 0xff);
            assert!(!block.matches(&live[..len - 1]));
            for end in len..=live.len() {
                if block.window_cut && end > len {
                    assert!(!block.matches(&live[..end]));
                    continue;
                }
                assert!(block.matches(&live[..end]));
                for i in 0..len {
                    live[i] ^= 0x80;
                    assert!(!block.matches(&live[..end]));
                    live[i] ^= 0x80;
                }
            }
        }
    }

    #[test]
    fn mixed_widths_through_first_branch() {
        let code = [
            0x3001, 0x2102, 0xea81, 0x0203, 0x4348, 0xfa21, 0xf203, 0xf240, 0x1234, 0xd1f5, 0xbf00,
        ];
        let mut live = bytes(&code);
        let block = Block::build::<TestProfile>(0x1000, &live);
        assert_eq!(block.byte_len(), 20);
        assert_eq!(
            block
                .instructions()
                .iter()
                .map(|i| i.width)
                .collect::<Vec<_>>(),
            [2, 2, 4, 2, 4, 4, 2]
        );
        assert!(!block.matches(&live[..19]));
        live[20] ^= 1;
        assert!(block.matches(&live));
        check::<TestProfile>(0x1000, &code);
        check::<CortexM3>(0x1000, &code);
        check::<CortexM4F>(0x1000, &code);
    }

    #[test]
    fn extend_and_add_requires_dsp_extension() {
        let live = bytes(&[0xfa41, 0xf082]);
        assert_eq!(Block::build::<CortexM3>(0, &live).byte_len(), 0);
        assert_eq!(Block::build::<CortexM4F>(0, &live).byte_len(), 4);
        assert_eq!(Block::build::<TestProfile>(0, &live).byte_len(), 4);
    }

    #[test]
    fn self_loop_classification_uses_the_whole_admitted_body() {
        for (code, mixed) in [
            (&[0x3a01, 0xd1fd, 0x6808][..], false), // load after terminator
            (&[0x3401, 0x6808, 0xe7fc], true),
            (&[0x3401, 0xee30, 0x0a00, 0xe7fb], true),
            (&[0x6808, 0xee30, 0x0a00, 0xe7fb], true),
        ] {
            let block = Block::build::<TestProfile>(0x1000, &bytes(code));
            assert!(block.self_loop());
            assert_eq!(block.mixed(), mixed, "{code:x?}");
        }
    }

    #[test]
    fn vfp_stores_require_code_overlap_checks() {
        for (op, operand) in [(0xed81, 0x0a00), (0xed81, 0x0b00), (0xec81, 0x0a02)] {
            let code = [0x3401, op, operand, 0xe7fb];
            let block = Block::build::<TestProfile>(0x1000, &bytes(&code));
            assert!(block.self_loop() && block.mixed(), "{code:x?}");
            let flags = InsnFlags::from_bits(block.instructions()[1].flags);
            assert!(flags.has(InsnFlags::MEM), "{code:x?}");
        }
    }

    #[test]
    fn plain_bus_declines_mixed_block_before_alu_prefix() {
        let mut state = CpuState::<TestProfile>::default();
        state.set_pc(0x1000);
        let block = Block::build::<TestProfile>(state.pc(), &bytes(&[0x3401, 0x6808, 0xe7fc]));
        assert!(block.self_loop() && block.mixed());
        let run = execute_block::<false, _, _, _>(
            &mut state,
            &mut MockBus::new(0x1000, 16),
            &(),
            &mut (),
            &block,
            0,
            8,
            &mut FusedState::new(),
        );
        assert_eq!(run.retired, 0);
        assert!(matches!(run.stop, BlockStop::Declined));
        assert_eq!(state.pc(), 0x1000);
        assert_eq!(state.r[4], 0);
    }

    #[test]
    fn memory_and_ready_fp_encodings_fall_through() {
        for code in [
            &[0x6800][..],
            &[0x9001],
            &[0x9801],
            &[0xc978],
            &[0xc078],
            &[0xe8b1, 0x0030],
            &[0xe8a1, 0x0030],
            &[0xe9df, 0x2300],
            &[0xe9c1, 0x2300],
            &[0xf8d1, 0x0000],
            &[0xee30, 0x0a00],
            &[0xecb3, 0x7a01],
            &[0xeca3, 0x7a01],
            &[0xeef1, 0xfa10],
        ] {
            let live = bytes(code);
            assert_eq!(
                Block::build::<TestProfile>(0, &live).byte_len(),
                live.len(),
                "{code:x?}"
            );
        }
    }

    #[test]
    fn stack_bodies_and_indirect_ends() {
        for code in [
            &[0xb401][..],
            &[0xb570],
            &[0xbc70],
            &[0xe92d, 0x47f0],
            &[0xe8bd, 0x47f0],
        ] {
            let block = Block::build::<TestProfile>(0, &bytes(code));
            assert!(block.mixed(), "{code:x?}");
            assert_eq!(block.byte_len(), code.len() * 2);
            assert_eq!(block.end(), BlockEnd::Fallthrough);
        }
        for code in [
            &[0x4770][..],
            &[0x4798],
            &[0xbd00],
            &[0xbd70],
            &[0xe8bd, 0x87f0],
            &[0xe8b1, 0x8001],
            &[0xe93d, 0x8030],
        ] {
            let mut stream = vec![0xbf00; MAX_BLOCK_INSNS - 1];
            stream.extend_from_slice(code);
            for input in [code, &stream] {
                let mut live = bytes(input);
                live.extend([0xfe, 0xe7]);
                let block = Block::build::<TestProfile>(0, &live);
                assert_eq!(block.byte_len(), input.len() * 2);
                assert_eq!(block.end(), BlockEnd::Indirect);
                assert_eq!(block.mixed(), code[0] >= 0xb000);
                assert!(!block.self_loop());
            }
        }
    }

    #[test]
    fn excluded_instructions_leave_only_the_prefix() {
        for first in [
            0x4778, 0x47f8, 0x4704, 0x4784, 0x4687, 0x4487, 0x4685, 0xb672, 0xbf30, 0xbf10, 0xde00,
        ] {
            let live = bytes(&[0xbf00, first, 0xbf00]);
            assert_eq!(
                Block::build::<TestProfile>(0, &live).byte_len(),
                2,
                "{first:x}"
            );
            assert!(
                Block::build::<TestProfile>(2, &live[2..])
                    .instructions()
                    .is_empty()
            );
        }
        for pair in [
            [0xf84d, 0x0f04], // STR.W with SP writeback
            [0xe9ed, 0x2302], // STRD with SP writeback
            [0xed2d, 0x0a02], // VPUSH
            [0xee10, 0xda10], // VMOV SP, S0
            [0xec51, 0xda10], // VMOV SP, R1, S0, S1
            [0xe8b1, 0x8002], // writeback with base in list
            [0xe8bd, 0x2030], // SP in list
            [0xe92d, 0x2030],
            [0xe8ad, 0x0030],
            [0xe93d, 0xa030], // SP in list
            [0xe97f, 0xe97f], // SG
            [0xf8d1, 0xd000], // LDR.W SP
            [0xe851, 0x0f00], // LDREX
            [0xf3bf, 0x8f4f],
            [0xf3bf, 0x8f5f],
            [0xf3bf, 0x8f6f],
            [0xf890, 0xf000],
            [0xfa81, 0xf002],
        ] {
            let live = bytes(&[0xbf00, pair[0], pair[1]]);
            assert_eq!(
                Block::build::<TestProfile>(0, &live).byte_len(),
                2,
                "{pair:x?}"
            );
        }
    }

    #[test]
    fn capacity_and_partial_halfwords() {
        let code = [0xf240, 0x1234].repeat(17);
        let live = bytes(&code);
        assert_eq!(Block::build::<TestProfile>(0, &live).byte_len(), 64);
        check::<TestProfile>(0, &code);
        for n in 0..8 {
            assert_eq!(
                Block::build::<TestProfile>(0, &live[..n]).byte_len(),
                n / 4 * 4
            );
        }
    }

    #[test]
    fn scale_loop_skips_a_wide_subtraction() {
        let code = [
            0xecb0, 0x7a01, 0xeef5, 0x7a00, 0xeee7, 0x7a00, 0xeef4, 0x7ae6, 0xeef1, 0xfa10, 0xdd01,
            0xee77, 0x7ae5, 0x4298, 0xed40, 0x7a01, 0xd1ee,
        ];
        let block = Block::build::<TestProfile>(0x2000_0030, &bytes(&code));
        assert!(block.self_loop() && block.mixed());
        assert_eq!(block.instructions().len(), 10);
        assert_eq!(block.instructions()[5].target_index, 7);
        check::<TestProfile>(0x2000_0030, &code);
    }

    #[test]
    fn complete_it_groups_admit_wide_and_narrow_bodies() {
        let scale = [
            0xecb0, 0x7a01, 0xeef0, 0x7a46, 0xeee7, 0x7a00, 0xeef4, 0x7ae6, 0xeef1, 0xfa10, 0xbfc8,
            0xee77, 0x7ae5, 0x4298, 0xed40, 0x7a01, 0xd1ee,
        ];
        let ittee = [0xbf07, 0x3001, 0x2102, 0x3201, 0x2300, 0xe7f9];
        for (code, count, mixed) in [(&scale[..], 10, true), (&ittee[..], 6, false)] {
            let block = Block::build::<TestProfile>(0x2000_0034, &bytes(code));
            assert!(block.self_loop());
            assert_eq!(block.mixed(), mixed);
            assert_eq!(block.instructions().len(), count);
            check::<TestProfile>(0x2000_0034, code);
        }
    }

    #[test]
    fn incomplete_it_groups_reject_the_it_and_validate_the_suffix() {
        for tail in [
            &[0xbf08, 0xe7fc][..],
            &[0xbf08, 0xd100],
            &[0xbf08, 0xbf08],
            &[0xbf08, 0xbd01],
            &[0xbf04, 0x6808, 0xe7fb],
            &[0xbf07, 0x3001, 0x3101, 0x3201],
        ] {
            let code = [&[0x3401][..], tail].concat();
            let block = Block::build::<TestProfile>(0, &bytes(&code));
            assert_eq!(block.byte_len(), 2);
            assert!(!block.self_loop() && !block.mixed());
            assert_eq!(block.checked_len as usize, code.len() * 2);
            check::<TestProfile>(0, &code);
        }
        let mut code = [0x3401; MAX_BLOCK_INSNS + 1];
        code[MAX_BLOCK_INSNS - 2] = 0xbf04;
        assert_eq!(
            Block::build::<TestProfile>(0, &bytes(&code)).byte_len(),
            2 * (MAX_BLOCK_INSNS - 2)
        );
    }

    #[test]
    fn internal_branches_can_target_the_back_edge() {
        for code in [
            &[0xd100, 0x3001, 0xe7fc][..],
            &[0xe000, 0x3001, 0xe7fc],
            &[0xb100, 0x3001, 0xe7fc],
            &[0xb900, 0x3001, 0xe7fc],
            &[0xf000, 0x8001, 0x3001, 0xe7fb],
            &[0xf000, 0xb801, 0x3001, 0xe7fb],
        ] {
            let block = Block::build::<TestProfile>(0, &bytes(code));
            assert!(block.self_loop() && !block.mixed(), "{code:x?}");
            assert_eq!(block.instructions()[0].target_index, 2);
            check::<TestProfile>(0, code);
        }
        let bl = Block::build::<TestProfile>(0, &bytes(&[0xf000, 0xf801, 0x3001, 0xe7fb]));
        assert_eq!(bl.byte_len(), 4);
        assert!(!bl.self_loop());
    }

    #[test]
    fn nested_and_crossing_branches_resolve_in_the_final_prefix() {
        let code = [0xd103, 0xd100, 0xd102, 0x3001, 0x3101, 0x3201, 0xe7f8];
        let block = Block::build::<TestProfile>(0, &bytes(&code));
        assert!(block.self_loop());
        for (i, target) in [5, 3, 6].into_iter().enumerate() {
            assert_eq!(block.instructions()[i].target_index, target);
        }
        check::<TestProfile>(0, &code);
    }

    #[test]
    fn truncation_preserves_all_examined_bytes() {
        for code in [
            &[0xd100, 0xf240, 0x0123, 0xe7fb][..],
            &[0xd101, 0x6808, 0xe7fc],
            // Truncating at the second branch also removes the first target.
            &[0xd100, 0xd107, 0x6808, 0xe7fb],
            &[0xd100, 0x6808, 0xbf08],
            &[0xd100, 0x6808],
        ] {
            let block = Block::build::<TestProfile>(0, &bytes(code));
            assert_eq!(block.byte_len(), 2);
            assert_eq!(block.instructions().len(), 1);
            assert!(!block.self_loop() && !block.mixed());
            assert_eq!(block.checked_len as usize, code.len() * 2);
            check::<TestProfile>(0, code);
        }
        let full = bytes(&[0xd100, 0x6808, 0xe7fc]);
        let mut cache = BlockCache::<TestProfile>::default();
        assert!(!cache.validated(0, &full[..4]).self_loop());
        assert!(cache.validated(0, &full).self_loop());
    }

    #[test]
    fn direct_targets_use_the_branch_address_and_wrapping_offsets() {
        for pair in [
            [0xd100, 0],
            [0xe000, 0],
            [0xb100, 0],
            [0xb900, 0],
            [0xf000, 0x8000],
            [0xf000, 0xb800],
            [0xf000, 0xf800],
        ] {
            let live = bytes(&[0xbf00, pair[0], pair[1], 0xbf00]);
            let len = if pair[1] == 0xf800 { 6 } else { 8 };
            assert_eq!(
                Block::build::<TestProfile>(0xefff_fff8, &live).byte_len(),
                len
            );
            assert_eq!(
                Block::build::<TestProfile>(0xefff_fffa, &live).byte_len(),
                2
            );
        }
        assert_eq!(
            Block::build::<TestProfile>(0, &bytes(&[0xe7fd])).byte_len(),
            0
        );
    }

    #[test]
    fn loop_head_hint_requires_a_nearby_backward_target() {
        let hint =
            |code: &[u16]| Block::build::<TestProfile>(0x1004, &bytes(code)).loop_head_hint();
        assert_eq!(hint(&[0x3801, 0xd1fb]), Some(0x1000));
        assert_eq!(hint(&[0xf240, 0x0123, 0xe7fa]), Some(0x1000));
        for code in [
            &[0xe000][..],
            &[0xe7fe],
            &[0x3801, 0x4770],
            &[0xe7de],
            &[0xe7dd],
        ] {
            assert_eq!(hint(code), None);
        }
    }

    #[test]
    fn chain_entry_reuses_probe_and_head_but_no_previous_stamps() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0x3401, 0xd1fd]);
        cache.begin_chain();
        cache.chain_block(0x40, || Some(&live)).unwrap();
        let head = cache
            .validated(0x1002, &live[2..])
            .loop_head_hint()
            .unwrap();
        assert!(cache.validated(head, &live).self_loop());

        cache.begin_chain_with_entry(0x1002, head);
        assert!(cache.chain_block(0x1002, || None).unwrap().1);
        assert!(cache.chain_block(head, || None).unwrap().1);
        assert!(cache.chain_block(0x40, || None).is_none());

        cache.begin_chain();
        assert!(cache.chain_block(head, || None).is_none());
        assert!(!cache.validated(head, &bytes(&[0xde00])).runnable());
        cache.begin_chain_with_entry(0x1002, head);
        assert!(cache.chain_block(head, || None).is_none());
    }

    #[test]
    fn rejected_successor_never_receives_a_chain_stamp() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0xe7fe]);
        cache.begin_chain();
        cache.chain_block(0, || Some(&live)).unwrap();
        cache.begin_chain();
        assert!(cache.chain_block_if(0, || Some(&live), |_| false).is_none());
        assert!(cache.chain_block(0, || None).is_none());
    }

    #[test]
    fn chain_stamp_reuses_only_the_same_tag_and_epoch() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0xe7fe]);
        cache.begin_chain();
        assert!(!cache.chain_block(0, || Some(&live)).unwrap().1);
        assert!(
            cache
                .chain_block(0, || panic!("redundant fetch"))
                .unwrap()
                .1
        );
        cache.begin_chain();
        assert!(cache.chain_block(0, || None).is_none());
        let changed = bytes(&[0x3401]);
        let (block, reused) = cache.chain_block(0, || Some(&changed)).unwrap();
        assert!(!reused && block.matches(&changed));
        let alias = 2 * SLOTS as u32;
        assert!(!cache.chain_block(alias, || Some(&live)).unwrap().1);
        assert!(cache.chain_block(0, || None).is_none());
    }

    #[test]
    fn chain_epoch_wrap_discards_old_stamps() {
        let mut cache = BlockCache::<TestProfile> {
            epoch: u32::MAX,
            ..Default::default()
        };
        cache.begin_chain();
        cache.chain_block(0, || Some(&[0xfe, 0xe7])).unwrap();
        cache.epoch = u32::MAX;
        cache.begin_chain();
        assert_eq!(cache.epoch, 1);
        assert!(cache.chain_block(0, || None).is_none());
    }

    #[test]
    fn chain_negative_hit_always_checks_live_bytes() {
        let mut cache = BlockCache::<TestProfile>::default();
        cache.begin_chain();
        assert!(cache.chain_block(0, || Some(&[0, 0xde])).is_none());
        let (block, reused) = cache.chain_block(0, || Some(&[0xfe, 0xe7])).unwrap();
        assert!(!reused && block.self_loop());
    }

    #[test]
    fn cache_hits_still_require_validation_and_aliases_replace() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0xbf00]);
        assert!(cache.lookup(0).is_none());
        cache.fill(0, &live);
        assert!(cache.lookup(0).unwrap().matches(&live));
        assert!(!cache.lookup(0).unwrap().matches(&[0, 0]));
        let alias = 2 * 1024;
        assert!(cache.lookup(alias).is_none());
        cache.fill(alias, &bytes(&[0xde00]));
        assert!(cache.lookup(alias).unwrap().instructions().is_empty());
        assert!(cache.lookup(0).is_none());
        cache.fill(alias, &bytes(&[0xe7fe]));
        assert!(cache.lookup(alias).unwrap().self_loop());
    }

    #[test]
    fn idle_spin_retires_the_entire_budget() {
        for code in [&[0xe7fe][..], &[0xf7ff, 0xbffe]] {
            let block = Block::build::<TestProfile>(RAM, &bytes(code));
            assert!(matches!(block.fast_loop, Some(FastLoop::IdleSpin)));
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(RAM);
            state.set_lr(0x1235);
            state.apsr.z = true;
            let before = state.clone();
            for budget in [1, 2, u64::MAX] {
                let run = execute_block::<false, _, _, _>(
                    &mut state,
                    &mut MockBus::new(RAM, 16),
                    &(),
                    &mut (),
                    &block,
                    0,
                    budget,
                    &mut FusedState::new(),
                );
                assert!(matches!(run.stop, BlockStop::Budget));
                assert_eq!(run.retired, budget);
                assert_eq!(state.reg, before.reg);
            }
            let cache = stamped(&[(RAM, &[0x3001, 0x3101]), (RAM + 4, code)]);
            assert_eq!(compare_chain(&cache, &before), (RAM + 4, 2, Stop::Ended));
            assert_eq!(
                compare_chain_from(&cache, &before, RAM + 4),
                (RAM + 4, 80, Stop::Budget)
            );
        }
        for code in [
            &[0xd1fe][..],
            &[0xf7ff, 0xfffe],
            &[0x3001, 0xe7fd],
            &[0xbf08, 0xe7fd],
        ] {
            assert!(!matches!(
                Block::build::<TestProfile>(RAM, &bytes(code)).fast_loop,
                Some(FastLoop::IdleSpin)
            ));
        }
    }

    #[test]
    fn only_direct_branches_to_the_first_instruction_are_self_loops() {
        for code in [&[0xe7fe][..], &[0xd1fe], &[0x3801, 0xd1fd]] {
            assert!(Block::build::<TestProfile>(0x1000, &bytes(code)).self_loop());
        }
        for code in [
            &[0x3801, 0x3801][..],
            &[0x3801, 0xe7fe],
            &[0x3801, 0xe7fc],
            &[0xb100],
            &[0xb900],
            &[0xde00, 0xe7fd],
        ] {
            assert!(!Block::build::<TestProfile>(0x1000, &bytes(code)).self_loop());
        }
    }

    #[test]
    fn window_cut_entries_fail_on_a_grown_window() {
        // ADDS, then the first halfword of MOVW cut by the window; ADDS cut before B.
        for (cut, full) in [
            (
                &[0x3001u16, 0xf240][..],
                &[0x3001u16, 0xf240, 0x0123, 0xe7fb][..],
            ),
            (&[0x3001], &[0x3001, 0xe7fd]),
        ] {
            let block = Block::build::<TestProfile>(0x1000, &bytes(cut));
            assert!(!block.self_loop());
            assert!(block.matches(&bytes(cut)));
            assert!(!block.matches(&bytes(full)));
            assert!(Block::build::<TestProfile>(0x1000, &bytes(full)).self_loop());
        }
        // A rejected encoding inside the window keeps its entry on a longer window.
        let rejected = Block::build::<TestProfile>(0x1000, &bytes(&[0x3001, 0xde00]));
        assert!(rejected.matches(&bytes(&[0x3001, 0xde00, 0xe7fc])));
    }

    #[test]
    fn passes_repeat_only_when_the_pc_returns_to_the_head() {
        let mut conditional = [0x3401; MAX_BLOCK_INSNS];
        conditional[15] = 0xd100; // BNE beyond the cap
        for (code, end, count, next) in [
            (&[0x3401, 0x4770][..], BlockEnd::Indirect, 64, 0x1000),
            (&[0x3401, 0xde00], BlockEnd::Fallthrough, 1, 0x1002),
            (&[0x3401, 0xf240], BlockEnd::Fallthrough, 1, 0x1002),
            (&[0x3401; 17], BlockEnd::Fallthrough, 16, 0x1020),
            (&conditional, BlockEnd::Direct(0x1022), 16, 0x1022),
            (&[0xe000], BlockEnd::Direct(0x1004), 1, 0x1004),
            (&[0xe7fd], BlockEnd::Direct(0x0ffe), 1, 0x0ffe),
            (&[0xf000, 0xf801], BlockEnd::Direct(0x1006), 1, 0x1006),
        ] {
            let block = Block::build::<TestProfile>(0x1000, &bytes(code));
            assert!(block.runnable() && !block.self_loop());
            assert_eq!(block.end(), end);
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(0x1000);
            state.set_lr(0x1001);
            let run = execute_passes::<false, true, _, _, _>(
                &mut state,
                &mut MockBus::new(0x1000, 64),
                &(),
                &mut (),
                &block,
                0,
                64,
                &mut FusedState::new(),
            );
            assert_eq!(run.retired, count);
            if next == 0x1000 {
                assert!(matches!(run.stop, BlockStop::Budget));
                assert_eq!(state.r[4], 32);
            } else {
                assert!(matches!(run.stop, BlockStop::Ended));
            }
            assert_eq!(state.pc(), next);
        }
        conditional[15] = 0xd1ef;
        let block = Block::build::<TestProfile>(0x1000, &bytes(&conditional));
        assert_eq!(block.end(), BlockEnd::Direct(0x1000));
        assert!(block.self_loop());
        assert!(Block::build::<TestProfile>(0, &bytes(&[0x4770])).runnable());
    }

    const RAM: u32 = 0x1000;
    const SIZE: usize = 512;

    struct TestBlockBus {
        ram: MockBus,
        code: std::ops::Range<u32>,
        declined: std::cell::Cell<bool>,
        code_written: bool,
        forbid_transfer: bool,
        fast_reads: usize,
    }

    impl Default for TestBlockBus {
        fn default() -> Self {
            let mut ram = MockBus::new(RAM, SIZE);
            ram.load(
                RAM,
                &std::array::from_fn::<_, SIZE, _>(|i| (i as u8).wrapping_mul(37)),
            );
            Self {
                ram,
                code: RAM..RAM + 2,
                declined: false.into(),
                code_written: false,
                forbid_transfer: false,
                fast_reads: 0,
            }
        }
    }

    impl TestBlockBus {
        fn check(&self, address: u32, len: u32) -> Result<(), BusError> {
            if address.wrapping_sub(RAM) <= SIZE as u32 - len {
                return Ok(());
            }
            self.declined.set(true);
            Err(BusError::Unmapped { address })
        }
    }

    impl BlockMemory<()> for TestBlockBus {
        fn declined(&self) -> bool {
            self.declined.get()
        }
        fn code_written(&self) -> bool {
            self.code_written
        }
    }

    macro_rules! scalar {
        ($read:ident, $write:ident, $ty:ty) => {
            fn $read(&mut self, ctx: &(), addr: u32) -> Result<$ty, BusError> {
                self.check(addr, size_of::<$ty>() as u32)?;
                self.ram.$read(ctx, addr)
            }
            fn $write(&mut self, ctx: &(), addr: u32, value: $ty) -> Result<(), BusError> {
                let len = size_of::<$ty>() as u32;
                self.check(addr, len)?;
                self.ram.$write(ctx, addr, value)?;
                self.code_written |= addr < self.code.end && self.code.start < addr + len;
                Ok(())
            }
        };
    }

    impl BusAccessor<()> for TestBlockBus {
        scalar!(read8, write8, u8);
        scalar!(read16, write16, u16);
        scalar!(read32, write32, u32);

        fn read_sysreg32(&mut self, _: &(), _: u32) -> Result<u32, BusError> {
            Ok(0)
        }
        fn probe_unaligned(
            &self,
            _: &(),
            addr: u32,
            width: AccessWidth,
            _: BusAccessKind,
        ) -> Result<(), BusError> {
            self.check(addr, width_bytes(width))
        }
        fn read_words_fast(&mut self, ctx: &(), addr: u32, out: &mut [u32]) -> bool {
            assert!(!self.forbid_transfer, "stack limit must precede fast loads");
            assert!(addr.is_multiple_of(4) && (1..=16).contains(&out.len()));
            if addr.wrapping_sub(RAM) > SIZE as u32 - 4 * out.len() as u32 {
                return false;
            }
            self.fast_reads += 1;
            for (i, word) in out.iter_mut().enumerate() {
                *word = self.read32(ctx, addr + 4 * i as u32).unwrap();
            }
            true
        }
        fn write_words_fast(&mut self, ctx: &(), addr: u32, words: &[u32]) -> bool {
            assert!(
                !self.forbid_transfer,
                "stack limit must precede fast stores"
            );
            assert!(addr.is_multiple_of(4) && (1..=16).contains(&words.len()));
            if addr.wrapping_sub(RAM) > SIZE as u32 - 4 * words.len() as u32 {
                return false;
            }
            for (i, &word) in words.iter().enumerate() {
                self.write32(ctx, addr + 4 * i as u32, word).unwrap();
            }
            true
        }
        fn probe_words(
            &self,
            _: &(),
            addr: u32,
            count: u32,
            _: BusAccessKind,
        ) -> Result<(), BusError> {
            assert!(!self.forbid_transfer, "stack limit must precede preflight");
            self.check(addr, 4 * count)
        }
    }

    #[derive(Debug, PartialEq)]
    enum Stop {
        Budget,
        Ended,
        Declined,
        CodeWritten,
        FpNotReady,
        Exit { pc_before: u32 },
        Fault(CpuError<TestProfile>),
    }

    fn test_stop(stop: BlockStop, fused: &mut FusedState<TestProfile>) -> Stop {
        match stop {
            BlockStop::Exit { pc_before } => Stop::Exit { pc_before },
            BlockStop::Budget => Stop::Budget,
            BlockStop::Ended => Stop::Ended,
            BlockStop::Declined => Stop::Declined,
            BlockStop::CodeWritten => Stop::CodeWritten,
            BlockStop::Fault(outcome) => Stop::Fault(fused.finish(outcome).unwrap_err()),
            BlockStop::FpNotReady => Stop::FpNotReady,
        }
    }

    fn stamped(code: &[(u32, &[u16])]) -> BlockCache<TestProfile> {
        let mut cache = BlockCache::default();
        cache.begin_chain();
        for &(pc, insns) in code {
            let live = bytes(insns);
            let (block, reused) = cache.chain_block(pc, || Some(&live)).unwrap();
            assert!(!reused);
            assert_eq!(block.byte_len(), live.len());
        }
        cache
    }

    fn reference_chain<'a>(
        cache: &'a BlockCache<TestProfile>,
        mut block: &'a Block,
        state: &mut CpuState<TestProfile>,
        bus: &mut TestBlockBus,
        mut start: usize,
        budget: u64,
        fused: &mut FusedState<TestProfile>,
    ) -> BlockRun {
        let mut retired = 0;
        loop {
            let remaining = budget - retired;
            let mut reference = block.clone();
            reference.set_lowered(false);
            let run = if block.mixed() {
                execute_block::<true, _, _, _>(
                    state,
                    bus,
                    &(),
                    &mut (),
                    &reference,
                    start,
                    remaining,
                    fused,
                )
            } else {
                execute_block::<false, _, _, _>(
                    state,
                    bus,
                    &(),
                    &mut (),
                    &reference,
                    start,
                    remaining,
                    fused,
                )
            };
            retired += run.retired;
            if block.fast_loop.is_some()
                || block.it_before[start] != 0
                || !matches!(run.stop, BlockStop::Ended)
                || state.it_state != 0
                || state.pc() >= 0xf000_0000
            {
                return BlockRun {
                    retired,
                    stop: run.stop,
                };
            }
            let Some(next) = cache.lookup(state.pc()).filter(|b| {
                b.stamp == cache.epoch
                    && b.lowered
                    && b.fast_loop.is_none()
                    && b.has_it() == block.has_it()
            }) else {
                return BlockRun {
                    retired,
                    stop: BlockStop::Ended,
                };
            };
            block = next;
            start = 0;
        }
    }

    fn compare_chain(
        cache: &BlockCache<TestProfile>,
        initial: &CpuState<TestProfile>,
    ) -> (u32, u64, Stop) {
        compare_chain_from(cache, initial, RAM)
    }

    fn compare_chain_from(
        cache: &BlockCache<TestProfile>,
        initial: &CpuState<TestProfile>,
        pc: u32,
    ) -> (u32, u64, Stop) {
        let first = cache.lookup(pc).unwrap();
        assert!(first.lowered);
        let end = cache
            .slots
            .iter()
            .filter(|b| b.stamp == cache.epoch)
            .map(|b| b.code_range().end)
            .max()
            .unwrap();
        let snapshot = |chain, start: usize, budget| {
            let mut state = initial.clone();
            state.set_pc(pc + u32::from(first.entries[start].offset));
            let mut bus = TestBlockBus {
                code: RAM..end,
                ..Default::default()
            };
            let mut fused = FusedState::new();
            let run = if chain {
                execute_lowered_chain(
                    &mut state,
                    &mut bus,
                    &(),
                    &mut (),
                    cache,
                    first,
                    start,
                    budget,
                    &mut fused,
                )
            } else {
                reference_chain(
                    cache, first, &mut state, &mut bus, start, budget, &mut fused,
                )
            };
            (
                state,
                run.retired,
                test_stop(run.stop, &mut fused),
                bus.ram.peek(RAM, SIZE).to_vec(),
                bus.ram.access_log().to_vec(),
            )
        };
        for start in 0..first.instructions().len() {
            for budget in 1..=80 {
                assert_eq!(
                    snapshot(true, start, budget),
                    snapshot(false, start, budget),
                    "start={start} budget={budget}"
                );
            }
        }
        let (state, retired, stop, ..) = snapshot(true, 0, 80);
        (state.pc(), retired, stop)
    }

    #[test]
    fn lowered_chain_stops_at_high_fallthrough() {
        let cache = stamped(&[(0xefff_fffe, &[0x3001]), (0xf000_0000, &[0x3101])]);
        assert_eq!(
            compare_chain_from(&cache, &CpuState::default(), 0xefff_fffe),
            (0xf000_0000, 1, Stop::Ended)
        );
    }

    #[test]
    fn lowered_chain_it_transitions() {
        let state = CpuState::default();
        let it = &[0xbf18, 0x3101][..];
        let plain = &[0x3001, 0x3101][..];
        for (first, second) in [(it, plain), (plain, it)] {
            let cache = stamped(&[(RAM, first), (RAM + 4, second)]);
            assert!(cache.lookup(RAM + 4).unwrap().lowered());
            assert_eq!(compare_chain(&cache, &state), (RAM + 4, 2, Stop::Ended));
        }
        let cache = stamped(&[(RAM, it), (RAM + 4, &[0xbf18, 0x3201, 0xe7fa])]);
        assert_eq!(compare_chain(&cache, &state).2, Stop::Budget);
        let cache = stamped(&[
            (RAM, &[0xbf08, 0x6820]),
            (RAM + 4, &[0xbf18, 0xee31, 0x0a02]),
        ]);
        assert_eq!(
            compare_chain(&cache, &state),
            (RAM + 6, 3, Stop::FpNotReady)
        );
    }

    #[test]
    fn lowered_chain_calls_and_self_loop() {
        let mut state = CpuState::default();
        state.set_sp_main(0x1180);
        for callee in [&[0x3101, 0x4770][..], &[0xb500, 0x3101, 0xbd00]] {
            let cache = stamped(&[
                (RAM, &[0x3001, 0xf000, 0xf81d]), // BL 0x1040
                (0x1040, callee),
                (0x1006, &[0xe7fb]), // B 0x1000
            ]);
            assert_eq!(compare_chain(&cache, &state).2, Stop::Budget);
        }
        let cache = stamped(&[
            (RAM, &[0x3001, 0x2103]),
            (0x1004, &[0x3301, 0x3901, 0xd1fc]), // ADDS keeps this self-loop on the generic path.
            (0x100a, &[0x3201, 0xe7f8]),
        ]);
        assert_eq!(compare_chain(&cache, &state).2, Stop::Budget);
    }

    #[test]
    fn lowered_chain_blx_and_wide_return() {
        let mut state = CpuState::default();
        state.set_sp_main(0x1180);
        state.r[4] = 0x1041;
        state.r[2] = 2;
        let cache = stamped(&[
            (RAM, &[0x3001, 0x47a0]),                    // BLX r4
            (0x1040, &[0xe92d, 0x4010, 0xe8bd, 0x8010]), // Save LR, restore into PC
            (0x1004, &[0x3a01, 0xd1fb]),                 // SUBS, BNE 0x1000
            (0x1008, &[0xe7fa]),
        ]);
        assert_eq!(compare_chain(&cache, &state).2, Stop::Budget);
    }

    #[test]
    fn lowered_chain_requires_current_stamp_and_lowering() {
        let state = CpuState::default();
        let mut cache = stamped(&[(RAM, &[0x3001, 0x3101]), (0x1004, &[0xe7fc])]);
        assert_eq!(compare_chain(&cache, &state).2, Stop::Budget);
        cache.begin_chain_with_entry(RAM, RAM);
        assert_eq!(compare_chain(&cache, &state), (0x1004, 2, Stop::Ended));
        let live = bytes(&[0xe7fe]);
        cache.chain_block(0x1804, || Some(&live)).unwrap();
        assert_eq!(compare_chain(&cache, &state), (0x1004, 2, Stop::Ended));
        let cache = stamped(&[(RAM, &[0x3001, 0x3101]), (0x1004, &[0x4678])]);
        assert!(!cache.lookup(0x1004).unwrap().lowered);
        assert_eq!(compare_chain(&cache, &state), (0x1004, 2, Stop::Ended));
    }

    #[test]
    fn lowered_chain_second_block_stops() {
        let mut state = CpuState::default();
        let cache = stamped(&[(RAM, &[0x3001, 0x3101]), (0x1004, &[0x6020, 0x3201])]);
        state.r[4] = RAM;
        assert_eq!(
            compare_chain(&cache, &state),
            (0x1006, 3, Stop::CodeWritten)
        );
        state.r[4] = 0;
        assert_eq!(compare_chain(&cache, &state), (0x1004, 2, Stop::Declined));
        let cache = stamped(&[(RAM, &[0x3001, 0x3101]), (0x1004, &[0x3201, 0x4770])]);
        state.set_lr(0x1000);
        assert!(matches!(
            compare_chain(&cache, &state),
            (0x1006, 3, Stop::Fault(_))
        ));
        state.set_lr(0xf000_0001);
        assert_eq!(
            compare_chain(&cache, &state),
            (0xf000_0000, 3, Stop::Exit { pc_before: 0x1006 })
        );
    }

    fn mixed_run(
        block: &Block,
        initial: &CpuState<TestProfile>,
        start: usize,
        budget: u64,
        stack_pc: Option<(u32, u32)>,
        fp_ready: bool,
    ) -> (CpuState<TestProfile>, u64, Stop, TestBlockBus) {
        let mut state = initial.clone();
        state.set_pc(block.pc.wrapping_add(block.entries[start].offset.into()));
        let mut bus = TestBlockBus {
            code: block.code_range(),
            ..Default::default()
        };
        if let Some((addr, target)) = stack_pc {
            bus.ram.load(addr, &target.to_le_bytes());
        }
        let mut fused = FusedState::new();
        fused.fp_ready = fp_ready;
        let run = execute_block::<true, _, _, _>(
            &mut state,
            &mut bus,
            &(),
            &mut (),
            block,
            start,
            budget,
            &mut fused,
        );
        assert_eq!(fused.fp_ready, fp_ready);
        let stop = test_stop(run.stop, &mut fused);
        (state, run.retired, stop, bus)
    }

    fn mixed_differential(block: &Block, initial: &CpuState<TestProfile>, max_budget: u64) {
        compare_mixed(block, initial, max_budget, None);
    }

    fn compare_mixed(
        block: &Block,
        initial: &CpuState<TestProfile>,
        max_budget: u64,
        stack_pc: Option<(u32, u32)>,
    ) {
        assert!(block.lowered && block.mixed());
        let vfp = InsnFlags::from_bits(block.body_flags).has(InsnFlags::FAST_VFP);
        let mut reference = block.clone();
        reference.set_lowered(false);
        for &fp_ready in if vfp { &[false, true][..] } else { &[false] } {
            for start in 0..block.instructions().len() {
                for budget in 1..=max_budget {
                    let snapshot = |b: &Block| {
                        let (state, retired, stop, bus) =
                            mixed_run(b, initial, start, budget, stack_pc, fp_ready);
                        (
                            state,
                            retired,
                            stop,
                            bus.ram.peek(RAM, SIZE).to_vec(),
                            bus.ram.access_log().to_vec(),
                        )
                    };
                    assert_eq!(
                        snapshot(block),
                        snapshot(&reference),
                        "start={start} budget={budget} fp_ready={fp_ready} {:?}",
                        block.entries[start].insn
                    );
                }
            }
        }
    }

    const FP_REG_OPS: &[[u16; 2]] = &[
        [0xee31, 0x0a02],
        [0xee31, 0x0a42],
        [0xee21, 0x0a02],
        [0xee81, 0x0a02],
        [0xee01, 0x0a02],
        [0xee01, 0x0a42],
        [0xee11, 0x0a02],
        [0xee11, 0x0a42],
        [0xee21, 0x0a42],
        [0xeea1, 0x0a02],
        [0xeea1, 0x0a42],
        [0xee91, 0x0a02],
        [0xee91, 0x0a42],
        [0xeeb7, 0x0a00],
        [0xeeb0, 0x0a41],
        [0xeeb0, 0x0ac1],
        [0xeeb1, 0x0a41],
        [0xeeb1, 0x0ac1],
        [0xeeb4, 0x0a41],
        [0xeeb4, 0x0ac1],
        [0xeeb5, 0x0ac0],
        [0xeef1, 0xfa10],
        [0xeef1, 0x2a10],
        [0xeee1, 0x2a10],
        [0xeee1, 0xfa10],
        [0xee00, 0x2a10],
        [0xee10, 0x2a10],
        [0xec43, 0x2b10],
        [0xec53, 0x2a10],
        [0xeeb8, 0x0ac1],
        [0xeebc, 0x0ac1],
        [0xeebd, 0x0a41],
        [0xfebc, 0x0ac1],
        [0xeeba, 0x0a41],
        [0xeebf, 0x0ac1],
        [0xeeb2, 0x0a41],
        [0xeeb3, 0x0ac1],
        [0xeeb7, 0x0a41],
        [0xfeba, 0x0a41],
        [0xfe81, 0x0a02],
        [0xfe81, 0x0a42],
        [0xfe31, 0x0a02],
    ];
    const FP_MEM_OPS: &[[u16; 2]] = &[
        [0xed94, 0x0a01],
        [0xed84, 0x0a01],
        [0xed94, 0xfb00],
        [0xed84, 0xfb00],
        [0xed9f, 0x0a10],
        [0xed9f, 0x0b10],
        [0xecb4, 0x0a01],
        [0xeca4, 0x0a01],
        [0xec94, 0x0b05],
        [0xeca4, 0x0b05],
        [0xec8d, 0x0a04],
        [0xec9d, 0x0a04],
        [0xed24, 0x0a04],
        [0xed34, 0x0a04],
    ];

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]
        #[test]
        fn uop_vfp(r in any::<[u32;16]>(), flags: u32, fpscr: u32,
            regs in prop::array::uniform32(prop_oneof![any::<u32>(),prop::sample::select(vec![
                0,0x80000000,1,0x807fffff,0x7f800000,0xff800000,0x7fc00001,0x7f800001])]),
            ops in prop::collection::vec(prop_oneof![
                4 => prop::sample::select(FP_REG_OPS).prop_map(Vec::from),
                2 => prop::sample::select(FP_MEM_OPS).prop_map(Vec::from),
                1 => prop::sample::select(vec![0x3001, 0x2801, 0x6022, 0x6823]).prop_map(|op| vec![op]),
            ], 1..8)) {
            let mut state = alu_state(r, flags);
            state.s = regs;
            state.fpscr = fpscr;
            state.r[4] = RAM + 128;
            state.set_sp_main(RAM + 256);
            for op in FP_REG_OPS.iter().chain(FP_MEM_OPS) {
                mixed_differential(&memory_block(RAM + 2, op), &state, 40);
            }
            let mut code = vec![0x3001, 0x6020, 0xecb4, 0x0a01];
            code.extend(ops.into_iter().flatten());
            code.extend([0xeeb4, 0x0ac1, 0xeef1, 0xfa10, 0xd001, 0xed84, 0x0a00, 0x6821]);
            code.push(0xe800 - code.len() as u16 - 2);
            mixed_differential(&memory_block(RAM, &code), &state, 40);
        }
    }

    #[test]
    fn uop_vfp_stops() {
        assert_eq!(size_of::<Uop>(), 8);
        let mut state = CpuState::default();
        state.set_sp_main(RAM + 256);
        for hi in [0xed2d, 0xecbd] {
            assert!(!Block::build::<TestProfile>(RAM, &bytes(&[hi, 0x0a04])).runnable());
        }
        for addr in [RAM, RAM + 1, RAM + SIZE as u32 - 4, 0x4000_0000] {
            state.r[4] = addr;
            for &[hi, lo] in FP_MEM_OPS {
                mixed_differential(&memory_block(RAM, &[0x3001, hi, lo, 0x3101]), &state, 40);
            }
        }
        mixed_differential(
            &memory_block(RAM, &[0x3001, 0xeee1, 0xfa10, 0xed9f, 0x1b10]),
            &state,
            40,
        );
        let cache = stamped(&[
            (RAM, &[0x3001, 0x3101]),
            (RAM + 4, &[0x3201, 0xee31, 0x0a02]),
        ]);
        assert_eq!(
            compare_chain(&cache, &state),
            (RAM + 6, 3, Stop::FpNotReady)
        );
    }

    const INDIRECT_TARGETS: &[u32] = &[
        0x2001,
        0x2000,
        RAM + 1,
        0xe000_0001,
        0xf000_0001,
        0xffff_fff9,
        0xffff_fffd,
        0xffff_fff1,
        0xffff_ffa0,
        0xffff_ffa1,
        0xfeff_ffff,
    ];

    fn indirect_target() -> impl Strategy<Value = u32> {
        prop_oneof![any::<u32>(), prop::sample::select(INDIRECT_TARGETS)]
    }

    #[test]
    fn uop_indirect_ends() {
        for mode in [ExecMode::Thread, ExecMode::Handler] {
            for &target in INDIRECT_TARGETS {
                let mut state = CpuState::<TestProfile>::default();
                state.set_mode(mode);
                state.set_sp_main(0x1180);
                state.set_lr(target);
                state.r[3] = target;
                state.r[7] = 0x1180;
                state.local_monitor = Some(super::super::state::ExclusiveTag {
                    addr: 0x1180,
                    size: 4,
                });
                for (end, offset) in [
                    (&[0x4770][..], None),
                    (&[0x47f0], None),
                    (&[0x4718], None),
                    (&[0x4798], None),
                    (&[0xbd00], Some(0)),
                    (&[0xbd70], Some(12)),
                    (&[0xe8bd, 0x87f0], Some(28)),
                    (&[0xe8b7, 0x8101], Some(8)), // LDMIA r7!, {r0,r8,pc}
                    (&[0xe897, 0x8101], Some(8)),
                    (&[0xe897, 0x8181], Some(12)), // base in list
                    (&[0xe937, 0x8101], Some(-4)), // LDMDB r7!
                    (&[0xe93d, 0x8030], Some(-4)),
                ] {
                    for prefix in [&[][..], &[0xd100, 0x3001], &[0x9800, 0x3001]] {
                        let code = [prefix, end].concat();
                        let block = Block::build::<TestProfile>(RAM, &bytes(&code));
                        assert_eq!(block.end(), BlockEnd::Indirect);
                        if block.mixed() {
                            compare_mixed(
                                &block,
                                &state,
                                40,
                                offset.map(|n| (0x1180u32.wrapping_add_signed(n), target)),
                            );
                        } else {
                            differential(&block, &state, 40);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn uop_pc_load_fast_and_slow_reads() {
        for (code, span, db) in [
            (&[0xbd70][..], 16, false),
            (&[0xe8bd, 0x87f0], 32, false),
            (&[0xe8b7, 0x8101], 12, false),
            (&[0xe897, 0x8101], 12, false),
            (&[0xe897, 0x8181], 16, false),
            (&[0xe937, 0x8101], 12, true),
        ] {
            let block = memory_block(RAM, code);
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(RAM);
            state.set_sp_main(0x1180);
            state.r[7] = 0x1180;
            let addr = if db { 0x1180 - span } else { 0x1180 };
            for mode in [ExecMode::Thread, ExecMode::Handler] {
                state.set_mode(mode);
                let (after, _, _, bus) =
                    mixed_run(&block, &state, 0, 1, Some((addr + span - 4, 0x2001)), false);
                assert_eq!(after.pc(), 0x2000);
                assert_eq!(bus.fast_reads, 1);
            }

            // MockBus declines even in-range fast reads.
            for target in [0x2001u32, 0x2000] {
                let run = |lowered| {
                    let mut cpu = state.clone();
                    let mut bus = MockBus::new(RAM, SIZE);
                    bus.load(addr, &[0xaa; 32]);
                    bus.load(addr + span - 4, &target.to_le_bytes());
                    let result = if lowered {
                        block.uops[0].execute_memory(&mut cpu, &mut bus, &())
                    } else {
                        execute_hot_body::<true, _, _, _>(
                            &mut cpu,
                            &mut bus,
                            &(),
                            &mut (),
                            &block.entries[0].insn,
                        )
                        .map(|_| ())
                    };
                    (cpu, result, bus.access_log().to_vec())
                };
                assert_eq!(run(true), run(false));
            }
            state.set_sp_main(0x1181);
            state.r[7] = 0x1181;
            assert!(matches!(
                check_memory(code, &state).2,
                Stop::Fault(CpuError::BusError(BusError::Alignment { .. }))
            ));
            state.r[7] = if db { 0x1204 } else { 0x11fc };
            state.set_sp_main(0x11fc);
            let (after, retired, stop, bus) = check_memory(code, &state);
            assert_eq!((after, retired, stop), (state, 0, Stop::Declined));
            assert!(bus.ram.access_log().is_empty());
        }
    }

    fn memory_block(pc: u32, code: &[u16]) -> Block {
        let block = Block::build::<TestProfile>(pc, &bytes(code));
        assert_eq!(block.byte_len(), 2 * code.len(), "{code:x?}");
        assert!(block.lowered && block.mixed(), "{code:x?}");
        block
    }

    #[test]
    fn uop_multiple_copy_loop() {
        let mut state = CpuState::default();
        state.r[0] = RAM + 256;
        state.r[1] = RAM + 16;
        for mask in [0x78, 0xac] {
            let block = memory_block(RAM, &[0xc900 | mask, 0xc000 | mask, 0xe7fc]);
            mixed_differential(&block, &state, 40);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn uop_multiple_transfers(r in any::<[u32; 16]>(), flags: u32,
            ops in prop::collection::vec((0..8u16, any::<u16>(), 0..8u16), 1..8)) {
            let mut state = alu_state(r, flags);
            state.r[..7].copy_from_slice(&[0x1080, 0x1100, RAM, 0x1141, 0x11fc, 0x1204, 0x1140]);
            state.set_sp_main(0x1180);
            state.set_sp_process(0x1180);
            state.set_control(flags as u8 & 2);

            // Starting at each entry guarantees coverage even after a fault or code write.
            let mut code = vec![
                0xc641, 0xce70, // R6 in the store and load lists
                0xc20f, 0xcb03, // overlapping store and unaligned load
                0xc403, 0xe925, 0x4101, // cross RAM end in both directions
                0xb510, 0xe8bd, 0x4101, // both writebacks fall below the raised limit
            ];
            for (kind, bits, rn) in ops {
                let base = rn << 8;
                let narrow = if bits & 0x8000 == 0 {
                    (bits & 0xff) | (1 << rn)
                } else {
                    let first = bits % (rn + 1);
                    (1 << (rn + 1)) - (1 << first)
                };
                let wide = if bits & 0x8000 == 0 {
                    (bits & 0x5fff) | 3
                } else {
                    (1 << (rn + 2)) - 1
                };
                code.extend(match kind {
                    0 => vec![0xc800 | base | narrow],
                    1 => vec![0xc000 | base | narrow],
                    2 => vec![0xb400 | (bits & 0x100) | narrow],
                    3 => vec![0xbc00 | narrow],
                    4 => vec![0xe8bd, wide],
                    5 => vec![0xe92d, wide],
                    6 => vec![0xe890 | rn, wide],
                    _ => vec![0xe900 | rn, wide],
                });
            }
            code.push(0xe800 - code.len() as u16 - 2);
            let block = memory_block(RAM, &code);
            for limit in [0, 0x1190] {
                state.msplim = limit;
                state.psplim = limit;
                mixed_differential(&block, &state, 40);
            }
        }
    }

    proptest! {
        #[test]
        fn uop_frames_match_hot_body(r in any::<[u32; 16]>(), flags: u32,
            body in prop::collection::vec(prop::sample::select(vec![
                0xb082u16, 0xb002, 0x9001, 0x9901, 0xb403, 0xbc03, 0xa801, 0xa201,
            ]), 0..9)) {
            let mut code = vec![0xb510, 0xb082, 0x9001];
            code.extend(body);
            code.extend([0xa801, 0xa203, 0xb002, 0xbc10]);
            let mut block = memory_block(RAM + 2, &code);
            let mut state = alu_state(r, flags);
            state.set_sp_main(0x1100);
            state.set_sp_process(0x1180);
            state.set_control(flags as u8 & 2);
            if flags & 1 != 0 {
                state.set_mode(ExecMode::Handler);
            }
            let mut expected = state.clone();
            expected.set_pc(block.pc);
            let mut bus = TestBlockBus::default();
            for entry in block.instructions() {
                assert!(execute_hot_body::<true, _, _, _>(&mut expected, &mut bus, &(), &mut (), &entry.insn).unwrap());
                let pc = expected.pc().wrapping_add(entry.width.into());
                expected.set_pc(pc);
            }
            for lowered in [true, false] {
                block.set_lowered(lowered);
                let (actual, retired, stop, actual_bus) = mixed_run(&block, &state, 0, 32, None, false);
                assert_eq!(stop, Stop::Ended);
                assert_eq!(retired as usize, code.len());
                assert_eq!(actual, expected);
                assert_eq!(actual_bus.ram.peek(RAM, SIZE), bus.ram.peek(RAM, SIZE));
            }
        }

        #[test]
        fn uop_memory_passes(r in any::<[u32; 16]>(), flags: u32, target in indirect_target(),
            choices in prop::collection::vec(any::<u8>(), 1..14), end in 0..8u8, jump: bool) {
            let mut state = alu_state(r, flags);
            state.r[3] = target;
            state.r[4] = 0x1100;
            state.r[5] = [0x1140, 0x1141, 0x11fc, 0x1200, 0x4000_0000, RAM][r[5] as usize % 6];
            state.r[6] &= 7;
            state.set_sp_main(0x1180);
            state.set_sp_process(0x11c0);
            state.set_control(flags as u8 & 2);
            if flags & 1 != 0 {
                state.set_mode(ExecMode::Handler);
            }
            state.local_monitor = Some(super::super::state::ExclusiveTag { addr: 0x1100, size: 4 });

            // Keep data in low registers so most sequences retain usable bases.
            let ops: &[&[u16]] = &[
                &[0xb082], &[0xb002], &[0xa801], &[0xa103], &[0xeb0d, 0x0086],
                &[0xf1ad, 0x0d08], &[0xf20d, 0x0d08], &[0xf2ad, 0x0104],
                &[0x3001], &[0x4051], &[0x1c53], &[0x6860], &[0x6061], &[0x7062], &[0x7863],
                &[0x8060], &[0x8861], &[0x51a0], &[0x53a1], &[0x55a2], &[0x57a3], &[0x59a0],
                &[0x5ba1], &[0x5da2], &[0x5fa3], &[0x9001], &[0x9901], &[0x4a18], &[0x6828],
                &[0x6029], &[0xb503], &[0xbc03], &[0xcc03], &[0xc403], &[0xf854, 0x0b04],
                &[0xf844, 0x1d04], &[0xf854, 0x2026], &[0xf934, 0x3016], &[0xf8df, 0x0050],
                &[0xe9df, 0x0110], &[0xe9e4, 0x2302], &[0xe8f4, 0x0102], &[0xe92d, 0x4103],
                &[0xe8bd, 0x4103], &[0xe8b4, 0x0003], &[0xe925, 0x0003], &[0xe9c5, 0x0100],
            ];
            let mut code = vec![if jump { 0xd100 } else { 0x3001 }, 0x6821];
            for choice in choices {
                code.extend_from_slice(ops[choice as usize % ops.len()]);
            }
            match end {
                0 => code.push(0xe000 | (0u16.wrapping_sub(code.len() as u16 + 2) & 0x7ff)),
                1 => code.push(0x4718),
                2 => code.push(0x4798),
                3 => code.push(0xbd70),
                4 => code.extend([0xe8bd, 0x87f0]),
                5 => code.extend([0xe894, 0x8111]),
                6 => code.extend([0xe934, 0x8101]),
                _ => {}
            }
            let stack_pc = match end {
                3 => Some((state.sp() + 12, target)),
                4 => Some((state.sp() + 28, target)),
                5 => Some((state.r[4] + 12, target)),
                6 => Some((state.r[4] - 4, target)),
                _ => None,
            };
            compare_mixed(&memory_block(RAM + (flags & 2), &code), &state, 40, stack_pc);
        }
    }

    fn check_memory(
        code: &[u16],
        state: &CpuState<TestProfile>,
    ) -> (CpuState<TestProfile>, u64, Stop, TestBlockBus) {
        let block = memory_block(RAM, code);
        mixed_differential(&block, state, 40);
        mixed_run(&block, state, 0, 40, None, false)
    }

    #[test]
    fn frame_arithmetic_limit_rollback() {
        for (mode, control) in [
            (ExecMode::Thread, 0),
            (ExecMode::Thread, 2),
            (ExecMode::Handler, 2),
        ] {
            let mut state = CpuState::<TestProfile>::default();
            state.set_sp_main(0x1180);
            state.set_sp_process(0x11c0);
            state.set_control(control);
            state.set_mode(mode);
            state.msplim = 0x1188;
            state.psplim = 0x11c8;
            state.r[1] = 4;
            for tail in [
                &[0xb082][..],
                &[0xb001],
                &[0xf1bd, 0x0d08],
                &[0xf2ad, 0x0d08],
                &[0xeb0d, 0x0d01],
            ] {
                let mut code = vec![0x9001, 0xb000];
                code.extend(tail);
                let (actual, retired, stop, _) = check_memory(&code, &state);
                assert_eq!(retired, 2);
                assert!(matches!(stop, Stop::Fault(CpuError::StackLimit { .. })));
                state.set_pc(RAM + 4);
                assert_eq!(actual.reg, state.reg);
            }
        }
    }

    #[test]
    fn uop_writeback_and_alignment() {
        for hw in [0xf854, 0xf844] {
            for second in [0x4b04, 0x4f04] {
                assert!(!Block::build::<TestProfile>(RAM, &bytes(&[hw, second])).runnable());
            }
        }
        assert!(!Block::build::<TestProfile>(RAM, &bytes(&[0xe8bd, 0x2001])).runnable());
        let mut state = CpuState::<TestProfile>::default();
        state.set_sp_main(0x1180);
        state.r[4] = 0x1100;
        state.r[5] = 0x1101;

        for code in [
            &[0xf854, 0x0b04][..],
            &[0xf844, 0x0f04],
            &[0xe9e4, 0x0101],
            &[0xe8f4, 0x0101],
        ] {
            let (s, _, stop, _) = check_memory(code, &state);
            assert_eq!(stop, Stop::Ended);
            assert_eq!(s.r[4], 0x1104);
        }
        let (s, _, _, bus) = check_memory(&[0xcc11], &state);
        assert_eq!(s.r[4], bus.ram.peek_u32(0x1104));
        let (s, _, _, bus) = check_memory(&[0x6828], &state);
        assert_eq!(s.r[0], bus.ram.peek_u32(0x1101));
        for code in [&[0xe9d5, 0x0100][..], &[0xcd03]] {
            assert!(matches!(
                check_memory(code, &state).2,
                Stop::Fault(CpuError::BusError(BusError::Alignment { .. }))
            ));
        }
    }

    #[test]
    fn uop_stack_limits() {
        let mut state = CpuState::<TestProfile>::default();
        state.set_sp_main(0x1180);
        state.msplim = 0x1180;
        assert!(matches!(
            check_memory(&[0xb401], &state).2,
            Stop::Fault(CpuError::StackLimit { .. })
        ));
        assert_eq!(check_memory(&[0xbc01], &state).0.sp_main(), 0x1184);
        for end in [&[0xbd70][..], &[0xe8bd, 0x87f0], &[0xe93d, 0x8030]] {
            state.msplim = 0x11a8;
            state.set_sp_main(0x1180);
            let mut bus = TestBlockBus {
                forbid_transfer: true,
                ..Default::default()
            };
            assert!(matches!(
                memory_block(RAM, end).uops[0].execute_memory(&mut state.clone(), &mut bus, &()),
                Err(CpuError::StackLimit { .. })
            ));
            assert!(matches!(
                check_memory(end, &state).2,
                Stop::Fault(CpuError::StackLimit { .. })
            ));
            state.set_sp_main(if end[0] == 0xe93d { 0x1204 } else { 0x11fc });
            assert_eq!(check_memory(end, &state).2, Stop::Declined);
        }
        state.set_sp_main(0x1180);
        state.msplim = 0x1188;
        assert!(matches!(
            check_memory(&[0xbc01], &state).2,
            Stop::Fault(CpuError::StackLimit { .. })
        ));
    }

    #[test]
    fn uop_code_write_and_decline() {
        let mut state = CpuState::<TestProfile>::default();
        state.r[4] = RAM;
        let (s, n, stop, _) = check_memory(&[0x3001, 0x6020, 0x3001], &state);
        assert_eq!((s.pc(), n, stop), (RAM + 4, 2, Stop::CodeWritten));
        for addr in [0x11fc, 0x4000_0000] {
            state.r[4] = addr;
            let (s, n, stop, bus) = check_memory(&[0x3001, 0xe8e4, 0x0102, 0x3001], &state);
            assert_eq!(
                (s.pc(), s.r[4], n, stop),
                (RAM + 2, addr, 1, Stop::Declined)
            );
            assert!(bus.ram.access_log().is_empty());
        }
    }

    #[test]
    fn uop_pc_relative_memory() {
        let mut state = CpuState::<TestProfile>::default();
        state.r[4] = 0x100;
        check_memory(&[0x3001, 0xf854, 0x000f], &state);
        for pc in [RAM, RAM + 2] {
            let block = memory_block(pc, &[0x3001, 0x4810, 0xf8df, 0x1040, 0xe9df, 0x2310]);
            mixed_differential(&block, &state, 40);
            let (s, _, stop, bus) = mixed_run(&block, &state, 0, 40, None, false);
            assert_eq!(stop, Stop::Ended);
            for (reg, offset) in [(0, 2), (1, 4), (2, 8), (3, 12)] {
                assert_eq!(s.r[reg], bus.ram.peek_u32(((pc + offset + 4) & !3) + 64));
            }
        }
    }

    #[test]
    fn uop_indirect_partial_pass_at_high_pc() {
        let mut state = CpuState::<TestProfile>::default();
        state.set_lr(0xffff_fff9);
        let block = Block::build::<TestProfile>(0xf000_0000, &bytes(&[0x3001, 0x3101, 0x4770]));
        differential(&block, &state, 40);
    }

    #[test]
    fn high_indirect_exit_owns_the_last_budget_tick() {
        for target in [0xf000_0001, 0xffff_ffa1] {
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(0x1000);
            state.r[3] = target;
            let block = Block::build::<TestProfile>(state.pc(), &bytes(&[0x3401, 0x4718]));
            let run = execute_block::<false, _, _, _>(
                &mut state,
                &mut MockBus::new(0x1000, 64),
                &(),
                &mut (),
                &block,
                0,
                2,
                &mut FusedState::new(),
            );
            assert_eq!(run.retired, 1);
            assert!(matches!(run.stop, BlockStop::Exit { pc_before: 0x1002 }));
            assert_eq!(state.pc(), target & !1);
        }
    }

    #[test]
    fn stack_limit_fault_precedes_any_push_store() {
        let mut state = CpuState::<TestProfile>::default();
        state.set_pc(0x1000);
        state.set_sp_main(0x1008);
        state.msplim = 0x1008;
        let block = Block::build::<TestProfile>(state.pc(), &bytes(&[0xb510]));
        let mut bus = TestBlockBus {
            forbid_transfer: true,
            ..Default::default()
        };
        let mut fused = FusedState::new();
        let run = execute_block::<true, _, _, _>(
            &mut state,
            &mut bus,
            &(),
            &mut (),
            &block,
            0,
            1,
            &mut fused,
        );
        let BlockStop::Fault(outcome) = run.stop else {
            panic!("expected stack fault")
        };
        assert!(matches!(
            fused.finish(outcome),
            Err(super::super::execute::CpuError::StackLimit { .. })
        ));
        assert_eq!(run.retired, 0);
        assert_eq!(state.sp_main(), 0x1008);
        assert_eq!(state.pc(), 0x1000);
        assert!(!bus.code_written && !bus.declined.get());
    }

    #[test]
    fn skipped_vfp_does_not_require_fp_ready() {
        let mut state = CpuState::<TestProfile>::default();
        state.set_pc(0x1000);
        state.s[0] = 1.0f32.to_bits();
        state.fpscr = 1;
        let fp = (state.s, state.fpscr);
        let code = bytes(&[0xbf08, 0xee30, 0x0a00, 0xe7fb]);
        let block = Block::build::<TestProfile>(state.pc(), &code);
        let run = execute_block::<true, _, _, _>(
            &mut state,
            &mut TestBlockBus::default(),
            &(),
            &mut (),
            &block,
            0,
            8,
            &mut FusedState::new(),
        );
        assert!(matches!(run.stop, BlockStop::Budget));
        assert_eq!(run.retired, 8);
        assert_eq!((state.s, state.fpscr), fp);
        assert_eq!(state.pc(), 0x1006);
        assert_eq!(state.it_state, 0);
    }

    #[test]
    fn stops_before_decline_or_fp_gate_and_after_code_store() {
        fn run(code: &[u16], addr: u32) -> BlockRun {
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(0x1000);
            state.r[1] = addr;
            let block = Block::build::<TestProfile>(state.pc(), &bytes(code));
            let mut bus = TestBlockBus::default();
            let run = execute_block::<true, _, _, _>(
                &mut state,
                &mut bus,
                &(),
                &mut (),
                &block,
                0,
                8,
                &mut FusedState::new(),
            );
            assert_eq!(state.pc(), 0x1000 + 2 * run.retired as u32);
            if code[0] == 0xbf18 {
                assert_eq!(state.it_state, 0x18);
            }
            run
        }
        assert!(matches!(
            run(&[0xbf18, 0x6808, 0xe7fc], 0),
            BlockRun {
                retired: 1,
                stop: BlockStop::Declined
            }
        ));
        assert!(matches!(
            run(&[0xbf18, 0xee30, 0x0a00, 0xe7fb], 0),
            BlockRun {
                retired: 1,
                stop: BlockStop::FpNotReady
            }
        ));
        let load = [0x3401, 0x6808, 0xe7fc];
        assert!(matches!(
            run(&load, 0),
            BlockRun {
                retired: 1,
                stop: BlockStop::Declined
            }
        ));
        assert!(matches!(
            run(&[0x6808, 0xe7fd], 0),
            BlockRun {
                retired: 0,
                stop: BlockStop::Declined
            }
        ));
        assert!(matches!(
            run(&[0x3401, 0xee30, 0x0a00, 0xe7fb], 0),
            BlockRun {
                retired: 1,
                stop: BlockStop::FpNotReady
            }
        ));
        assert!(matches!(
            run(&[0x3401, 0x6008, 0xe7fc], 0x1000),
            BlockRun {
                retired: 2,
                stop: BlockStop::CodeWritten
            }
        ));
    }

    #[test]
    fn internal_branch_in_last_it_slot_matches_single_step() {
        // The builder excludes branches from IT groups. Extending IT to ITT
        // here isolates the executor while retaining the resolved forward jump.
        let mut code = [0xbf08, 0x2001, 0xe000, 0x2102, 0x2203, 0xe7f9];
        let mut block = Block::build::<TestProfile>(0x1000, &bytes(&code));
        assert_eq!(block.instructions()[2].target_index, 4);
        block.set_lowered(false); // The synthetic group violates the lowering invariant.
        code[0] = 0xbf04;
        block.entries[0].insn = decode_for::<TestProfile>(code[0], None).unwrap();
        let mut bus = MockBus::new(0x1000, 16);
        bus.load(0x1000, &bytes(&code));
        for taken in [false, true] {
            for budget in [3, 4] {
                let mut state = CpuState::<TestProfile>::default();
                state.set_pc(0x1000);
                state.apsr.z = taken;
                let mut reference = state.clone();
                let run = execute_block::<false, _, _, _>(
                    &mut state,
                    &mut bus,
                    &(),
                    &mut (),
                    &block,
                    0,
                    budget,
                    &mut FusedState::new(),
                );
                assert_eq!(run.retired, budget);
                for _ in 0..budget {
                    super::super::execute::execute_one(&mut reference, &mut bus, &()).unwrap();
                }
                assert_eq!(state.it_state, 0, "taken={taken} budget={budget}");
                assert_eq!(state, reference, "taken={taken} budget={budget}");
            }
        }
    }

    #[test]
    fn execute_block_resumes_at_an_instruction_boundary() {
        let live = bytes(&[0x3001, 0xf240, 0x0123, 0x3a01, 0xd1fa]);
        let block = Block::build::<TestProfile>(0x1000, &live);
        assert_eq!(block.entry_index(0x1004), None);
        assert_eq!(block.entry_index(0x100a), None);
        let start = block.entry_index(0x1006).unwrap();
        assert_eq!(start, 2);
        let mut bus = MockBus::new(0x1000, 16);
        bus.load(0x1000, &live);
        for budget in 1..=12 {
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(0x1006);
            state.r[2] = 3;
            let mut reference = state.clone();
            let BlockRun { retired: n, stop } = execute_block::<false, _, _, _>(
                &mut state,
                &mut bus,
                &(),
                &mut (),
                &block,
                start,
                budget,
                &mut FusedState::new(),
            );
            assert!(
                matches!(stop, BlockStop::Budget) && budget <= 10
                    || matches!(stop, BlockStop::Ended) && budget > 10
            );
            assert_eq!(n, budget.min(10));
            for _ in 0..n {
                super::super::execute::execute_one(&mut reference, &mut bus, &()).unwrap();
            }
            assert_eq!(state.reg, reference.reg);
        }
    }

    #[test]
    fn execute_prefix_branches_and_fault() {
        let run = |code: &[u16], max, retired, pc| {
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(0x1000);
            let block = Block::build::<TestProfile>(state.pc(), &bytes(code));
            let mut bus = MockBus::new(0xe000_ed14, 4);
            bus.load(0xe000_ed14, &16u32.to_le_bytes());
            let mut fused = FusedState::new();
            let BlockRun { retired: n, stop } = execute_block::<false, _, _, _>(
                &mut state,
                &mut bus,
                &(),
                &mut (),
                &block,
                0,
                max,
                &mut fused,
            );
            assert_eq!(n, retired);
            assert_eq!(
                matches!(stop,BlockStop::Fault(outcome) if outcome.is_fault()),
                n < max
            );
            assert_eq!(state.pc(), pc);
            state
        };
        assert_eq!(
            run(&[0xbf18, 0xfbb1, 0xf2f0, 0xe7fb], 3, 1, 0x1002).it_state,
            0x18
        );
        let ittee = [0xbf07, 0x3001, 0x2102, 0x3201, 0x2300, 0xe7f9];
        for (i, expected) in [0x07, 0x0e, 0x1c, 0x18, 0].into_iter().enumerate() {
            let budget = i as u64 + 1;
            let state = run(&ittee, budget, budget, 0x1000 + 2 * budget as u32);
            assert_eq!(state.it_state, expected);
        }
        run(&[0xe7fe], 4096, 4096, 0x1000);
        // A budget ending at B.W leaves PC on the back edge.
        let skip = [0xf000, 0xb801, 0x3001, 0xe7fb];
        assert_eq!(run(&skip, 1, 1, 0x1006).r[0], 0);
        assert_eq!(run(&skip, 8, 8, 0x1000).r[0], 0);
        let taken = [0x2002, 0x3801, 0xd1fc];
        assert_eq!(run(&taken, 2, 2, 0x1004).r[0], 1);
        run(&taken, 3, 3, 0x1000);
        run(&taken, 15, 15, 0x1000);
        assert_eq!(run(&taken, 16, 16, 0x1002).r[0], 2);
        run(&[0x2001, 0x3801, 0xd1fc], 3, 3, 0x1006);
        assert_eq!(run(&[0x2101, 0xf7ff, 0xfffd], 2, 2, 0x1000).lr(), 0x1007);
        assert_eq!(
            run(&[0x2107, 0xfbb1, 0xf2f0, 0x3101, 0xe7fa], 3, 1, 0x1002).r[1],
            7
        );
    }

    proptest! {
        #[test]
        fn maximal_prefix_and_exact_bytes(pc in any::<u32>(), code in prop::collection::vec(
            prop_oneof![3 => 0u16..0x4400, 1 => any::<u16>()], 0..40)) {
            check::<TestProfile>(pc & !1, &code);
        }
    }
}
