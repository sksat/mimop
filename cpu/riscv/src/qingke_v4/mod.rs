//! QingKe V4C integer core.
mod decode;
mod pfic;
mod repeat;
mod systick;
use crate::{
    decode::{AtomicKind, CsrKind, Decoded, Insn, LoadKind},
    exec,
};
pub use decode::decode;
pub use pfic::Pfic;
pub use repeat::RepeatDetector;
pub use systick::SysTick;

/// Use the same compressed instruction assignments as execution.
pub fn debug_access(raw: u32, reg: impl Fn(u8) -> u32) -> Option<(u32, u32, bool)> {
    let decoded = decode(raw);
    match decoded.insn {
        Insn::Atomic { rs1, kind, .. } => Some((reg(rs1), 4, kind != AtomicKind::Lr)),
        _ => crate::decoded_access(decoded, reg),
    }
}

pub fn read_modify_write(raw: u32) -> bool {
    matches!(decode(raw).insn, Insn::Atomic {kind,..} if !matches!(kind, AtomicKind::Lr|AtomicKind::Sc))
}

/// Memory interface for instruction fetches and data transfers.
pub trait Bus {
    /// Fetch exactly one halfword so compressed instructions can end at a memory boundary.
    fn fetch_halfword(&mut self, pc: u32) -> Result<u32, String> {
        self.access(pc, 2, None)
    }

    /// Fetch one instruction. The upper half of a compressed one is zero.
    fn fetch(&mut self, pc: u32) -> Result<u32, String> {
        let low = self.fetch_halfword(pc)?;
        if low & 3 != 3 {
            return Ok(low);
        }
        Ok(low | self.fetch_halfword(pc.wrapping_add(2))? << 16)
    }

    /// Decode freshly fetched bits, optionally memoizing pure decoding.
    fn decode_instruction(&mut self, _pc: u32, raw: u32) -> Decoded {
        decode(raw)
    }

    /// Fetch one instruction as [`Self::fetch`] does, from memory that no store
    /// can change before the next peripheral access.
    fn quiet_fetch(&mut self, _pc: u32) -> Option<u32> {
        None
    }

    /// Access memory as [`Self::access`] does, or return `None` when the access
    /// fails or can affect anything but memory.
    fn quiet_access(&mut self, _address: u32, _bytes: usize, _write: Option<u32>) -> Option<u32> {
        None
    }

    /// Read or write a register or memory location in little-endian order.
    fn access(&mut self, address: u32, bytes: usize, write: Option<u32>) -> Result<u32, String>;
}

#[derive(serde::Serialize, serde::Deserialize, Default, Debug, Clone, PartialEq, Eq)]
/// Integer registers and machine-mode interrupt state.
pub struct Hart {
    /// Integrated interrupt controller.
    pub pfic: Pfic,
    /// Address of the next instruction.
    pub pc: u32,
    /// Integer register file indexed by architectural register number.
    pub x: [u32; 32],
    /// Machine status (mstatus).
    pub status: u32,
    /// Exception return address (mepc).
    pub epc: u32,
    /// Trap cause (mcause).
    pub cause: u32,
    /// Trap value (mtval).
    pub tval: u32,
    /// Trap vector base and mode (mtvec).
    pub vector: u32,
    /// Interrupt nesting and hardware stack configuration.
    pub intsyscr: u32,
    scratch: u32,
    corecfg: u32,
}
const MSTATUS: u16 = 0x300;
const GINTENR: u16 = 0x800;
const MTVEC: u16 = 0x305;
const MSCRATCH: u16 = 0x340;
const MEPC: u16 = 0x341;
const MCAUSE: u16 = 0x342;
const MTVAL: u16 = 0x343;
const INTSYSCR: u16 = 0x804;
const CORECFGR: u16 = 0xbc0;
const MISA: u16 = 0x301;
const CORECFGR_MASK: u32 = 31;
const MISA_V4C: u32 = 0x40901105;
const MIE: u32 = 8;
const MPIE: u32 = 128;
const MPP: u32 = 0x1800;

fn extend(kind: LoadKind, v: u32) -> u32 {
    match kind {
        LoadKind::Byte => v as i8 as u32,
        LoadKind::Half => v as i16 as u32,
        _ => v,
    }
}

