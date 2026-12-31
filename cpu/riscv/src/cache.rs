use crate::decode::{Decoded, decode};

/// Direct-mapped memo of pure decoding. A hit requires identical freshly
/// fetched encoding; a 16-bit tag ignores the following halfword. Thus code
/// stores require no invalidation, and independent harts can share a cache.
pub struct DecodeCache {
    slots: [Option<(u32, Decoded)>; 1024],
}
impl Default for DecodeCache {
    fn default() -> Self {
        Self {
            slots: [None; 1024],
        }
    }
}
impl DecodeCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn get(&mut self, pc: u32, raw: u32) -> Decoded {
        self.get_with(pc, raw, decode)
    }

    /// Like [`Self::get`] for a core whose encodings `decode` knows. One cache
    /// must always be used with the same function.
    #[inline]
    pub fn get_with(&mut self, pc: u32, raw: u32, decode: fn(u32) -> Decoded) -> Decoded {
        let tag = if raw & 3 == 3 { raw } else { raw & 0xffff };
        let slot = &mut self.slots[((pc >> 1) as usize) & 1023];
        if let Some((old, d)) = slot
            && *old == tag
        {
            return *d;
        }
        let d = decode(tag);
        *slot = Some((tag, d));
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_matches() {
        let mut c = DecodeCache::new();
        for raw in [0, 1, 0x9002, 0x00500513, 0x00100073] {
            assert_eq!(c.get(0, raw), decode(raw));
        }
    }
}
