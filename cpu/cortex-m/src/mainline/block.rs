//! Content-validated Thumb basic blocks (DESIGN.md §12.1).
//!
//! A PC hit only selects a candidate. Before use, compare its entire encoding
//! with the current executable window. This covers stores, DMA, debugger writes
//! and restores without invalidation hooks. The caller must keep that window
//! stable, report overlapping stores, and start outside an IT block.

use super::MainlineProfile;
use super::decode::{DecodedInsn, is_32bit_prefix};
use super::decode_cache::{InsnFlags, decode_for};
#[cfg(debug_assertions)]
use super::execute::IntRegisters;
use super::execute::{
    FusedOutcome, FusedState, eval_condition, execute_hot_body, execute_insn, execute_vfp_body,
    in_it_block, it_advance,
};
use super::state::CpuState;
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

// Keep the tag, branch information and first comparison word together.
#[repr(C)]
#[derive(Clone)]
pub struct Block {
    pc: u32,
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
    saved: [u64; MAX_BLOCK_BYTES / 8],
    entries: [BlockInsn; MAX_BLOCK_INSNS],
}

const _: () = assert!(size_of::<BlockInsn>() <= 16);
const _: () = assert!(size_of::<Block>() <= 336);

fn eligible(flags: InsnFlags) -> bool {
    flags.has(InsnFlags::FAST | InsnFlags::FAST_VFP) && !flags.has(InsnFlags::IT | InsnFlags::EXIT)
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
        return false;
    }
    if flags.has(InsnFlags::FAST_VFP) {
        return ready_fp_body(insn);
    }
    match insn {
        LdrImm { .. }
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
        | Stm { .. } => true,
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
    const EMPTY: Self = Self {
        pc: 1,
        len: 0,
        count: 0,
        words: 0,
        has_internal_branch: false,
        target: u32::MAX,
        checked_len: 0,
        mask_shift: 0,
        window_cut: false,
        body_flags: 0,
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
        let mut it_remaining = 0;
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
            if it_remaining != 0 {
                if !block_body(&insn, flags) {
                    break;
                }
                it_remaining -= 1;
            } else if let DecodedInsn::It { mask, .. } = insn {
                it_start = block.count;
                it_remaining = 4 - mask.trailing_zeros();
            } else if branch.is_none() && !block_body(&insn, flags) {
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
        if it_remaining != 0 {
            block.count = it_start;
            block.len = block.entries[it_start as usize].offset;
        }
        // Resolve backwards so a truncation cannot strand an earlier jump.
        // Keep checked_len and window_cut from the full scan: a change in the
        // discarded suffix or a longer window can make a negative hit runnable.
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
    pub fn executable(&self) -> bool {
        self.target == self.pc
    }

    /// Any admitted memory or VFP instruction requires the mixed executor.
    #[inline(always)]
    pub fn mixed(&self) -> bool {
        InsnFlags::from_bits(self.body_flags).has(InsnFlags::MEM | InsnFlags::FAST_VFP)
    }

    /// Linear passes need neither internal jumps nor IT predication.
    #[inline(always)]
    pub fn linear(&self) -> bool {
        !self.has_internal_branch && !InsnFlags::from_bits(self.body_flags).has(InsnFlags::IT)
    }

    #[inline(always)]
    pub fn validation_len(&self) -> u32 {
        u32::from(self.words) * 8
    }

    /// A nearby back edge may identify the head of a loop containing this PC.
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

    /// Include the first rejected encoding in negative entries, but ignore padding.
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

/// One run owns a fresh bus. Declines are effect-free and overlapping stores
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
    LeftLoop,
    CodeWritten,
    Declined,
    FpNotReady,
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
    debug_assert!(budget > 0 && block.executable());
    debug_assert_eq!(block.linear(), LINEAR);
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
            // A forward jump or redirected entry can bypass the IT instruction.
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
                } else {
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
            return BlockRun {
                retired,
                stop: if retired == budget {
                    BlockStop::Budget
                } else {
                    BlockStop::LeftLoop
                },
            };
        }
        pass = body;
    }
}

/// Profile-specific derived data. Exclude from snapshot serialization and
/// equality, since replacement history has no architectural significance.
pub struct BlockCache<P: MainlineProfile> {
    slots: Box<[Block; SLOTS]>,
    profile: PhantomData<P>,
}

