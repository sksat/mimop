//! Encoding-tagged flash decode cache. Flash remains public, so both fetched words
//! are part of the tag and no mutation hook is required.
use super::decode::{self, Decoded, DecodedInsn};
use super::state::AvrCpuState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Pure,
    Mem,
    Stack,
    CpuIo,
    Slow,
}

#[derive(Clone, Copy)]
pub struct Entry {
    tag: u32,
    pub decoded: Decoded,
    pub class: Class,
    pub always_eligible: bool,
}

pub struct DecodeCache {
    entries: Box<[Entry]>,
    overflow: Entry,
}

impl Default for DecodeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DecodeCache {
    pub fn new() -> Self {
        // (0, 0) decodes to NOP, so an all-zero tag is a valid entry rather
        // than a sentinel; the first fetch of (0, 0) is already correct.
        let empty = Entry {
            tag: 0,
            decoded: decode::decode(0, 0),
            class: Class::Pure,
            always_eligible: true,
        };
        Self {
            entries: vec![empty; 16 * 1024].into_boxed_slice(),
            overflow: empty,
        }
    }

    /// `packed` holds both fetched words: word1 in the low half, word2 in the
    /// high half. Tagging both words keeps 2-word instructions distinct when
    /// flash is rewritten in place.
    #[inline]
    pub fn get(&mut self, pc: usize, packed: u32) -> &Entry {
        match self.entries.get_mut(pc) {
            Some(e) if e.tag == packed => e,
            Some(e) => Self::refill(e, packed),
            // A caller can replace the public flash vector with a larger one.
            // Addresses beyond the device's 16K-word flash remain executable,
            // but do not occupy a cache slot belonging to a real flash address.
            None => Self::overflow_fill(&mut self.overflow, packed),
        }
    }

    #[cold]
    fn refill(entry: &mut Entry, packed: u32) -> &mut Entry {
        let decoded = decode::decode(packed as u16, (packed >> 16) as u16);
        let class = classify(decoded.insn);
        *entry = Entry {
            tag: packed,
            decoded,
            class,
            always_eligible: matches!(class, Class::Pure | Class::CpuIo),
        };
        entry
    }

    #[cold]
    #[inline(never)]
    fn overflow_fill(overflow: &mut Entry, packed: u32) -> &Entry {
        let decoded = decode::decode(packed as u16, (packed >> 16) as u16);
        let class = classify(decoded.insn);
        *overflow = Entry {
            tag: 0,
            decoded,
            class,
            always_eligible: matches!(class, Class::Pure | Class::CpuIo),
        };
        overflow
    }
}

fn classify(insn: DecodedInsn) -> Class {
    use DecodedInsn::*;
    match insn {
        LdX { .. }
        | LdXInc { .. }
        | LdXDec { .. }
        | LdYInc { .. }
        | LdYDec { .. }
        | LddY { .. }
        | LdZInc { .. }
        | LdZDec { .. }
        | LddZ { .. }
        | StX { .. }
        | StXInc { .. }
        | StXDec { .. }
        | StYInc { .. }
        | StYDec { .. }
        | StdY { .. }
        | StZInc { .. }
        | StZDec { .. }
        | StdZ { .. }
        | Lds { .. }
        | Sts { .. } => Class::Mem,
        Push { .. } | Pop { .. } | Call { .. } | Rcall { .. } | Icall | Ret | Reti => Class::Stack,
        In { a: 0x3d..=0x3f, .. } | Out { a: 0x3d..=0x3f, .. } => Class::CpuIo,
        In { .. }
        | Out { .. }
        | Sbi { .. }
        | Cbi { .. }
        | Sbic { .. }
        | Sbis { .. }
        | Spm
        | Lpm
        | LpmZ { .. }
        | LpmZInc { .. }
        | Wdr
        | Sleep
        | Break
        | Unknown { .. } => Class::Slow,
        _ => Class::Pure,
    }
}

fn sram(addr: u16) -> bool {
    (0x0100..0x0900).contains(&addr)
}

