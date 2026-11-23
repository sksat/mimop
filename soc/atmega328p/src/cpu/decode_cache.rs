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
    tag: u64,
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
        let empty = Entry {
            tag: 1 << 32,
            decoded: decode::decode(0, 0),
            class: Class::Pure,
            always_eligible: true,
        };
        Self {
            entries: vec![empty; 16 * 1024].into_boxed_slice(),
            overflow: empty,
        }
    }

    pub fn get(&mut self, pc: usize, word1: u16, word2: u16) -> &Entry {
        // A caller can replace the public flash vector with a larger one.
        // Addresses beyond the device's 16K-word flash remain executable, but
        // do not occupy a cache slot belonging to a real flash address.
        if pc >= 16 * 1024 {
            let decoded = decode::decode(word1, word2);
            let class = classify(decoded.insn);
            self.overflow = Entry {
                tag: 0,
                decoded,
                class,
                always_eligible: matches!(class, Class::Pure | Class::CpuIo),
            };
            return &self.overflow;
        }
        let tag = u64::from(word1) | (u64::from(word2) << 16);
        let entry = &mut self.entries[pc];
        if entry.tag == tag {
            return entry;
        }
        let decoded = decode::decode(word1, word2);
        let class = classify(decoded.insn);
        *entry = Entry {
            tag,
            decoded,
            class,
            always_eligible: matches!(class, Class::Pure | Class::CpuIo),
        };
        entry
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

pub fn eligible(class: Class, insn: DecodedInsn, cpu: &AvrCpuState) -> bool {
    use DecodedInsn::*;
    match class {
        Class::Pure | Class::CpuIo => true,
        Class::Slow => false,
        Class::Mem => {
            let addr = match insn {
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
            };
            sram(addr)
        }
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
}
