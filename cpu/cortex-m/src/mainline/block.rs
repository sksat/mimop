//! Content-validated Thumb basic blocks (DESIGN.md §12.1).
//!
//! A PC hit only selects a candidate. Before use, compare its entire encoding
//! with the current executable window. This covers stores, DMA, debugger writes
//! and restores without invalidation hooks. The caller must keep that window
//! and its contents stable throughout the run, and start outside an IT block.

use super::MainlineProfile;
use super::decode::{DecodedInsn, is_32bit_prefix};
use super::decode_cache::{InsnFlags, decode_for};
use std::{fmt, marker::PhantomData};

pub const MAX_BLOCK_INSNS: usize = 16;
pub const MAX_BLOCK_BYTES: usize = MAX_BLOCK_INSNS * 4;
const SLOTS: usize = 1024;

#[derive(Clone, Copy)]
pub struct BlockInsn {
    pub insn: DecodedInsn,
    pub width: u8,
}

#[derive(Clone)]
pub struct Block {
    pc: u32,
    len: u8,
    count: u8,
    saved: [u64; MAX_BLOCK_BYTES / 8],
    entries: [BlockInsn; MAX_BLOCK_INSNS],
}

const _: () = assert!(size_of::<BlockInsn>() <= 16);
const _: () = assert!(size_of::<Block>() <= 328);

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

fn terminator(pc: u32, insn: &DecodedInsn) -> bool {
    use DecodedInsn::*;
    let offset = match *insn {
        BranchCond { imm8, .. } => imm8,
        BranchUncond { imm11 } => imm11,
        BranchCondWide { offset, .. }
        | BranchUncondWide { offset }
        | Cbz { offset, .. }
        | Cbnz { offset, .. }
        | Bl { offset } => offset,
        _ => return false,
    };
    // Keep all potential Handler-mode return tokens on the checked path.
    let target = pc.wrapping_add(4).wrapping_add_signed(offset);
    target < 0xf000_0000 && eligible(InsnFlags::of(insn))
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
            let Some(hw) = halfwords.next() else { break };
            let second = if is_32bit_prefix(hw) {
                halfwords.next()
            } else {
                None
            };
            let Ok(insn) = decode_for::<P>(hw, second) else {
                break;
            };
            let branch = terminator(pc.wrapping_add(block.len.into()), &insn);
            if !branch && !block_body(&insn) {
                break;
            }
            let width = if second.is_some() { 4 } else { 2 };
            *entry = BlockInsn { insn, width };
            block.count += 1;
            block.len += width;
            if branch {
                break;
            }
        }
        for (word, bytes) in block
            .saved
            .iter_mut()
            .zip(live[..block.len as usize].chunks(8))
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

    /// Compare only admitted bytes. A zero-length hit can only mean fallback.
    #[inline(always)]
    pub fn matches(&self, live: &[u8]) -> bool {
        let len = self.byte_len();
        if live.len() < len {
            return false;
        }
        let full = len / 8;
        let (words, tail) = live.split_at(full * 8);
        for (bytes, saved) in words.chunks_exact(8).zip(&self.saved) {
            if u64::from_le_bytes(bytes.try_into().unwrap()) != *saved {
                return false;
            }
        }
        let rem = len % 8;
        if rem == 0 {
            return true;
        }
        // A window can end in the middle of the last comparison word.
        let last = match tail.first_chunk::<8>() {
            Some(bytes) => u64::from_le_bytes(*bytes),
            None => padded_word(tail),
        };
        last & ((1 << (rem * 8)) - 1) == self.saved[full]
    }
}

/// Profile-specific derived data. Exclude from snapshot serialization and
/// equality, since replacement history has no architectural significance.
pub struct BlockCache<P: MainlineProfile> {
    slots: Box<[Block]>,
    profile: PhantomData<P>,
}

impl<P: MainlineProfile> Default for BlockCache<P> {
    fn default() -> Self {
        Self {
            slots: vec![Block::EMPTY; SLOTS].into_boxed_slice(),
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

    /// Tag hit only. Call [`Block::matches`] with live executable bytes at `pc` before use.
    #[inline(always)]
    pub fn lookup(&self, pc: u32) -> Option<&Block> {
        let block = &self.slots[Self::index(pc)];
        (pc & 1 == 0 && block.pc == pc).then_some(block)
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
            ended = terminator(pc.wrapping_add(2 * pos as u32), &entry.insn);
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
                assert!(!terminator(pc.wrapping_add(2 * pos as u32), &next));
            }
        }
        assert!(block.matches(&live));
        assert!(block.matches(&live[..pos * 2]));
        for i in 0..pos * 2 {
            live[i] ^= 1;
            assert!(!block.matches(&live), "byte {i}");
            live[i] ^= 1;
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

    proptest! {
        #[test]
        fn maximal_prefix_and_exact_bytes(pc in any::<u32>(), code in prop::collection::vec(
            prop_oneof![3 => 0u16..0x4400, 1 => any::<u16>()], 0..40)) {
            check::<TestProfile>(pc & !1, &code);
        }
    }
}
