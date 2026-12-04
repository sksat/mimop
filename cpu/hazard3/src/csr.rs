//! Machine CSR address map and access policy.
//!
//! Xh3 CSR groups can be added here without coupling instruction decoding to
//! the register implementation.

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
    (0x310, Access::ReadWrite),
    (0x320, Access::ReadWrite),
    (0x340, Access::ReadWrite),
    (0x341, Access::ReadWrite),
    (0x342, Access::ReadWrite),
    (0x343, Access::ReadWrite),
    (0x344, Access::ReadWrite),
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
        0xb03..=0xb1f | 0xb83..=0xb9f | 0x323..=0x33f => Some(Access::ReadWrite),
        _ => None,
    }
}
