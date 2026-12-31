//! RP2350 SHA-256 block accelerator, datasheet §12.13. Reset with the SHA256
//! RESETS bit (and therefore on chip and watchdog reset).
use sha2::block_api::compress256;

const IV: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sha256 {
    csr: u32,
    digest: [u32; 8],
    block: Vec<u8>,
    ready_at: u64,
    requests: u8,
}
impl Default for Sha256 {
    fn default() -> Self {
        Self {
            csr: 0x1206,
            digest: [0; 8],
            block: Vec::new(),
            ready_at: 0,
            requests: 0,
        }
    }
}
impl Sha256 {
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0 => self.csr,
            0x08..=0x24 if offset & 3 == 0 => self.digest[((offset - 8) / 4) as usize],
            _ => 0,
        }
    }

    pub fn dreq(&self) -> bool {
        self.requests != 0
    }
    fn request_block(&mut self) {
        self.requests = match (self.csr >> 8) & 3 {
            0 => 64,
            1 => 32,
            2 => 16,
            _ => 0,
        };
    }
    pub(crate) fn defer(&mut self, n: u64) {
        if self.ready_at != 0 {
            self.ready_at = self.ready_at.saturating_add(n);
        }
    }
    pub fn sync(&mut self, now: u64) {
        if self.ready_at != 0 && now >= self.ready_at {
            self.ready_at = 0;
            self.csr |= 6;
            self.request_block();
        }
    }
    pub fn write(&mut self, offset: u32, value: u32) {
        self.write_at(0, offset, value)
    }
    pub fn write_at(&mut self, now: u64, offset: u32, value: u32) {
        self.sync(now);
        if offset == 4 {
            self.push(now, &value.to_le_bytes());
            return;
        }
        if offset != 0 {
            return;
        }
        self.csr = (self.csr & !0x1300 & !(value & 16)) | (value & 0x1300);
        if value & 1 != 0 {
            self.digest = IV;
            self.block.clear();
            self.ready_at = 0;
            self.csr |= 6;
        }
        if self.block.is_empty() && self.ready_at == 0 {
            self.request_block();
        }
    }
    // §12.13.4. Swap after assembling each word, including narrow writes.
    pub fn push(&mut self, now: u64, bytes: &[u8]) {
        self.sync(now);
        if self.csr & 2 == 0 || self.block.len() + bytes.len() > 64 {
            self.csr |= 16;
            return;
        }
        self.requests = self.requests.saturating_sub(1);
        self.block.extend_from_slice(bytes);
        self.csr &= !4;
        if self.block.len() == 64 {
            if self.csr & 0x1000 == 0 {
                for w in self.block.as_chunks_mut::<4>().0 {
                    w.reverse();
                }
            }
            let block: [u8; 64] = self.block.as_slice().try_into().unwrap();
            compress256(&mut self.digest, &[block]);
            self.block.clear();
            self.requests = 0;
            self.csr &= !2;
            self.ready_at = now.saturating_add(57);
        }
    }
}
impl mimop::state::RestoreState for Sha256 {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn abc_one_block_matches_sha256() {
        let mut sha = Sha256::default();
        assert_eq!(sha.read(0), 0x1206);
        sha.write(0, 0x1207);
        let mut block = [0u8; 64];
        block[..3].copy_from_slice(b"abc");
        block[3] = 0x80;
        block[63] = 24;
        for bytes in block.as_chunks().0 {
            sha.write(4, u32::from_le_bytes(*bytes));
        }
        assert_eq!(sha.read(0) & 6, 0);
        sha.sync(57);
        assert_eq!(sha.read(0) & 6, 6);
        assert_eq!(sha.read(8), 0xba78_16bf);
        assert_eq!(sha.read(0x24), 0xf200_15ad);
    }
}
