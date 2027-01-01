//! RISC-V cores with shared instruction decoding and integer operations.
mod cache;
mod decode;
mod exec;
pub mod hazard3;
pub mod qingke_v4;

pub use cache::DecodeCache;
pub use decode::Decoded;

/// Decode only on a debugger run with data comparators installed.
pub fn debug_access(raw: u32, reg: impl Fn(u8) -> u32) -> Option<(u32, u32, bool)> {
    decoded_access(decode::decode(raw), reg)
}

fn decoded_access(decoded: Decoded, reg: impl Fn(u8) -> u32) -> Option<(u32, u32, bool)> {
    use decode::Insn;
    match decoded.insn {
        Insn::Load { kind, rs1, imm, .. } => {
            Some((reg(rs1).wrapping_add(imm), 1 << ((kind as u8) & 3), false))
        }
        Insn::Store { kind, rs1, imm, .. } => {
            Some((reg(rs1).wrapping_add(imm), 1 << (kind as u8), true))
        }
        _ => None,
    }
}
