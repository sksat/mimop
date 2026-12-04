//! Standalone Hazard3 RV32IMAC, Zicsr and Zifencei M-mode interpreter.
//!
//! Instruction fetch reads live bus bytes on every step; buses must return
//! stores already made to executable memory. Timing is approximated as one
//! cycle per active step; `mcycle` does not advance during WFI sleep without
//! a wake event. RP2350 integration and its additional Zba/Zbb/Zbs/
//! Zbkb, Zcb/Zcmp, Xh3, U-mode/PMP, Xh3irq and debug features are future work.
//! The real RP2350 reports `misa = 0x40901105` (U and X); this standalone
//! implementation reports only its implemented extensions, `0x40001105`.

pub mod decode;
use decode::{Decoded, Insn, decode};
use essiun_core::bus::{AccessWidth, BusAccessor};

/// Integration-specific constant CSR and reset values.
#[derive(Debug, Clone, Copy)]
pub struct Hazard3Config {
    pub mhartid: u32,
    pub mvendorid: u32,
    pub mimpid: u32,
    pub mconfigptr: u32,
    pub reset_vector: u32,
    pub mtvec_reset: u32,
    pub mtvec_wmask: u32,
}
impl Default for Hazard3Config {
    fn default() -> Self {
        Self {
            mhartid: 0,
            mvendorid: 0,
            mimpid: 0x0101_0100,
            mconfigptr: 0,
            reset_vector: 0,
            mtvec_reset: 0,
            mtvec_wmask: !2,
        }
    }
}
impl Hazard3Config {
    /// RP2350 identity; its SoC reset and trap vector will be configured by
    /// the integration layer.
    pub fn rp2350(hartid: u32) -> Self {
        Self {
            mhartid: hartid,
            mvendorid: 0x493,
            mimpid: 0x86fc4e3f,
            ..Self::default()
        }
    }
}

/// An instruction result. Traps set `mepc` to the instruction start and
/// redirect `pc`; retry leaves architectural state and `pc` unchanged.
/// Every active step advances enabled `mcycle`; `Retired` and ECALL/EBREAK traps advance enabled
/// `minstret`; other traps and retries do not. WFI sleep with no wake event does no work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    Retired,
    Trap { mcause: u32 },
    AmoRetry,
    Sleeping,
}

/// Direct-mapped memo of pure decoding. A hit requires identical freshly
/// fetched encoding; a 16-bit tag ignores the following halfword. Thus code
/// stores require no invalidation, and independent harts can share a cache.
pub struct DecodeCache {
    slots: [Option<(u32, Decoded)>; 1024],
}
impl Default for DecodeCache {
    fn default() -> Self {
        Self {
            slots: [None; 1024],
        }
    }
}
impl DecodeCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn get(&mut self, pc: u32, raw: u32) -> Decoded {
        let tag = if raw & 3 == 3 { raw } else { raw & 0xffff };
        let slot = &mut self.slots[((pc >> 1) as usize) & 1023];
        if let Some((old, d)) = slot
            && *old == tag
        {
            return *d;
        }
        let d = decode(tag);
        *slot = Some((tag, d));
        d
    }
}

/// Architectural state for one Hazard3 hart.
#[derive(Debug, Clone, Copy)]
enum Fault {
    Trap(u32),
    AmoRetry,
}

