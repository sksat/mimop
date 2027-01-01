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
        Insn::Atomic { rs1, kind, .. } => Some((reg(rs1), 4, kind != decode::AtomicKind::Lr)),
        Insn::Load { kind, rs1, imm, .. } => {
            Some((reg(rs1).wrapping_add(imm), 1 << ((kind as u8) & 3), false))
        }
        Insn::Store { kind, rs1, imm, .. } => {
            Some((reg(rs1).wrapping_add(imm), 1 << (kind as u8), true))
        }
        _ => None,
    }
}

pub fn debug_read_modify_write(raw: u32) -> bool {
    use decode::{AtomicKind, Insn};
    matches!(decode::decode(raw).insn,Insn::Atomic{kind,..} if !matches!(kind,AtomicKind::Lr|AtomicKind::Sc))
}

// RP2350 §3.8.5.4. These are debugger watches, independent of execute-only TDATA1.
#[test]
fn atomic_debug_access() {
    for (op, write, both) in [
        (2, false, false),
        (3, true, false),
        (0, true, true),
        (1, true, true),
    ] {
        let raw = op << 27 | 0xa02f;
        assert_eq!(debug_access(raw, u32::from), Some((1, 4, write)));
        assert_eq!(debug_read_modify_write(raw), both);
    }
}
