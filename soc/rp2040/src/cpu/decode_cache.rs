//! Decode cache for Thumb instructions.
//!
//! Caches PC → (DecodedInsn, width) mappings to skip repeated fetch+decode
//! for the same instruction address. Direct-mapped, indexed by `(pc >> 1)`.
//!
//! Invalidation: call `invalidate_all()` when code memory is modified
//! (e.g., SRAM writes, DMA transfers to code regions).

use super::decode::DecodedInsn;

/// Number of cache entries (must be power of 2).
const CACHE_SIZE: usize = 4096;

/// A direct-mapped instruction decode cache.
pub struct DecodeCache {
    /// Each entry: (tag_pc, decoded_insn, width_bytes).
    /// tag == u32::MAX means invalid (no valid Thumb PC is 0xFFFFFFFF).
    entries: Vec<DecodeCacheEntry>,
}

#[derive(Clone)]
struct DecodeCacheEntry {
    tag: u32,
    insn: DecodedInsn,
    width: u32,
}

impl Default for DecodeCacheEntry {
    fn default() -> Self {
        Self {
            tag: u32::MAX,
            insn: DecodedInsn::Nop,
            width: 2,
        }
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
            Some((&entry.insn, entry.width))
        } else {
            None
        }
    }

    /// Look up `pc`, filling a miss with `fill` (fetch + decode) first.
    /// On a fill error the entry is left untouched.
    #[inline(always)]
    pub fn lookup_or_insert_with<E>(
        &mut self,
        pc: u32,
        fill: impl FnOnce() -> Result<(DecodedInsn, u32), E>,
    ) -> Result<(&DecodedInsn, u32), E> {
        let idx = Self::index(pc);
        let entry = unsafe { self.entries.get_unchecked_mut(idx) };
        if entry.tag != pc {
            Self::fill_entry(entry, pc, fill)?;
        }
        Ok((&entry.insn, entry.width))
    }

    #[cold]
    #[inline(never)]
    fn fill_entry<E>(
        entry: &mut DecodeCacheEntry,
        pc: u32,
        fill: impl FnOnce() -> Result<(DecodedInsn, u32), E>,
    ) -> Result<(), E> {
        let (insn, width) = fill()?;
        entry.tag = pc;
        entry.insn = insn;
        entry.width = width;
        Ok(())
    }

    /// Insert a decoded instruction into the cache.
    #[inline]
    pub fn insert(&mut self, pc: u32, insn: DecodedInsn, width: u32) {
        let idx = Self::index(pc);
        let entry = unsafe { self.entries.get_unchecked_mut(idx) };
        entry.tag = pc;
        entry.insn = insn;
        entry.width = width;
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