pub struct Hart {
    cfg: Hazard3Config,
    x: [u32; 32],
    pc: u32,
    mstatus: u32,
    mie: u32,
    mip: u32,
    mtvec: u32,
    mscratch: u32,
    mepc: u32,
    mcause: u32,
    inhibit: u32,
    mcycle: u64,
    minstret: u64,
    reservation: bool,
    sleeping: bool,
}
impl Hart {
    pub fn new(cfg: Hazard3Config) -> Self {
        Self {
            pc: cfg.reset_vector,
            mtvec: cfg.mtvec_reset & !2,
            cfg,
            x: [0; 32],
            mstatus: 0x1800,
            mie: 0,
            mip: 0,
            mscratch: 0,
            mepc: 0,
            mcause: 0,
            inhibit: 5,
            mcycle: 0,
            minstret: 0,
            reservation: false,
            sleeping: false,
        }
    }
    pub fn pc(&self) -> u32 {
        self.pc
    }
    pub fn set_pc(&mut self, pc: u32) {
        self.pc = pc
    }
    pub fn reg(&self, i: usize) -> u32 {
        self.x[i]
    }
    pub fn set_reg(&mut self, i: usize, v: u32) {
        if i != 0 {
            self.x[i] = v
        }
    }
    pub fn set_irq_lines(&mut self, msip: bool, mtip: bool, meip: bool) {
        self.mip = (u32::from(msip) << 3) | (u32::from(mtip) << 7) | (u32::from(meip) << 11)
    }
    /// Side-effect-free CSR inspection; `None` means illegal/unimplemented.
    pub fn csr_read_debug(&self, a: u16) -> Option<u32> {
        self.csr_read(a)
    }
    fn csr_read(&self, a: u16) -> Option<u32> {
        Some(match a {
            0x300 => self.mstatus,
            0x301 => 0x4000_1105,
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
            _ => return None,
        })
    }
    fn csr_writable(a: u16) -> bool {
        matches!(a,0x300|0x301|0x304|0x305|0x310|0x320|0x340..=0x344|0xb00|0xb02|0xb80|0xb82|0xb03..=0xb1f|0xb83..=0xb9f|0x323..=0x33f)
    }
    /// Write a modeled CSR for setup. Returns false when the address is not writable.
    pub fn csr_write_debug(&mut self, a: u16, v: u32) -> bool {
        if !Self::csr_writable(a) {
            return false;
        }
        self.csr_write(a, v);
        true
    }
    fn csr_write(&mut self, a: u16, v: u32) {
        match a {
            0x300 => self.mstatus = (self.mstatus & !0x88) | (v & 0x88) | 0x1800,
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
    fn trap(&mut self, cause: u32) -> StepOutcome {
        self.mepc = self.pc;
        self.mcause = cause;
        self.mstatus = (self.mstatus & !0x88) | ((self.mstatus & 8) << 4) | 0x1800;
        let vector = if cause >> 31 != 0 && self.mtvec & 1 != 0 {
            (cause & 15) << 2
        } else {
            0
        };
        self.pc = (self.mtvec & !3) | vector;
        StepOutcome::Trap { mcause: cause }
    }
    fn cycle(&mut self) {
        if self.inhibit & 1 == 0 {
            self.mcycle = self.mcycle.wrapping_add(1)
        }
    }
    fn retire(&mut self, suppress_cycle: bool, suppress_instret: bool, old_inhibit: u32) {
        if !suppress_cycle && old_inhibit & 1 == 0 {
            self.mcycle = self.mcycle.wrapping_add(1)
        }
        if !suppress_instret && old_inhibit & 4 == 0 {
            self.minstret = self.minstret.wrapping_add(1)
        }
    }
    /// Execute one instruction or take an enabled interrupt. An AMO with a
    /// failed exclusive write retries on the next call without committing.
    pub fn step<Ctx, B: BusAccessor<Ctx>>(
        &mut self,
        bus: &mut B,
        ctx: &Ctx,
        cache: &mut DecodeCache,
    ) -> StepOutcome {
        let pending = self.mie & self.mip;
        if self.sleeping && pending == 0 {
            return StepOutcome::Sleeping;
        }
        self.sleeping = false;
        if self.mstatus & 8 != 0 && pending != 0 {
            let cause = if pending & 0x800 != 0 {
                11
            } else if pending & 8 != 0 {
                3
            } else {
                7
            };
            let o = self.trap(0x8000_0000 | cause);
            self.cycle();
            return o;
        }
        let hw = match bus.fetch16(ctx, self.pc) {
            Ok(v) => v,
            Err(_) => {
                let o = self.trap(1);
                self.cycle();
                return o;
            }
        };
        let raw = if hw & 3 == 3 {
            match bus.fetch16(ctx, self.pc.wrapping_add(2)) {
                Ok(v) => (hw as u32) | ((v as u32) << 16),
                Err(_) => {
                    let o = self.trap(1);
                    self.cycle();
                    return o;
                }
            }
        } else {
            hw as u32
        };
        let d = cache.get(self.pc, raw);
        let oldpc = self.pc;
        let mut next = self.pc.wrapping_add(d.len as u32);
        let mut suppress_cycle = false;
        let mut suppress_instret = false;
        let old_inhibit = self.inhibit;
        let result: Result<(), Fault> = (|| {
            match d.insn {
                Insn::Illegal => return Err(Fault::Trap(2)),
                Insn::Lui { rd, imm } => self.set_reg(rd as usize, imm),
                Insn::Auipc { rd, imm } => self.set_reg(rd as usize, oldpc.wrapping_add(imm)),
                Insn::Jal { rd, imm } => {
                    self.set_reg(rd as usize, next);
                    next = oldpc.wrapping_add(imm)
                }
                Insn::Jalr { rd, rs1, imm } => {
                    let target = self.reg(rs1 as usize).wrapping_add(imm) & !1;
                    self.set_reg(rd as usize, next);
                    next = target
                }
                Insn::Branch {
                    kind,
                    rs1,
                    rs2,
                    imm,
                } => {
                    let kind = kind as u8;
                    let a = self.reg(rs1 as usize);
                    let b = self.reg(rs2 as usize);
                    if match kind {
                        0 => a == b,
                        1 => a != b,
                        4 => (a as i32) < (b as i32),
                        5 => (a as i32) >= (b as i32),
                        6 => a < b,
                        _ => a >= b,
                    } {
                        next = oldpc.wrapping_add(imm)
                    }
                }
                Insn::Load { kind, rd, rs1, imm } => {
                    let kind = kind as u8;
                    let addr = self.reg(rs1 as usize).wrapping_add(imm);
                    let width = match kind {
                        0 | 4 => 1,
                        1 | 5 => 2,
                        _ => 4,
                    };
                    if addr & (width - 1) != 0 {
                        return Err(Fault::Trap(4));
                    };
                    let v = match kind {
                        0 | 4 => bus.read8(ctx, addr).map(u32::from),
                        1 | 5 => bus.read16(ctx, addr).map(u32::from),
                        _ => bus.read32(ctx, addr),
                    }
                    .map_err(|_| Fault::Trap(5))?;
                    let value = match kind {
                        0 => (v as i8 as i32) as u32,
                        1 => (v as i16 as i32) as u32,
                        _ => v,
                    };
                    self.set_reg(rd as usize, value)
                }
                Insn::Store {
                    kind,
                    rs1,
                    rs2,
                    imm,
                } => {
                    let kind = kind as u8;
                    let addr = self.reg(rs1 as usize).wrapping_add(imm);
                    let width = 1u32 << kind;
                    if addr & (width - 1) != 0 {
                        return Err(Fault::Trap(6));
                    };
                    let v = self.reg(rs2 as usize);
                    match kind {
                        0 => bus.write8(ctx, addr, v as u8),
                        1 => bus.write16(ctx, addr, v as u16),
                        _ => bus.write32(ctx, addr, v),
                    }
                    .map_err(|_| Fault::Trap(7))?;
                }
                Insn::OpImm { kind, rd, rs1, imm } => {
                    let kind = kind as u8;
                    let a = self.reg(rs1 as usize);
                    let sh = imm & 31;
                    let v = match kind {
                        0 => a.wrapping_add(imm),
                        1 => a << sh,
                        2 => u32::from((a as i32) < (imm as i32)),
                        3 => u32::from(a < imm),
                        4 => a ^ imm,
                        5 => {
                            if imm & 0x400 != 0 {
                                ((a as i32) >> sh) as u32
                            } else {
                                a >> sh
                            }
                        }
                        6 => a | imm,
                        _ => a & imm,
                    };
                    self.set_reg(rd as usize, v)
                }
                Insn::Op {
                    kind,
                    rd,
                    rs1,
                    rs2,
                    sub,
                } => {
                    let kind = kind as u8;
                    let a = self.reg(rs1 as usize);
                    let b = self.reg(rs2 as usize);
                    let sh = b & 31;
                    let v = if sub == 1 {
                        match kind - 8 {
                            0 => a.wrapping_mul(b),
                            1 => ((a as i32 as i64 * b as i32 as i64) >> 32) as u32,
                            2 => ((a as i32 as i64 * b as u64 as i64) >> 32) as u32,
                            3 => ((a as u64 * b as u64) >> 32) as u32,
                            4 => {
                                if b == 0 {
                                    u32::MAX
                                } else {
                                    (a as i32).checked_div(b as i32).unwrap_or(i32::MIN) as u32
                                }
                            }
                            5 => {
                                if b == 0 {
                                    u32::MAX
                                } else {
                                    a / b
                                }
                            }
                            6 => {
                                if b == 0 {
                                    a
                                } else {
                                    (a as i32).checked_rem(b as i32).unwrap_or(0) as u32
                                }
                            }
                            _ => {
                                if b == 0 {
                                    a
                                } else {
                                    a % b
                                }
                            }
                        }
                    } else {
                        match kind {
                            0 => {
                                if sub == 0x20 {
                                    a.wrapping_sub(b)
                                } else {
                                    a.wrapping_add(b)
                                }
                            }
                            1 => a << sh,
                            2 => u32::from((a as i32) < (b as i32)),
                            3 => u32::from(a < b),
                            4 => a ^ b,
                            5 => {
                                if sub == 0x20 {
                                    ((a as i32) >> sh) as u32
                                } else {
                                    a >> sh
                                }
                            }
                            6 => a | b,
                            _ => a & b,
                        }
                    };
                    self.set_reg(rd as usize, v)
                }
                Insn::Atomic { kind, rd, rs1, rs2 } => {
                    let kind = kind as u8;
                    if kind != 3 {
                        self.reservation = false;
                    }
                    let addr = self.reg(rs1 as usize);
                    if addr & 3 != 0 {
                        return Err(Fault::Trap(if kind == 2 { 4 } else { 6 }));
                    };
                    match kind {
                        2 => {
                            let (v, ok) = bus
                                .read_exclusive_status(ctx, addr, AccessWidth::Word)
                                .map_err(|_| Fault::Trap(5))?;
                            self.set_reg(rd as usize, v);
                            self.reservation = ok
                        }
                        3 => {
                            let reserved = self.reservation;
                            self.reservation = false;
                            let ok = if reserved {
                                bus.write_exclusive(
                                    ctx,
                                    addr,
                                    AccessWidth::Word,
                                    self.reg(rs2 as usize),
                                )
                                .map_err(|_| Fault::Trap(7))?
                            } else {
                                false
                            };
                            self.set_reg(rd as usize, u32::from(!ok))
                        }
                        _ => {
                            let (v, ok) = bus
                                .read_exclusive_status(ctx, addr, AccessWidth::Word)
                                .map_err(|_| Fault::Trap(7))?;
                            if !ok {
                                return Err(Fault::Trap(7));
                            };
                            let b = self.reg(rs2 as usize);
                            let new = match kind {
                                0 => v.wrapping_add(b),
                                1 => b,
                                4 => v ^ b,
                                8 => v | b,
                                12 => v & b,
                                16 => {
                                    if (v as i32) < (b as i32) {
                                        v
                                    } else {
                                        b
                                    }
                                }
                                20 => {
                                    if (v as i32) > (b as i32) {
                                        v
                                    } else {
                                        b
                                    }
                                }
                                24 => v.min(b),
                                _ => v.max(b),
                            };
                            self.reservation = false;
                            if !bus
                                .write_exclusive(ctx, addr, AccessWidth::Word, new)
                                .map_err(|_| Fault::Trap(7))?
                            {
                                return Err(Fault::AmoRetry);
                            }
                            self.set_reg(rd as usize, v)
                        }
                    }
                }
                Insn::Csr {
                    kind,
                    rd,
                    rs1,
                    addr,
                } => {
                    let kind = kind as u8;
                    let old = self.csr_read(addr).ok_or(Fault::Trap(2))?;
                    let write = matches!(kind, 1 | 5) || rs1 != 0;
                    if write && !Self::csr_writable(addr) {
                        return Err(Fault::Trap(2));
                    };
                    let src = if kind >= 5 {
                        rs1 as u32
                    } else {
                        self.reg(rs1 as usize)
                    };
                    if write {
                        let value = match kind {
                            1 | 5 => src,
                            2 | 6 => old | src,
                            _ => old & !src,
                        };
                        self.csr_write(addr, value);
                        suppress_cycle = matches!(addr, 0xb00 | 0xb80);
                        suppress_instret = matches!(addr, 0xb02 | 0xb82)
                    }
                    self.set_reg(rd as usize, old)
                }
                Insn::Fence | Insn::FenceI => {}
                Insn::Ecall => return Err(Fault::Trap(11)),
                Insn::Ebreak => return Err(Fault::Trap(3)),
                Insn::Mret => {
                    next = self.mepc;
                    self.mstatus =
                        (self.mstatus & !0x88) | ((self.mstatus & 0x80) >> 4) | 0x80 | 0x1800;
                    self.reservation = false
                }
                Insn::Wfi => self.sleeping = true,
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.pc = next;
                self.retire(suppress_cycle, suppress_instret, old_inhibit);
                StepOutcome::Retired
            }
            Err(Fault::AmoRetry) => {
                self.cycle();
                StepOutcome::AmoRetry
            }
            Err(Fault::Trap(cause)) => {
                let o = self.trap(cause);
                if matches!(cause, 3 | 11) && old_inhibit & 4 == 0 {
                    self.minstret = self.minstret.wrapping_add(1);
                }
                self.cycle();
                o
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csr_legality() {
        let mut h = Hart::new(Hazard3Config::default());
        assert_eq!(h.csr_read_debug(0x301), Some(0x40001105));
        assert!(!h.csr_write_debug(0xf11, 1));
        assert!(h.csr_write_debug(0x344, !0));
        assert_eq!(h.csr_read_debug(0x344), Some(0));
        assert_eq!(h.csr_read_debug(0x3a0), None);
    }
    #[test]
    fn cache_matches() {
        let mut c = DecodeCache::new();
        for raw in [0, 1, 0x9002, 0x00500513, 0x00100073] {
            assert_eq!(c.get(0, raw), decode(raw));
        }
    }
}

#[cfg(test)]
mod properties {
    use super::*;
    use essiun_core::bus::MockBus;
    use proptest::prelude::*;
    proptest! {
        #[test]
        fn cache_and_uncached_match(ops in proptest::collection::vec((0u8..8,any::<u16>()),1..32)) {
            let mut a=Hart::new(Hazard3Config::default());let mut b=Hart::new(Hazard3Config::default());
            let mut bus_a=MockBus::new(0,4096);let mut bus_b=MockBus::new(0,4096);
            for (i,(kind,imm)) in ops.iter().enumerate() {
                let word=((u32::from(*imm)&0xfff)<<20)|(10<<15)|(u32::from(*kind)<<12)|(10<<7)|0x13;
                bus_a.load((i*4) as u32,&word.to_le_bytes());bus_b.load((i*4) as u32,&word.to_le_bytes());
            }
            let mut cache=DecodeCache::new();
            for _ in &ops {let x=a.step(&mut bus_a,&(),&mut cache);let y=b.step(&mut bus_b,&(),&mut DecodeCache::new());prop_assert_eq!(x,y);prop_assert_eq!(a.pc(),b.pc());prop_assert_eq!(a.reg(10),b.reg(10));}
        }
    }
}
