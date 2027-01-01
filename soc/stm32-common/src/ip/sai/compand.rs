//! G.711 with the SAI's 13-bit A-law and 14-bit µ-law FIFO representations.
use super::Block;
impl Block {
    fn coding(&self) -> Option<(bool, u32, u32)> {
        if self.protocol() != 0 || self.cfg[1] & 0x8000 == 0 {
            return None;
        }
        let a = self.cfg[1] & 0x4000 != 0;
        let mask = if a { 0x1fff } else { 0x3fff };
        Some((a, mask, u32::from(self.cfg[1] & 0x2000 != 0)))
    }
    pub(super) fn compress(&self, v: u32) -> u32 {
        let Some((a, mask, cpl)) = self.coding() else {
            return v;
        };
        let negative = v & (mask / 2 + 1) != 0;
        let magnitude = if negative {
            (!v & mask) + cpl
        } else {
            v & mask
        };
        let (code, xor) = if a {
            let x = magnitude.min(4095);
            let segment = x.max(1).ilog2().saturating_sub(4);
            (segment << 4 | ((x >> segment.max(1)) & 15), 0xd5)
        } else {
            let x = (magnitude + 33).min(8191);
            let segment = x.ilog2() - 5;
            (segment << 4 | ((x >> (segment + 1)) & 15), 0xff)
        };
        code ^ xor ^ (u32::from(negative) << 7)
    }
    pub(super) fn expand(&self, v: u32) -> u32 {
        let Some((a, mask, cpl)) = self.coding() else {
            return v;
        };
        let code = v ^ if a { 0xd5 } else { 0xff };
        let segment = (code >> 4) & 7;
        let m = (code & 15) * 2 + 1;
        let magnitude = if a {
            if segment == 0 {
                m
            } else {
                (32 + m) << (segment - 1)
            }
        } else {
            ((32 + m) << segment) - 33
        };
        if code & 128 == 0 {
            magnitude
        } else {
            (!magnitude).wrapping_add(cpl) & mask
        }
    }
}
