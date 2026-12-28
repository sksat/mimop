//! Decode cache for Thumb instructions.
//!
//! Caches PC → (DecodedInsn, width) mappings to skip repeated fetch+decode
//! for the same instruction address. Direct-mapped, indexed by `(pc >> 1)`.
//!
//! Invalidation: callers invalidate modified code ranges or the whole cache.

use super::decode::DecodedInsn;
use super::exc_return::is_exc_return;

/// A power of two covering 32 KiB of Thumb code at 256 KiB per core.
/// Most firmware fits in 8 KiB, but hot regions 8 KiB apart would collide.
const CACHE_SIZE: usize = 16384;

/// A direct-mapped instruction decode cache.
pub struct DecodeCache {
    /// Each entry: (tag_pc, decoded_insn, width_bytes, needs_full_check).
    /// tag == u32::MAX means invalid (no valid Thumb PC is 0xFFFFFFFF).
    entries: Vec<DecodeCacheEntry>,
    // MPU-only code can be borrowed until execution but must never hit on lookup.
    transient: DecodeCacheEntry,
}

#[derive(Clone)]
pub(super) struct DecodeCacheEntry {
    tag: u32,
    insn: DecodedInsn,
    width: u8,
    needs_full_check: bool,
}

/// Quiet instructions only change CPU registers/flags or branch by a PC-relative
/// offset. They cannot set bus/effect flags, request an event, or load an
/// EXC_RETURN value into PC. All memory, system, and indirect-PC operations
/// stay on the full path. Keep this match exhaustive when adding instructions.
/// Instructions that can change privilege or the MPU must stay on the full path.
///
/// `pc` is the instruction's address (the cache tag): PC-relative branches
/// into the EXC_RETURN range stay on the full path, where the next fetch
/// faults in the Execute Never system region.
fn needs_full_check(pc: u32, insn: &DecodedInsn) -> bool {
    let target_is_exc_return =
        |offset: i32| is_exc_return(pc.wrapping_add(4).wrapping_add(offset as u32));
    match insn {
        DecodedInsn::BranchCond { imm8: offset, .. }
        | DecodedInsn::BranchUncond { imm11: offset }
        | DecodedInsn::Bl { offset } => target_is_exc_return(*offset),
        DecodedInsn::LslImm { .. }
        | DecodedInsn::LsrImm { .. }
        | DecodedInsn::AsrImm { .. }
        | DecodedInsn::AddReg3 { .. }
        | DecodedInsn::SubReg3 { .. }
        | DecodedInsn::AddImm3 { .. }
        | DecodedInsn::SubImm3 { .. }
        | DecodedInsn::MovImm { .. }
        | DecodedInsn::CmpImm { .. }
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
        | DecodedInsn::Adr { .. }
        | DecodedInsn::AddSpImm { .. }
        | DecodedInsn::AdjustSpAdd { .. }
        | DecodedInsn::AdjustSpSub { .. }
        | DecodedInsn::Sxth { .. }
        | DecodedInsn::Sxtb { .. }
        | DecodedInsn::Uxth { .. }
        | DecodedInsn::Uxtb { .. }
        | DecodedInsn::Rev { .. }
        | DecodedInsn::Rev16 { .. }
        | DecodedInsn::Revsh { .. }
        | DecodedInsn::Nop
        | DecodedInsn::Dmb
        | DecodedInsn::Dsb
        | DecodedInsn::Isb => false,
        DecodedInsn::AddRegHigh { rd, .. } | DecodedInsn::MovRegHigh { rd, .. } => *rd == 15,
        DecodedInsn::Bx { .. }
        | DecodedInsn::Blx { .. }
        | DecodedInsn::LdrLiteral { .. }
        | DecodedInsn::LdrReg { .. }
        | DecodedInsn::LdrhReg { .. }
        | DecodedInsn::LdrbReg { .. }
        | DecodedInsn::LdrshReg { .. }
        | DecodedInsn::LdrsbReg { .. }
        | DecodedInsn::StrReg { .. }
        | DecodedInsn::StrhReg { .. }
        | DecodedInsn::StrbReg { .. }
        | DecodedInsn::LdrImm { .. }
        | DecodedInsn::StrImm { .. }
        | DecodedInsn::LdrbImm { .. }
        | DecodedInsn::StrbImm { .. }
        | DecodedInsn::LdrhImm { .. }
        | DecodedInsn::StrhImm { .. }
        | DecodedInsn::LdrSpImm { .. }
        | DecodedInsn::StrSpImm { .. }
        | DecodedInsn::Ldm { .. }
        | DecodedInsn::Stm { .. }
        | DecodedInsn::Push { .. }
        | DecodedInsn::Pop { .. }
        | DecodedInsn::Svc { .. }
        | DecodedInsn::Breakpoint { .. }
        | DecodedInsn::Sev
        | DecodedInsn::Wfe
        | DecodedInsn::Wfi
        | DecodedInsn::Yield
        | DecodedInsn::Cpsie
        | DecodedInsn::Cpsid
        | DecodedInsn::Mrs { .. }
        | DecodedInsn::Msr { .. }
        | DecodedInsn::Undefined { .. } => true,
    }
}

