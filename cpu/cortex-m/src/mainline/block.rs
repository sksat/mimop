//! Content-validated Thumb basic blocks (DESIGN.md §12.1).
//!
//! A PC hit only selects a candidate. Before use, compare its entire encoding
//! with the current executable window. This covers stores, DMA, debugger writes
//! and restores without invalidation hooks. The caller must keep that window
//! and its contents stable throughout the run, and start outside an IT block.

use super::MainlineProfile;
use super::decode::{DecodedInsn, is_32bit_prefix};
use super::decode_cache::{InsnFlags, decode_for};
#[cfg(debug_assertions)]
use super::execute::IntRegisters;
use super::execute::{FusedOutcome, FusedState, execute_hot_body};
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
}

// Keep the tag, loop flag and first comparison word together.
#[repr(C)]
#[derive(Clone)]
pub struct Block {
    pc: u32,
    len: u8,
    count: u8,
    words: u8,
    self_loop: bool,
    target: u32,
    checked_len: u8,
    mask_shift: u8,
    // The window ended before a terminator or a rejected encoding.
    window_cut: bool,
    saved: [u64; MAX_BLOCK_BYTES / 8],
    entries: [BlockInsn; MAX_BLOCK_INSNS],
}

const _: () = assert!(size_of::<BlockInsn>() <= 16);
const _: () = assert!(size_of::<Block>() <= 336);

fn eligible(flags: InsnFlags) -> bool {
    flags.has(InsnFlags::FAST)
        && !flags.has(InsnFlags::MEM | InsnFlags::VFP | InsnFlags::IT | InsnFlags::EXIT)
}

