//! Machine CSR address map and access policy.
//!
//! Xh3 CSR groups can be added here without coupling instruction decoding to
//! the register implementation.

use crate::Hart;
use crate::Priv;

#[derive(Clone, Copy)]
pub(crate) enum Access {
    ReadOnly,
    ReadWrite,
}

const STANDARD: &[(u16, Access)] = &[
    (0x300, Access::ReadWrite),
    (0x301, Access::ReadWrite),
    (0x304, Access::ReadWrite),
    (0x305, Access::ReadWrite),
    (0x306, Access::ReadWrite),
    (0x30a, Access::ReadWrite),
    (0x31a, Access::ReadWrite),
    (0x310, Access::ReadWrite),
    (0x320, Access::ReadWrite),
    (0x340, Access::ReadWrite),
    (0x341, Access::ReadWrite),
    (0x342, Access::ReadWrite),
    (0x343, Access::ReadWrite),
    (0x344, Access::ReadWrite),
    (0xbd0, Access::ReadWrite),
    (0xbe0, Access::ReadWrite),
    (0xbe1, Access::ReadWrite),
    (0xbe2, Access::ReadWrite),
    (0xbe3, Access::ReadWrite),
    (0xbe4, Access::ReadWrite),
    (0xbe5, Access::ReadWrite),
    (0xbf0, Access::ReadWrite),
    (0xb00, Access::ReadWrite),
    (0xb02, Access::ReadWrite),
    (0xb80, Access::ReadWrite),
    (0xb82, Access::ReadWrite),
    (0xc00, Access::ReadOnly),
    (0xc02, Access::ReadOnly),
    (0xc80, Access::ReadOnly),
    (0xc82, Access::ReadOnly),
    (0xf11, Access::ReadOnly),
    (0xf12, Access::ReadOnly),
    (0xf13, Access::ReadOnly),
    (0xf14, Access::ReadOnly),
    (0xf15, Access::ReadOnly),
];

pub(crate) fn access(address: u16) -> Option<Access> {
    if let Some((_, access)) = STANDARD.iter().find(|(a, _)| *a == address) {
        return Some(*access);
    }
    match address {
        0xb03..=0xb1f | 0xb83..=0xb9f | 0x323..=0x33f | 0x3a0..=0x3a3 | 0x3b0..=0x3bf => {
            Some(Access::ReadWrite)
        }
        _ => None,
    }
}

impl Hart {
    pub(crate) fn csr_accessible(&self, a: u16) -> bool {
        if self.privilege == Priv::Machine {
            return true;
        }
        if a & 0x300 != 0 {
            return false;
        }
        match a {
            0xc00 | 0xc80 => self.mcounteren & 1 != 0,
            0xc02 | 0xc82 => self.mcounteren & 4 != 0,
            _ => false,
        }
    }
    /// Side-effect-free CSR inspection; `None` means illegal/unimplemented.
    pub fn csr_read_debug(&self, a: u16) -> Option<u32> {
        self.csr_read(a)
    }
    pub(crate) fn csr_read(&self, a: u16) -> Option<u32> {
        self.csr_read_indexed(a, 0, false)
    }
    pub(crate) fn csr_read_indexed(&self, a: u16, raw: u32, clearts: bool) -> Option<u32> {
        access(a)?;
        Some(match a {
            0xbe0..=0xbe5 => self.irq.read(a, raw, self.mie, clearts),
            0xbf0 => self.msleep,
            0x300 => self.mstatus,
            0x301 => 0x4090_1105,
            0x306 => self.mcounteren,
            0x30a | 0x31a => 0,
            0x3a0..=0x3a3 | 0x3b0..=0x3bf | 0xbd0 => self.pmp.read(a),
            0x304 => self.mie,
            0x305 => self.mtvec,
            0x340 => self.mscratch,
            0x341 => self.mepc,
            0x342 => self.mcause,
            0x343 => 0,
            0x344 => self.mip,
            0x310 => 0,
            0x320 => self.inhibit,
            0xb00 | 0xc00 => self.mcycle as u32,
            0xb02 | 0xc02 => self.minstret as u32,
            0xb80 | 0xc80 => (self.mcycle >> 32) as u32,
            0xb82 | 0xc82 => (self.minstret >> 32) as u32,
            0xb03..=0xb1f | 0xb83..=0xb9f | 0x323..=0x33f => 0,
            0xf11 => self.cfg.mvendorid,
            0xf12 => 0x1b,
            0xf13 => self.cfg.mimpid,
            0xf14 => self.cfg.mhartid,
            0xf15 => self.cfg.mconfigptr,
            _ => unreachable!("CSR address map and value dispatch must agree"),
        })
    }
    pub(crate) fn csr_writable(a: u16) -> bool {
        matches!(access(a), Some(Access::ReadWrite))
    }
    /// Write a modeled CSR for setup. Returns false when the address is not writable.
    pub fn csr_write_debug(&mut self, a: u16, v: u32) -> bool {
        if !Self::csr_writable(a) {
            return false;
        }
        self.csr_write(a, v);
        true
    }
    pub(crate) fn csr_write(&mut self, a: u16, v: u32) {
        self.csr_write_indexed(a, v, 0, false);
    }
    pub(crate) fn csr_write_indexed(&mut self, a: u16, v: u32, raw: u32, clearts: bool) {
        match a {
            0xbe0..=0xbe5 => {
                if a == 0xbe5 {
                    self.mie = (self.mie | ((v & 8) << 4) | ((v & 4) << 1))
                        & if clearts { !0x88 } else { !0 };
                }
                self.irq.write(a, v, raw);
                self.refresh_irq();
            }
            0xbf0 => self.msleep = v & 7,
            0x300 => {
                // hazard3_csr.v:216-222: MPP is a single bit replicated on read.
                self.mstatus =
                    v & (0x88 | (1 << 17) | (1 << 21)) | if v & 0x1000 != 0 { 0x1800 } else { 0 };
                self.refresh_mem_check();
            }
            0x306 => self.mcounteren = v & 7,
            0x3a0..=0x3a3 | 0x3b0..=0x3bf | 0xbd0 => {
                self.pmp.write(a, v);
                self.refresh_mem_check();
            }
            0x304 => self.mie = v & 0x888,
            0x305 => {
                self.mtvec = (self.mtvec & !self.cfg.mtvec_wmask) | (v & self.cfg.mtvec_wmask & !2)
            }
            0x340 => self.mscratch = v,
            0x341 => self.mepc = v & !1,
            0x342 => self.mcause = v & 0x8000_000f,
            0x320 => self.inhibit = v & 5,
            0xb00 => self.mcycle = (self.mcycle & !0xffff_ffff) | v as u64,
            0xb80 => self.mcycle = (self.mcycle & 0xffff_ffff) | ((v as u64) << 32),
            0xb02 => self.minstret = (self.minstret & !0xffff_ffff) | v as u64,
            0xb82 => self.minstret = (self.minstret & 0xffff_ffff) | ((v as u64) << 32),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Hazard3Config;
    #[test]
    fn csr_legality() {
        let mut h = Hart::new(Hazard3Config::default());
        assert_eq!(h.csr_read_debug(0x301), Some(0x40901105));
        assert!(!h.csr_write_debug(0xf11, 1));
        assert!(h.csr_write_debug(0x344, !0));
        assert_eq!(h.csr_read_debug(0x344), Some(0));
        assert_eq!(h.csr_read_debug(0x3a0), Some(0));
    }
}
