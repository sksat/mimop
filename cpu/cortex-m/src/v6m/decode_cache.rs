//! Decode cache for Thumb instructions.
//!
//! Caches PC → (DecodedInsn, width) mappings to skip repeated fetch+decode
//! for the same instruction address. Direct-mapped, indexed by `(pc >> 1)`.
//!
//! Invalidation: call `invalidate_all()` when code memory is modified
//! (e.g., SRAM writes, DMA transfers to code regions).

use super::decode::DecodedInsn;
use super::exc_return::is_exc_return;

/// Number of cache entries (must be power of 2).
const CACHE_SIZE: usize = 4096;

/// A direct-mapped instruction decode cache.
pub struct DecodeCache {
    /// Each entry: (tag_pc, decoded_insn, width_bytes, needs_full_check).
    /// tag == u32::MAX means invalid (no valid Thumb PC is 0xFFFFFFFF).
    entries: Vec<DecodeCacheEntry>,
}

#[derive(Clone)]
pub struct DecodeCacheEntry {
    tag: u32,
    insn: DecodedInsn,
    width: u8,
    needs_full_check: bool,
}

/// Quiet instructions only change CPU registers/flags or branch by a PC-relative
/// offset. They cannot set bus/effect flags, request an event, or load an
/// EXC_RETURN value into PC. All memory, system, and indirect-PC operations
/// stay on the full path. Keep this match exhaustive when adding instructions.
///
/// `pc` is the instruction's address (the cache tag): `step_cpu` treats any
/// PC in the EXC_RETURN range as an exception return, so a PC-relative branch
/// whose target lands there (only reachable from the first bytes of the
/// address space) stays on the full path too.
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
    pub fn matches(&self, pc: u32) -> bool {
        self.tag == pc
    }

    #[inline]
    pub fn decoded(&self) -> (&DecodedInsn, u32, bool) {
        (&self.insn, self.width.into(), self.needs_full_check)
    }

    /// Overwrite this slot. Invariant: the slot must be the one
    /// `DecodeCache::entry_mut(pc)` returned for the same `pc`, and `width`
    /// must be 2 or 4; `lookup` trusts the tag-to-slot mapping without
    /// re-checking it. Public only for the SoC fused loops, which reuse the
    /// slot they probed instead of hashing the PC twice.
    #[inline]
    pub fn fill(&mut self, pc: u32, insn: DecodedInsn, width: u32) {
        self.tag = pc;
        self.insn = insn;
        self.width = width as u8;
        self.needs_full_check = needs_full_check(pc, &self.insn);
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

    /// Return the direct-mapped slot for `pc`, whether it is a hit or a miss.
    /// A miss must be filled through [`DecodeCacheEntry::fill`] with this
    /// same `pc` (see its invariant).
    #[inline]
    pub fn entry_mut(&mut self, pc: u32) -> &mut DecodeCacheEntry {
        let idx = Self::index(pc);
        unsafe { self.entries.get_unchecked_mut(idx) }
    }

    /// Insert a decoded instruction into the cache.
    #[inline]
    pub fn insert(&mut self, pc: u32, insn: DecodedInsn, width: u32) {
        self.entry_mut(pc).fill(pc, insn, width);
    }

    /// Invalidate all cache entries.
    pub fn invalidate_all(&mut self) {
        for entry in &mut self.entries {
            entry.tag = u32::MAX;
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
}
