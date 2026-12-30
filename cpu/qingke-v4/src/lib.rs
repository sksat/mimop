//! QingKe V4C integer core.
mod pfic;
mod systick;
use mimop_hazard3::{decode::*, exec};
pub use pfic::Pfic;
pub use systick::SysTick;

pub trait Bus {
    fn access(&mut self, address: u32, bytes: usize, write: Option<u32>) -> Result<u32, String>;
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Hart {
    pub pfic: Pfic,
    pub pc: u32,
    pub x: [u32; 32],
    pub status: u32,
    pub epc: u32,
    pub cause: u32,
    pub tval: u32,
    pub vector: u32,
    pub intsyscr: u32,
    scratch: u32,
    corecfg: u32,
}
const MIE: u32 = 8;
const MPIE: u32 = 128;
const MPP: u32 = 0x1800;

impl Hart {
    fn csr(&mut self, addr: u16, kind: CsrKind, rs: u8) -> Result<u32, String> {
        use CsrKind::*;
        let v = if kind as u8 >= 5 {
            rs as u32
        } else {
            self.x[rs as usize]
        };
        let (reg, mask) = match addr {
            0x300 => (&mut self.status, MIE | MPIE | MPP),
            0x800 => (&mut self.status, MIE | MPIE),
            0x305 => (&mut self.vector, u32::MAX),
            0x340 => (&mut self.scratch, u32::MAX),
            0x341 => (&mut self.epc, !1),
            0x342 => (&mut self.cause, u32::MAX),
            0x343 => (&mut self.tval, u32::MAX),
            0x804 => (&mut self.intsyscr, 0x23),
            0xbc0 => (&mut self.corecfg, 31),
            0x301 if rs == 0 && !matches!(kind, Write | WriteImmediate) => return Ok(0x40901105),
            _ => return Err(format!("unsupported CSR {addr:#x}")),
        };
        let old = *reg & mask;
        let new = match kind {
            Write | WriteImmediate => v,
            Set | SetImmediate => old | v,
            Clear | ClearImmediate => old & !v,
        };
        if new & !mask != 0 && addr != 0x341 {
            return Err(format!("unsupported CSR {addr:#x} bits {new:#x}"));
        }
        *reg = (*reg & !mask) | (new & mask);
        Ok(old)
    }
    fn data(&mut self, b: &mut impl Bus, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        if !a.is_multiple_of(n as u32) {
            return Err(format!("misaligned access {a:#x}"));
        }
        if (0xe000e000..0xe000f000).contains(&a) {
            return self.pfic.access(a - 0xe000e000, n, w);
        }
        b.access(a, n, w)
    }
    pub fn step(&mut self, b: &mut impl Bus) -> Result<(), String> {
        use Insn::*;
        if self.boundary(b)? {
            return Ok(());
        }
        let pc = self.pc;
        let mut raw = b.access(pc, 2, None)?;
        if raw & 3 == 3 {
            raw |= b.access(pc.wrapping_add(2), 2, None)? << 16;
        }
        let d = decode(raw);
        // FENCE operands reserved for future use have no effect on this single hart.
        if raw & 0x707f == 0x0f {
            self.pc = pc.wrapping_add(4);
            return Ok(());
        }
        let mut next = pc.wrapping_add(d.len as u32);
        let x = &self.x;
        let r = |i: u8| x[i as usize];
        let unsupported = || {
            format!(
                "unsupported {} {raw:#x} at {pc:#x}",
                if d.len == 2 {
                    "compressed/XW"
                } else {
                    "instruction"
                }
            )
        };
        // Exclude Zcb before expansion to ordinary loads and arithmetic.
        if raw & 0xe003 == 0x8000 || raw & 0xfc03 == 0x9c01 {
            return Err(unsupported());
        }
        let (rd, value) = match d.insn {
            Lui { rd, imm } => (rd, imm),
            Auipc { rd, imm } => (rd, pc.wrapping_add(imm)),
            Jal { rd, imm } => {
                let link = next;
                next = pc.wrapping_add(imm);
                (rd, link)
            }
            Jalr { rd, rs1, imm } => {
                let link = next;
                next = r(rs1).wrapping_add(imm) & !1;
                (rd, link)
            }
            Branch {
                rs1,
                rs2,
                kind,
                imm,
            } => {
                if exec::branch_taken(kind, r(rs1), r(rs2)) {
                    next = pc.wrapping_add(imm)
                }
                (0, 0)
            }
            OpImm { rd, rs1, kind, imm } => (rd, exec::op_imm(kind, r(rs1), imm)),
            Op {
                rd,
                rs1,
                rs2,
                kind,
                sub,
            } => (rd, exec::op(kind, sub, r(rs1), r(rs2))),
            Load { rd, rs1, imm, kind } => {
                let v = self.data(b, r(rs1).wrapping_add(imm), 1 << (kind as u8 & 3), None)?;
                (
                    rd,
                    match kind {
                        LoadKind::Byte => v as i8 as u32,
                        LoadKind::Half => v as i16 as u32,
                        _ => v,
                    },
                )
            }
            Store {
                rs1,
                rs2,
                imm,
                kind,
            } => {
                self.data(b, r(rs1).wrapping_add(imm), 1 << kind as u8, Some(r(rs2)))?;
                (0, 0)
            }
            Atomic { rd, rs1, rs2, kind } => {
                let (a, v) = (r(rs1), r(rs2));
                if kind == AtomicKind::Sc {
                    self.data(b, a, 4, Some(v))?;
                    (rd, 0)
                } else {
                    let old = self.data(b, a, 4, None)?;
                    if kind != AtomicKind::Lr {
                        self.data(b, a, 4, Some(exec::amo(kind, old, v)))?;
                    }
                    (rd, old)
                }
            }
            Csr {
                rd,
                addr,
                rs1,
                kind,
            } => (rd, self.csr(addr, kind, rs1)?),
            Fence | FenceI => (0, 0),
            Mret => return self.resume(b),
            Ecall => return self.enter(b, 5, 11),
            Ebreak => return self.enter(b, 9, 3),
            Wfi => {
                self.wait();
                (0, 0)
            }
            _ => return Err(unsupported()),
        };
        if rd != 0 {
            self.x[rd as usize] = value
        }
        self.pc = next;
        Ok(())
    }
}