pub(crate) fn mem_address(insn: DecodedInsn, cpu: &AvrCpuState) -> u16 {
    use DecodedInsn::*;
    match insn {
        LdX { .. } | LdXInc { .. } | StX { .. } | StXInc { .. } => cpu.x_reg(),
        LdXDec { .. } | StXDec { .. } => cpu.x_reg().wrapping_sub(1),
        LdYInc { .. } | StYInc { .. } => cpu.y_reg(),
        LdYDec { .. } | StYDec { .. } => cpu.y_reg().wrapping_sub(1),
        LddY { q, .. } | StdY { q, .. } => cpu.y_reg().wrapping_add(q as u16),
        LdZInc { .. } | StZInc { .. } => cpu.z_reg(),
        LdZDec { .. } | StZDec { .. } => cpu.z_reg().wrapping_sub(1),
        LddZ { q, .. } | StdZ { q, .. } => cpu.z_reg().wrapping_add(q as u16),
        Lds { k, .. } | Sts { k, .. } => k,
        _ => unreachable!(),
    }
}

pub fn eligible(class: Class, insn: DecodedInsn, cpu: &AvrCpuState) -> bool {
    use DecodedInsn::*;
    match class {
        Class::Pure | Class::CpuIo => true,
        Class::Slow => false,
        Class::Mem => sram(mem_address(insn, cpu)),
        Class::Stack => match insn {
            Push { .. } => sram(cpu.sp),
            Pop { .. } => sram(cpu.sp.wrapping_add(1)),
            Call { .. } | Rcall { .. } | Icall => sram(cpu.sp) && sram(cpu.sp.wrapping_sub(1)),
            Ret | Reti => sram(cpu.sp.wrapping_add(1)) && sram(cpu.sp.wrapping_add(2)),
            _ => unreachable!(),
        },
    }
}

/// The decoder's two-word encodings are determined entirely by word one.
pub fn skip_words(word: u16) -> u8 {
    if word & 0xfe0e == 0x940c
        || word & 0xfe0e == 0x940e
        || word & 0xfe0f == 0x9000
        || word & 0xfe0f == 0x9200
    {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(word1: u16, word2: u16) -> u32 {
        u32::from(word1) | (u32::from(word2) << 16)
    }

    #[test]
    fn skip_length_matches_decoder_for_every_word() {
        for word in u16::MIN..=u16::MAX {
            assert_eq!(
                skip_words(word),
                decode::decode(word, 0).words,
                "{word:#06x}"
            );
        }
    }

    #[test]
    fn cache_slot_size_is_bounded() {
        let bytes = std::mem::size_of::<Entry>();
        assert!(bytes <= 24);
    }

    #[test]
    fn fresh_cache_zero_tag_is_a_valid_zero_word_entry() {
        let mut cache = DecodeCache::new();
        let zero = decode::decode(0, 0);
        for pc in [0, 1, 16 * 1024 - 1] {
            assert_eq!(cache.get(pc, pack(0, 0)).decoded, zero, "pc {pc}");
        }
        let word = 0xEF0Fu16;
        assert_eq!(cache.get(0, pack(word, 0)).decoded, decode::decode(word, 0));
    }

    #[test]
    fn second_word_rewrite_invalidates_cached_entry() {
        let mut cache = DecodeCache::new();
        let word1 = 0x9100u16;
        let first = cache.get(0, pack(word1, 0x0100)).decoded;
        assert_eq!(first, decode::decode(word1, 0x0100));
        let second = cache.get(0, pack(word1, 0x0200)).decoded;
        assert_eq!(second, decode::decode(word1, 0x0200));
        assert_ne!(second, first);
    }

    #[test]
    fn overflow_pc_does_not_disturb_indexed_slot() {
        let mut cache = DecodeCache::new();
        let slot_word = 0xEF0Fu16;
        let slot = cache.get(0, pack(slot_word, 0)).decoded;
        let overflow_word = 0xE10Fu16;
        assert_eq!(
            cache.get(16 * 1024, pack(overflow_word, 0)).decoded,
            decode::decode(overflow_word, 0)
        );
        assert_eq!(cache.get(0, pack(slot_word, 0)).decoded, slot);
        assert_ne!(slot, decode::decode(overflow_word, 0));
    }
}