impl<P: MainlineProfile> Default for BlockCache<P> {
    fn default() -> Self {
        Self {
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

    /// Both positive and negative hits require the current executable window.
    #[inline(always)]
    pub fn validated(&mut self, pc: u32, live: &[u8]) -> &Block {
        debug_assert_eq!(pc & 1, 0);
        let slot = &mut self.slots[Self::index(pc)];
        if slot.pc != pc || !slot.matches(live) {
            *slot = Block::build::<P>(pc, live);
        }
        slot
    }

    /// Build from the current executable window starting at the aligned Thumb PC.
    pub fn fill(&mut self, pc: u32, live: &[u8]) -> &Block {
        let slot = &mut self.slots[Self::index(pc)];
        *slot = Block::build::<P>(pc, live);
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CortexM3, CortexM4F, test_profile::TestProfile};
    use super::*;
    use essiun_core::bus::{BusError, MockBus};
    use proptest::prelude::*;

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
                    assert_eq!(block.target, target);
                } else {
                    assert!(target > addr && !matches!(entry.insn, DecodedInsn::Bl { .. }));
                    assert_eq!(block.entry_index(target), Some(entry.target_index as usize));
                }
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
        assert_eq!(block.byte_len(), pos * 2);
        assert!(block.instructions().len() <= MAX_BLOCK_INSNS);
        if !ended && block.instructions().len() < MAX_BLOCK_INSNS && pos < code.len() {
            let hw = code[pos];
            let second = code.get(pos + 1).copied().filter(|_| is_32bit_prefix(hw));
            if let Ok(next) = decode_for::<P>(hw, second) {
                assert!(!block_body(&next, InsnFlags::of(&next)));
                assert!(terminator_target(pc.wrapping_add(2 * pos as u32), &next).is_none());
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
            assert!(block.executable());
            assert_eq!(block.mixed(), mixed, "{code:x?}");
        }
    }

    #[test]
    fn vfp_stores_require_code_overlap_checks() {
        for (op, operand) in [(0xed81, 0x0a00), (0xed81, 0x0b00), (0xec81, 0x0a02)] {
            let code = [0x3401, op, operand, 0xe7fb];
            let block = Block::build::<TestProfile>(0x1000, &bytes(&code));
            assert!(block.executable() && block.mixed(), "{code:x?}");
            let flags = InsnFlags::from_bits(block.instructions()[1].flags);
            assert!(flags.has(InsnFlags::MEM), "{code:x?}");
        }
    }

    #[test]
    fn plain_bus_declines_mixed_block_before_alu_prefix() {
        let mut state = CpuState::<TestProfile>::default();
        state.set_pc(0x1000);
        let block = Block::build::<TestProfile>(state.pc(), &bytes(&[0x3401, 0x6808, 0xe7fc]));
        assert!(block.executable() && block.mixed());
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
    fn excluded_instructions_leave_only_the_prefix() {
        for first in [
            0xb401, 0x4700, 0x4687, 0x4487, 0xb001, 0x4685, 0xb672, 0xbf30, 0xbf10, 0xa000, 0xde00,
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
            [0xe8b1, 0x8001], // LDM with PC
            [0xe8bd, 0x0030], // POP.W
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
        assert!(block.executable() && block.mixed());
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
            assert!(block.executable());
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
            &[0xbf08, 0xb401],
            &[0xbf04, 0x6808, 0xe7fb],
            &[0xbf07, 0x3001, 0x3101, 0x3201],
        ] {
            let code = [&[0x3401][..], tail].concat();
            let block = Block::build::<TestProfile>(0, &bytes(&code));
            assert_eq!(block.byte_len(), 2);
            assert!(!block.executable() && !block.mixed());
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
            assert!(block.executable() && !block.mixed(), "{code:x?}");
            assert_eq!(block.instructions()[0].target_index, 2);
            check::<TestProfile>(0, code);
        }
        let bl = Block::build::<TestProfile>(0, &bytes(&[0xf000, 0xf801, 0x3001, 0xe7fb]));
        assert_eq!(bl.byte_len(), 4);
        assert!(!bl.executable());
    }

    #[test]
    fn nested_and_crossing_branches_resolve_in_the_final_prefix() {
        let code = [0xd103, 0xd100, 0xd102, 0x3001, 0x3101, 0x3201, 0xe7f8];
        let block = Block::build::<TestProfile>(0, &bytes(&code));
        assert!(block.executable());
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
            assert!(!block.executable() && !block.mixed());
            assert_eq!(block.checked_len as usize, code.len() * 2);
            check::<TestProfile>(0, code);
        }
        let full = bytes(&[0xd100, 0x6808, 0xe7fc]);
        let mut cache = BlockCache::<TestProfile>::default();
        assert!(!cache.validated(0, &full[..4]).executable());
        assert!(cache.validated(0, &full).executable());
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
    fn cache_hits_still_require_validation_and_aliases_replace() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0xbf00]);
        assert!(cache.lookup(0).is_none());
        cache.fill(0, &live);
        assert!(cache.lookup(0).unwrap().matches(&live));
        assert!(!cache.lookup(0).unwrap().matches(&[0, 0]));
        let alias = 2 * 1024;
        assert!(cache.lookup(alias).is_none());
        cache.fill(alias, &bytes(&[0xb401]));
        assert!(cache.lookup(alias).unwrap().instructions().is_empty());
        assert!(cache.lookup(0).is_none());
        cache.fill(alias, &bytes(&[0xe7fe]));
        assert!(cache.lookup(alias).unwrap().executable());
    }

    #[test]
    fn only_direct_branches_to_the_first_instruction_are_executable() {
        for code in [&[0xe7fe][..], &[0xd1fe], &[0x3801, 0xd1fd]] {
            assert!(Block::build::<TestProfile>(0x1000, &bytes(code)).executable());
        }
        for code in [
            &[0x3801, 0x3801][..],
            &[0x3801, 0xe7fe],
            &[0x3801, 0xe7fc],
            &[0xb100],
            &[0xb900],
            &[0xb401, 0xe7fd],
        ] {
            assert!(!Block::build::<TestProfile>(0x1000, &bytes(code)).executable());
        }
    }

    #[test]
    fn window_cut_negative_entries_fail_on_a_grown_window() {
        // ADDS, then the first halfword of MOVW cut by the window; ADDS cut before B.
        for (cut, full) in [
            (
                &[0x3001u16, 0xf240][..],
                &[0x3001u16, 0xf240, 0x0123, 0xe7fb][..],
            ),
            (&[0x3001], &[0x3001, 0xe7fd]),
        ] {
            let block = Block::build::<TestProfile>(0x1000, &bytes(cut));
            assert!(!block.executable());
            assert!(block.matches(&bytes(cut)));
            assert!(!block.matches(&bytes(full)));
            assert!(Block::build::<TestProfile>(0x1000, &bytes(full)).executable());
        }
        // A rejected encoding inside the window keeps its entry on a longer window.
        let rejected = Block::build::<TestProfile>(0x1000, &bytes(&[0x3001, 0xb401]));
        assert!(rejected.matches(&bytes(&[0x3001, 0xb401, 0xe7fc])));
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
            &[0x3801, 0xb401],
            &[0xe7de],
            &[0xe7dd],
        ] {
            assert_eq!(hint(code), None);
        }
    }

    #[derive(Default)]
    struct TestBlockBus {
        declined: bool,
        code_written: bool,
    }

    impl BlockMemory<()> for TestBlockBus {
        fn declined(&self) -> bool {
            self.declined
        }
        fn code_written(&self) -> bool {
            self.code_written
        }
    }

    impl BusAccessor<()> for TestBlockBus {
        fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
            self.declined = true;
            Err(BusError::Unmapped { address })
        }
        fn write32(&mut self, _: &(), address: u32, _: u32) -> Result<(), BusError> {
            self.code_written |= address == 0x1000;
            Ok(())
        }
        fn read8(&mut self, _: &(), _: u32) -> Result<u8, BusError> {
            unreachable!()
        }
        fn read16(&mut self, _: &(), _: u32) -> Result<u16, BusError> {
            unreachable!()
        }
        fn write8(&mut self, _: &(), _: u32, _: u8) -> Result<(), BusError> {
            unreachable!()
        }
        fn write16(&mut self, _: &(), _: u32, _: u16) -> Result<(), BusError> {
            unreachable!()
        }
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
                    || matches!(stop, BlockStop::LeftLoop) && budget > 10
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
