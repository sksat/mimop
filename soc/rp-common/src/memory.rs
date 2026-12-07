/// Flat memory region with a base address and optional read-only flag.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FlatMemory {
    data: Vec<u8>,
    base: u32,
    read_only: bool,
}

impl FlatMemory {
    pub fn new(base: u32, size: usize, read_only: bool) -> Self {
        Self {
            data: vec![0; size],
            base,
            read_only,
        }
    }

    #[inline]
    pub fn base(&self) -> u32 {
        self.base
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    /// Mutable backing bytes for device models that share this memory array.
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }

    #[inline]
    pub fn size(&self) -> usize {
        self.data.len()
    }

    #[inline]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Check if an address falls within this memory region.
    #[inline]
    pub fn contains(&self, address: u32) -> bool {
        let offset = address.wrapping_sub(self.base) as usize;
        offset < self.data.len()
    }

    /// Load data at an absolute address (for initialization).
    pub fn load(&mut self, address: u32, data: &[u8]) {
        let offset = (address - self.base) as usize;
        self.data[offset..offset + data.len()].copy_from_slice(data);
    }

    // Take the last N bytes of the prefix ending at the access. Saturation
    // on wasm32 gives usize::MAX, outside any Vec<u8>, so the same slice
    // bounds check rejects both overflow and accesses beyond the memory.
    #[inline(always)]
    fn access_end<const N: usize>(&self, address: u32) -> usize {
        (address.wrapping_sub(self.base) as usize).saturating_add(N)
    }

    #[inline(always)]
    pub(crate) fn read_bytes<const N: usize>(&self, address: u32) -> Option<[u8; N]> {
        let end = self.access_end::<N>(address);
        self.data.get(..end)?.last_chunk().copied()
    }

    #[inline(always)]
    pub(crate) fn write_bytes<const N: usize>(&mut self, address: u32, value: [u8; N]) -> bool {
        if self.read_only {
            return false;
        }
        let end = self.access_end::<N>(address);
        let Some(bytes) = self
            .data
            .get_mut(..end)
            .and_then(|prefix| prefix.last_chunk_mut())
        else {
            return false;
        };
        *bytes = value;
        true
    }

    fn offset(&self, address: u32) -> Option<usize> {
        let offset = address.wrapping_sub(self.base) as usize;
        if offset < self.data.len() {
            Some(offset)
        } else {
            None
        }
    }

    #[inline]
    pub fn read8(&self, address: u32) -> Option<u8> {
        self.offset(address).map(|off| self.data[off])
    }

    #[inline]
    pub fn read16(&self, address: u32) -> Option<u16> {
        let off = self.offset(address)?;
        if off + 1 >= self.data.len() {
            return None;
        }
        Some(u16::from_le_bytes([self.data[off], self.data[off + 1]]))
    }

    #[inline]
    pub fn read32(&self, address: u32) -> Option<u32> {
        let off = self.offset(address)?;
        if off + 3 >= self.data.len() {
            return None;
        }
        Some(u32::from_le_bytes([
            self.data[off],
            self.data[off + 1],
            self.data[off + 2],
            self.data[off + 3],
        ]))
    }

    #[inline]
    pub fn write8(&mut self, address: u32, value: u8) -> bool {
        if self.read_only {
            return false;
        }
        if let Some(off) = self.offset(address) {
            self.data[off] = value;
            true
        } else {
            false
        }
    }

    /// Debug write — bypasses read-only flag.
    /// Used by DebugTarget::write_memory for software breakpoints in flash.
    pub fn debug_write8(&mut self, address: u32, value: u8) -> bool {
        if let Some(off) = self.offset(address) {
            self.data[off] = value;
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn write16(&mut self, address: u32, value: u16) -> bool {
        if self.read_only {
            return false;
        }
        let off = match self.offset(address) {
            Some(o) if o + 1 < self.data.len() => o,
            _ => return false,
        };
        let bytes = value.to_le_bytes();
        self.data[off] = bytes[0];
        self.data[off + 1] = bytes[1];
        true
    }

    #[inline]
    pub fn write32(&mut self, address: u32, value: u32) -> bool {
        if self.read_only {
            return false;
        }
        let off = match self.offset(address) {
            Some(o) if o + 3 < self.data.len() => o,
            _ => return false,
        };
        self.data[off..off + 4].copy_from_slice(&value.to_le_bytes());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_write_roundtrip() {
        let mut mem = FlatMemory::new(0x20000000, 1024, false);
        assert!(mem.write32(0x20000000, 0xDEADBEEF));
        assert_eq!(mem.read32(0x20000000), Some(0xDEADBEEF));
    }

    #[test]
    fn read_only_rejects_writes() {
        let mut mem = FlatMemory::new(0x00000000, 1024, true);
        mem.load(0x00000000, &[0x42]); // load bypasses read-only
        assert!(!mem.write8(0x00000000, 0xFF));
        assert_eq!(mem.read8(0x00000000), Some(0x42));
    }

    #[test]
    fn contains_checks() {
        let mem = FlatMemory::new(0x20000000, 1024, false);
        assert!(mem.contains(0x20000000));
        assert!(mem.contains(0x200003FF));
        assert!(!mem.contains(0x20000400));
        assert!(!mem.contains(0x10000000));
    }

    #[test]
    fn out_of_range_returns_none() {
        let mem = FlatMemory::new(0x20000000, 16, false);
        assert_eq!(mem.read8(0x10000000), None);
        assert_eq!(mem.read32(0x20000010), None);
    }
}