/// Only proven fall-through encodings can precede another instruction.
/// FAST excludes SP writes and, for the wide ALU forms, PC destinations
/// (decode_cache::rollback_free). High-register ADD/MOV need a separate PC check.
pub(crate) fn block_body(insn: &DecodedInsn) -> bool {
    use DecodedInsn::*;
    let flags = InsnFlags::of(insn);
    if !eligible(flags) {
        return false;
    }
    match insn {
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
        self_loop: false,
        target: u32::MAX,
        checked_len: 0,
        mask_shift: 0,
        window_cut: false,
        saved: [0; MAX_BLOCK_BYTES / 8],
        entries: [BlockInsn {
            insn: DecodedInsn::Nop,
            width: 2,
        }; MAX_BLOCK_INSNS],
    };

    #[cold]
    #[inline(never)]
    fn build<P: MainlineProfile>(pc: u32, live: &[u8]) -> Self {
        let mut block = Self { pc, ..Self::EMPTY };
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
            let branch = terminator_target(pc.wrapping_add(block.len.into()), &insn);
            if branch.is_none() && !block_body(&insn) {
                break;
            }
            *entry = BlockInsn { insn, width };
            block.count += 1;
            block.len = block.checked_len;
            if let Some(target) = branch {
                block.target = target;
                block.self_loop = target == pc;
                break;
            }
        }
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

    pub fn byte_len(&self) -> usize {
        self.len as usize
    }

    #[inline(always)]
    pub fn executable(&self) -> bool {
        self.self_loop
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
        let mut addr = self.pc;
        self.instructions().iter().position(|entry| {
            let hit = addr == pc;
            addr = addr.wrapping_add(u32::from(entry.width));
            hit
        })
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

/// The caller must validate the full block and enter at the current PC’s index.
/// The caller guarantees that every tail before the budget expires is empty
/// and no other writer can run. Admitted instructions cannot write memory or
/// change fetch permissions, so a branch back to the start reuses validation.
/// A fault leaves the rollback-free body at the first unretired PC.
#[inline(always)]
pub fn execute_block<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    block: &Block,
    start: usize,
    budget: u64,
    fused: &mut FusedState<P>,
) -> (u64, Option<FusedOutcome>) {
    debug_assert_eq!(state.it_state, 0);
    debug_assert_eq!(block.entry_index(state.pc()), Some(start));
    debug_assert!(state.epsr_t);
    debug_assert!(budget > 0 && block.executable());
    let body = block.instructions();
    let mut pass = &body[start..];
    let mut retired = 0;
    loop {
        let n = (pass.len() as u64).min(budget - retired);
        for (i, entry) in pass[..n as usize].iter().enumerate() {
            #[cfg(debug_assertions)]
            let saved = IntRegisters::save(&state.reg);
            #[cfg(debug_assertions)]
            let fp = (state.s, state.fpscr);
            #[cfg(debug_assertions)]
            let monitor = state.local_monitor;
            let result = execute_hot_body::<true, _, _, _>(state, bus, ctx, ports, &entry.insn);
            #[cfg(debug_assertions)]
            {
                debug_assert_eq!((state.s, state.fpscr), fp);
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
                Ok(false) => debug_assert_eq!(i + 1, pass.len()),
                Err(error) => return (retired + i as u64, Some(fused.fault(error))),
            }
        }
        retired += n;
        if retired == budget || state.pc() != block.pc {
            return (retired, None);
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
    use proptest::prelude::*;

    fn bytes(code: &[u16]) -> Vec<u8> {
        code.iter().flat_map(|hw| hw.to_le_bytes()).collect()
    }

    fn check<P: MainlineProfile>(pc: u32, code: &[u16]) {
        let mut live = bytes(code);
        let block = Block::build::<P>(pc, &live);
        let mut pos = 0;
        let mut ended = false;
        for entry in block.instructions() {
            assert!(!ended);
            let hw = code[pos];
            let second = is_32bit_prefix(hw).then(|| code[pos + 1]);
            assert_eq!(entry.insn, decode_for::<P>(hw, second).unwrap());
            assert_eq!(entry.width, if second.is_some() { 4 } else { 2 });
            ended = terminator_target(pc.wrapping_add(2 * pos as u32), &entry.insn).is_some();
            assert!(ended || block_body(&entry.insn));
            pos += entry.width as usize / 2;
        }
        assert_eq!(block.byte_len(), pos * 2);
        assert!(block.instructions().len() <= MAX_BLOCK_INSNS);
        if !ended && block.instructions().len() < MAX_BLOCK_INSNS && pos < code.len() {
            let hw = code[pos];
            let second = code.get(pos + 1).copied().filter(|_| is_32bit_prefix(hw));
            if let Ok(next) = decode_for::<P>(hw, second) {
                assert!(!block_body(&next));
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
    fn excluded_instructions_leave_only_the_prefix() {
        for first in [
            0x6800, 0xbf08, 0x4700, 0x4687, 0x4487, 0xb001, 0x4685, 0xb672, 0xbf30, 0xbf10, 0xa000,
            0xde00,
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
            [0xee30, 0x0a00],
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
            let len = if is_32bit_prefix(pair[0]) { 6 } else { 4 };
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
        cache.fill(alias, &bytes(&[0x6800]));
        assert!(cache.lookup(alias).unwrap().instructions().is_empty());
        assert!(cache.lookup(0).is_none());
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
            &[0x6800, 0xe7fd],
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
        let rejected = Block::build::<TestProfile>(0x1000, &bytes(&[0x3001, 0x6800]));
        assert!(rejected.matches(&bytes(&[0x3001, 0x6800, 0xe7fc])));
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
            &[0x3801, 0x6800],
            &[0xe7de],
            &[0xe7dd],
        ] {
            assert_eq!(hint(code), None);
        }
    }

    #[test]
    fn execute_block_resumes_at_an_instruction_boundary() {
        use essiun_core::bus::MockBus;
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
            let (n, fault) = execute_block(
                &mut state,
                &mut bus,
                &(),
                &mut (),
                &block,
                start,
                budget,
                &mut FusedState::new(),
            );
            assert!(fault.is_none());
            assert_eq!(n, budget.min(10));
            for _ in 0..n {
                super::super::execute::execute_one(&mut reference, &mut bus, &()).unwrap();
            }
            assert_eq!(state.reg, reference.reg);
        }
    }

    #[test]
    fn execute_prefix_branches_and_fault() {
        use essiun_core::bus::MockBus;
        let run = |code: &[u16], max, retired, pc| {
            let mut state = CpuState::<TestProfile>::default();
            state.set_pc(0x1000);
            let block = Block::build::<TestProfile>(state.pc(), &bytes(code));
            let mut bus = MockBus::new(0xe000_ed14, 4);
            bus.load(0xe000_ed14, &16u32.to_le_bytes());
            let mut fused = FusedState::new();
            let (n, fault) = execute_block(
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
            assert_eq!(fault.map(FusedOutcome::is_fault), (n < max).then_some(true));
            assert_eq!(state.pc(), pc);
            state
        };
        run(&[0xe7fe], 4096, 4096, 0x1000);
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