impl Hart {
    fn csr(&mut self, addr: u16, kind: CsrKind, rs: u8) -> Result<u32, String> {
        use CsrKind::*;
        let v = if kind as u8 >= 5 {
            rs as u32
        } else {
            self.x[rs as usize]
        };
        let (reg, mask) = match addr {
            MSTATUS => (&mut self.status, MIE | MPIE | MPP),
            GINTENR => (&mut self.status, MIE | MPIE),
            MTVEC => (&mut self.vector, u32::MAX),
            MSCRATCH => (&mut self.scratch, u32::MAX),
            MEPC => (&mut self.epc, !1),
            MCAUSE => (&mut self.cause, u32::MAX),
            MTVAL => (&mut self.tval, u32::MAX),
            INTSYSCR => (&mut self.intsyscr, pfic::INTSYSCR_MASK),
            CORECFGR => (&mut self.corecfg, CORECFGR_MASK),
            MISA if rs == 0 && !matches!(kind, Write | WriteImmediate) => return Ok(MISA_V4C),
            _ => return Err(format!("unsupported CSR {addr:#x}")),
        };
        let old = *reg & mask;
        let new = match kind {
            Write | WriteImmediate => v,
            Set | SetImmediate => old | v,
            Clear | ClearImmediate => old & !v,
        };
        if new & !mask != 0 && addr != MEPC {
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

    /// Execute up to `budget` instructions that neither access a peripheral nor
    /// can cause an interrupt, stopping after a jump backward. Returns their
    /// number and the address of the last one.
    pub fn run_quiet(&mut self, b: &mut impl Bus, budget: u64) -> (u64, u32) {
        let mut last = self.pc;
        let mut count = 0;
        // Without a pending interrupt no CSR write can start a handler.
        if self.sleeping() || self.pfic.interrupt_pending() {
            return (count, last);
        }
        while count < budget {
            let pc = self.pc;
            let Some(raw) = b.quiet_fetch(pc) else { break };
            let d = b.decode_instruction(pc, raw);
            let mut next = pc.wrapping_add(d.len as u32);
            if let Some(target) = exec::register_op(&mut self.x, pc, d.insn, next) {
                next = target;
            } else {
                let (rd, value) = match d.insn {
                    Insn::Load { kind, rd, rs1, imm } => {
                        let a = self.x[rs1 as usize].wrapping_add(imm);
                        let n = 1 << (kind as u8 & 3);
                        if !a.is_multiple_of(n as u32) {
                            break;
                        }
                        let Some(v) = b.quiet_access(a, n, None) else {
                            break;
                        };
                        (rd, extend(kind, v))
                    }
                    Insn::Store {
                        kind,
                        rs1,
                        rs2,
                        imm,
                    } => {
                        let a = self.x[rs1 as usize].wrapping_add(imm);
                        let n = 1 << kind as u8;
                        if !a.is_multiple_of(n as u32)
                            || b.quiet_access(a, n, Some(self.x[rs2 as usize])).is_none()
                        {
                            break;
                        }
                        (0, 0)
                    }
                    Insn::Csr {
                        kind,
                        rd,
                        rs1,
                        addr,
                    } => {
                        let Ok(v) = self.csr(addr, kind, rs1) else {
                            break;
                        };
                        (rd, v)
                    }
                    _ => break,
                };
                if rd != 0 {
                    self.x[rd as usize] = value;
                }
            }
            self.pc = next;
            last = pc;
            count += 1;
            if next <= pc {
                break;
            }
        }
        (count, last)
    }

    /// Execute one instruction or handle a pending interrupt or sleep boundary.
    pub fn step(&mut self, b: &mut impl Bus) -> Result<(), String> {
        use Insn::*;
        if self.boundary(b)? {
            return Ok(());
        }
        let pc = self.pc;
        let raw = b.fetch(pc)?;
        let d = b.decode_instruction(pc, raw);
        let next = pc.wrapping_add(d.len as u32);
        if let Some(target) = exec::register_op(&mut self.x, pc, d.insn, next) {
            self.pc = target;
            return Ok(());
        }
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
        let (rd, value) = match d.insn {
            Load { rd, rs1, imm, kind } => {
                let v = self.data(b, r(rs1).wrapping_add(imm), 1 << (kind as u8 & 3), None)?;
                (rd, extend(kind, v))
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

impl Hart {
    pub fn debug_read(&self, r: u16) -> Option<u32> {
        match r {
            0..=31 => Some(self.x[r as usize]),
            32 => Some(self.pc),
            _ => self.clone().csr(r, CsrKind::Set, 0).ok(),
        }
    }
    pub fn debug_write(&mut self, r: u16, v: u32) -> bool {
        match r {
            0 => {}
            1..=31 => self.x[r as usize] = v,
            32 => self.pc = v & !1,
            _ => {
                let saved = self.x[1];
                self.x[1] = v;
                let ok = self.csr(r, CsrKind::Write, 1).is_ok();
                self.x[1] = saved;
                return ok;
            }
        }
        true
    }
}