impl Default for DecodeCacheEntry {
    fn default() -> Self {
        Self {
            tag: u32::MAX,
            insn: DecodedInsn::Nop,
            width: 2,
            needs_full_check: false,
        }
    }
}

impl DecodeCacheEntry {
    #[inline]
    pub(super) fn decoded(&self) -> (&DecodedInsn, u32, bool) {
        (&self.insn, self.width.into(), self.needs_full_check)
    }

    pub(super) fn fill_transient(&mut self, insn: DecodedInsn, width: u32) {
        // Even a quiet instruction may have been fetched from MMIO.
        self.insn = insn;
        self.width = width as u8;
        self.needs_full_check = true;
    }
}

/// A probe binds the cache entry to its PC so a fill cannot use the wrong tag.
pub struct Slot<'a> {
    entry: &'a mut DecodeCacheEntry,
    pc: u32,
}

impl<'a> Slot<'a> {
    #[inline]
    pub fn hit(&self) -> bool {
        self.entry.tag == self.pc
    }

    /// Only valid after a hit or a successful fill.
    #[inline]
    pub fn decoded(&self) -> (&DecodedInsn, u32, bool) {
        self.entry.decoded()
    }

    /// Only valid after a hit or a successful fill. The borrow outlives the probe.
    #[inline]
    pub fn into_decoded(self) -> (&'a DecodedInsn, u32, bool) {
        self.entry.decoded()
    }

    /// The instruction width must be 2 or 4 bytes.
    #[inline]
    pub fn fill(&mut self, insn: DecodedInsn, width: u32) {
        *self.entry = DecodeCacheEntry {
            tag: self.pc,
            needs_full_check: needs_full_check(self.pc, &insn),
            insn,
            width: width as u8,
        };
    }
}

impl Default for DecodeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DecodeCache {
    /// Create a new empty decode cache.
    pub fn new() -> Self {
        Self {
            entries: vec![DecodeCacheEntry::default(); CACHE_SIZE],
            transient: DecodeCacheEntry::default(),
        }
    }

    /// Look up a cached decode result for the given PC.
    #[inline]
    pub fn lookup(&self, pc: u32) -> Option<(&DecodedInsn, u32)> {
        let idx = Self::index(pc);
        let entry = unsafe { self.entries.get_unchecked(idx) };
        if entry.tag == pc {
            Some((&entry.insn, entry.width.into()))
        } else {
            None
        }
    }

