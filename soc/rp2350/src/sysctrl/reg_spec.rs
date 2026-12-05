//! Shared register-spec helpers for spec-table based blocks.

use essiun_rp_common::write_kind::WriteKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RegSpec {
    pub(super) offset: u32,
    pub(super) reset: u32,
    pub(super) writable: u32,
}

pub(super) fn spec_read(regs: &[u32], specs: &[RegSpec], off: u32) -> u32 {
    if specs.iter().any(|spec| spec.offset == off) {
        regs[(off / 4) as usize]
    } else {
        0
    }
}

pub(super) fn spec_write(regs: &mut [u32], specs: &[RegSpec], off: u32, val: u32, kind: WriteKind) {
    if let Some(spec) = specs.iter().find(|spec| spec.offset == off) {
        let reg = &mut regs[(off / 4) as usize];
        *reg = (*reg & !spec.writable) | (kind.apply(*reg, val) & spec.writable);
    }
}