    #[inline]
    pub fn slot(&mut self, pc: u32) -> Slot<'_> {
        self.checked_slot(pc).0
    }

    pub(super) fn checked_slot(&mut self, pc: u32) -> (Slot<'_>, &mut DecodeCacheEntry) {
        // SAFETY: index masks to CACHE_SIZE and the entries never resize.
        let entry = unsafe { self.entries.get_unchecked_mut(Self::index(pc)) };
        (Slot { entry, pc }, &mut self.transient)
    }

    /// Insert a decoded instruction into the cache.
    #[inline]
    pub fn insert(&mut self, pc: u32, insn: DecodedInsn, width: u32) {
        self.slot(pc).fill(insn, width);
    }

    /// Invalidate all cache entries.
    pub fn invalidate_all(&mut self) {
        for entry in &mut self.entries {
            entry.tag = u32::MAX;
        }
    }

    /// Invalidate instructions overlapping the half-open byte range.
    pub fn invalidate_range(&mut self, start: u32, end: u32) {
        if start >= end {
            return;
        }
        let first = start.saturating_sub(2) & !1;
        if end - first > (CACHE_SIZE as u32 * 2) {
            self.invalidate_all();
            return;
        }
        let mut pc = first;
        while pc < end {
            let entry = &mut self.entries[Self::index(pc)];
            if entry.tag == pc {
                entry.tag = u32::MAX;
            }
            pc = pc.saturating_add(2);
        }
    }

    #[inline]
    fn index(pc: u32) -> usize {
        ((pc >> 1) as usize) & (CACHE_SIZE - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_path_class_and_entry_size() {
        // The old tag + instruction + u32 width entry occupied 16 bytes.
        assert!(std::mem::size_of::<DecodeCacheEntry>() <= 16);
        for insn in [
            DecodedInsn::AddImm8 { rdn: 0, imm8: 1 },
            DecodedInsn::AddRegHigh { rd: 8, rm: 0 },
            DecodedInsn::BranchCond { cond: 0, imm8: -4 },
            DecodedInsn::BranchUncond { imm11: -4 },
            DecodedInsn::Bl { offset: 4 },
            DecodedInsn::Dmb,
        ] {
            assert!(!needs_full_check(0x2000_0000, &insn), "{insn:?}");
        }
        for insn in [
            DecodedInsn::StrImm {
                rt: 0,
                rn: 1,
                imm5: 0,
            },
            DecodedInsn::LdrLiteral { rt: 0, imm8: 0 },
            DecodedInsn::AddRegHigh { rd: 15, rm: 0 },
            DecodedInsn::MovRegHigh { rd: 15, rm: 14 },
            DecodedInsn::Bx { rm: 14 },
            DecodedInsn::Pop {
                register_list: 0,
                pc: true,
            },
            DecodedInsn::Sev,
            DecodedInsn::Wfe,
            DecodedInsn::Cpsie,
            DecodedInsn::Undefined { halfword: 0xde00 },
        ] {
            assert!(needs_full_check(0x2000_0000, &insn), "{insn:?}");
        }
        // A PC-relative branch whose target is in the EXC_RETURN range.
        assert!(needs_full_check(
            0x10,
            &DecodedInsn::BranchUncond { imm11: -0x20 }
        ));
        assert!(needs_full_check(0x10, &DecodedInsn::Bl { offset: -0x20 }));
        assert!(!needs_full_check(0x10, &DecodedInsn::Bl { offset: -0x14 }));
    }

    fn assert_resident(offsets: impl Iterator<Item = u32> + Clone) {
        let mut cache = DecodeCache::new();
        for offset in offsets.clone() {
            cache.insert(0x2000_0000 + offset, DecodedInsn::Nop, 2);
        }
        for offset in offsets {
            assert!(
                cache.lookup(0x2000_0000 + offset).is_some(),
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
    fn lookup_miss_on_empty_cache() {
        let cache = DecodeCache::new();
        assert!(cache.lookup(0x2000_0000).is_none());
    }

    #[test]
    fn insert_then_hit() {
        let mut cache = DecodeCache::new();
        let insn = DecodedInsn::MovImm { rd: 0, imm8: 42 };
        cache.insert(0x2000_0000, insn.clone(), 2);

        let (cached, width) = cache.lookup(0x2000_0000).unwrap();
        assert_eq!(cached, &insn);
        assert_eq!(width, 2);
    }

    #[test]
    fn invalidate_clears_all() {
        let mut cache = DecodeCache::new();
        cache.insert(0x2000_0000, DecodedInsn::Nop, 2);
        cache.insert(0x2000_0100, DecodedInsn::Nop, 2);

        cache.invalidate_all();

        assert!(cache.lookup(0x2000_0000).is_none());
        assert!(cache.lookup(0x2000_0100).is_none());
    }

    #[test]
    fn tag_collision_evicts_old_entry() {
        let mut cache = DecodeCache::new();
        // Two PCs that map to the same index (differ by CACHE_SIZE * 2 bytes)
        let pc_a = 0x2000_0000;
        let pc_b = pc_a + (CACHE_SIZE as u32 * 2); // same index, different tag

        let insn_a = DecodedInsn::MovImm { rd: 0, imm8: 1 };
        let insn_b = DecodedInsn::MovImm { rd: 1, imm8: 2 };

        cache.insert(pc_a, insn_a.clone(), 2);
        assert!(cache.lookup(pc_a).is_some());

        // Insert at same index with different tag
        cache.insert(pc_b, insn_b.clone(), 2);
        assert!(cache.lookup(pc_b).is_some());
        // Old entry evicted
        assert!(cache.lookup(pc_a).is_none());
    }

    #[test]
    fn caches_32bit_instructions() {
        let mut cache = DecodeCache::new();
        let insn = DecodedInsn::Bl { offset: 0x100 };
        cache.insert(0x2000_0010, insn.clone(), 4);

        let (cached, width) = cache.lookup(0x2000_0010).unwrap();
        assert_eq!(cached, &insn);
        assert_eq!(width, 4);
    }

    #[test]
    fn range_invalidates_only_overlapping_instruction_tags() {
        let mut cache = DecodeCache::new();
        cache.insert(0x2000_0000, DecodedInsn::Bl { offset: 4 }, 4);
        cache.insert(0x2000_0004, DecodedInsn::Nop, 2);
        cache.insert(0x2000_0006, DecodedInsn::Nop, 2);
        cache.invalidate_range(0x2000_0002, 0x2000_0004);
        assert!(cache.lookup(0x2000_0000).is_none());
        assert!(cache.lookup(0x2000_0004).is_some());
        assert!(cache.lookup(0x2000_0006).is_some());
        cache.invalidate_range(0x2000_0005, 0x2000_0006);
        assert!(cache.lookup(0x2000_0004).is_none());
        assert!(cache.lookup(0x2000_0006).is_some());
    }

    #[test]
    fn large_range_falls_back_to_full_invalidation() {
        let mut cache = DecodeCache::new();
        cache.insert(0x0800_0000, DecodedInsn::Nop, 2);
        cache.invalidate_range(0x2000_0000, 0x2000_0000 + 2 * (CACHE_SIZE as u32 + 1));
        assert!(cache.lookup(0x0800_0000).is_none());
    }

    #[test]
    fn range_at_top_of_address_space_terminates() {
        let mut cache = DecodeCache::new();
        cache.insert(0xffff_fffc, DecodedInsn::Nop, 2);
        cache.invalidate_range(0xffff_fffe, u32::MAX);
        assert!(cache.lookup(0xffff_fffc).is_none());
    }
}
