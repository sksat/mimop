use crate::cache::DecodeCache;
use crate::decode::{AtomicKind, CsrKind, Insn, LoadKind, StoreKind};
use crate::exec;
use crate::hazard3::config::Hazard3Config;
use crate::hazard3::irq::IrqController;
use crate::hazard3::pmp::Pmp;
use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor};

/// A repeatable load in a quiet window.
pub enum PollRead {
    Value(u32),
    /// Low word of a counter incrementing once per instruction tick.
    Cycle(u32),
    /// Complete laps leaving the pre-read state unchanged.
    Skip(u64),
}

/// An instruction result. Traps set `mepc` to the instruction start and
/// redirect `pc`; retry leaves architectural state and `pc` unchanged.
/// Every active step advances enabled `mcycle`; `Retired` and ECALL/EBREAK traps advance enabled
/// `minstret`; other traps and retries do not. WFI sleep with no wake event does no work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    Retired,
    Trap {
        mcause: u32,
    },
    /// RP2350 implements these CSRs, so firmware must not see an illegal instruction.
    UnsupportedTriggerCsr {
        addr: u16,
    },
    UnrecoverablePopret,
    AmoRetry,
    Sleeping,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SleepMode {
    Awake,
    Wfi,
    Block,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SleepState {
    pub mode: SleepMode,
    pub deepsleep: bool,
    pub powerdown: bool,
}
/// Privilege used by instruction execution or memory accesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Priv {
    User,
    Machine,
}

#[derive(Debug, Clone, Copy)]
enum Fault {
    Trap(u32),
    UnsupportedTriggerCsr(u16),
    UnrecoverablePopret,
    AmoRetry,
}

/// Architectural state for one Hazard3 hart.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(into = "HartState", try_from = "HartState")]
pub struct Hart {
    pub(crate) cfg: Hazard3Config,
    x: [u32; 32],
    pc: u32,
    pub(crate) mstatus: u32,
    pub(crate) privilege: Priv,
    pub(crate) mcounteren: u32,
    pub(crate) pmp: Pmp,
    fetch_needs_pmp: bool,
    fetch_boundary_needs_pmp: bool,
    fetch_boundary_mask: u32,
    data_needs_pmp: bool,
    effective_data_privilege: Priv,
    pub(crate) mie: u32,
    pub(crate) mip: u32,
    pub(crate) irq: IrqController,
    pub(crate) msleep: u32,
    unblock_latch: bool,
    unblock_out: bool,
    pub(crate) mtvec: u32,
    pub(crate) mscratch: u32,
    pub(crate) mepc: u32,
    pub(crate) mcause: u32,
    pub(crate) inhibit: u32,
    pub(crate) mcycle: u64,
    pub(crate) minstret: u64,
    /// Hazard3 has a one-bit local monitor. Retain the granule and effective
    /// privilege for the RP2350 matching rules (§2.1.6), including buses
    /// without a global monitor.
    reservation: Option<(u32, Priv)>,
    sleeping: SleepMode,
}
mod state;
use state::HartState;

impl Hart {
    pub fn config(&self) -> &Hazard3Config {
        &self.cfg
    }

    fn zcmp_stack<Ctx, B: BusAccessor<Ctx>>(
        &mut self,
        bus: &mut B,
        ctx: &Ctx,
        mode: u8,
        rlist: u8,
        spimm: u8,
        next: &mut u32,
    ) -> Result<(), Fault> {
        let n = if rlist == 15 { 13 } else { rlist - 3 };
        let base = if rlist == 15 {
            64
        } else if rlist >= 12 {
            48
        } else if rlist >= 8 {
            32
        } else {
            16
        };
        let adj = base + u32::from(spimm) * 16;
        let sp = self.reg(2);
        for i in 0..n {
            let r = match i {
                0 => 1,
                1 => 8,
                2 => 9,
                _ => 15 + i,
            };
            let offset = 4 * u32::from(n - i);
            let addr = if mode == 0 {
                sp.wrapping_sub(offset)
            } else {
                sp.wrapping_add(adj).wrapping_sub(offset)
            };
            let cause = if mode == 0 { 6 } else { 4 };
            if addr & 3 != 0 {
                return Err(Fault::Trap(cause));
            }
            if self.data_needs_pmp
                && !self
                    .pmp
                    .permits_data(addr, self.effective_data_privilege, mode != 0, mode == 0)
            {
                return Err(Fault::Trap(cause + 1));
            }
            if mode == 0 {
                bus.write32(ctx, addr, self.reg(r as usize))
                    .map_err(|_| Fault::Trap(7))?;
            } else {
                let value = bus.read32(ctx, addr).map_err(|_| {
                    if mode == 3 && n > 1 && i + 1 == n && self.cfg.popret_final_fault {
                        Fault::UnrecoverablePopret
                    } else {
                        Fault::Trap(5)
                    }
                })?;
                self.set_reg(r as usize, value);
            }
        }
        // hazard3_instr_decompress.v:301-375 issues all memory uops first,
        // then a0 clear and JALR, and finally the stack adjustment.
        if mode == 2 {
            self.set_reg(10, 0);
        }
        if mode >= 2 {
            *next = self.reg(1) & !1;
        }
        self.set_reg(
            2,
            if mode == 0 {
                sp.wrapping_sub(adj)
            } else {
                sp.wrapping_add(adj)
            },
        );
        Ok(())
    }
    pub fn new(cfg: Hazard3Config) -> Self {
        let mut hart = Self {
            pc: cfg.reset_vector,
            mtvec: cfg.mtvec_reset & !2,
            cfg,
            x: [0; 32],
            mstatus: 0x1800,
            privilege: Priv::Machine,
            mcounteren: 0,
            pmp: Pmp::new(&cfg),
            fetch_needs_pmp: false,
            fetch_boundary_needs_pmp: false,
            fetch_boundary_mask: if cfg.pmp_grain == 30 {
                u32::MAX
            } else {
                (4u32 << cfg.pmp_grain) - 1
            },
            data_needs_pmp: false,
            effective_data_privilege: Priv::Machine,
            mie: 0,
            mip: 0,
            irq: IrqController::new(cfg.num_irqs, cfg.irq_priority_bits),
            msleep: 0,
            unblock_latch: false,
            unblock_out: false,
            mscratch: 0,
            mepc: 0,
            mcause: 0,
            inhibit: 5,
            mcycle: 0,
            minstret: 0,
            reservation: None,
            sleeping: SleepMode::Awake,
        };
        hart.refresh_mem_check();
        hart
    }
    pub fn pc(&self) -> u32 {
        self.pc
    }
    /// Current privilege for instruction fetch, execution, and CSR access.
    pub fn privilege(&self) -> Priv {
        self.privilege
    }
    /// Effective privilege for loads, stores, and atomic operations; MPRV
    /// selects MPP while instructions still execute at `privilege()`.
    pub fn data_privilege(&self) -> Priv {
        self.effective_data_privilege
    }
    pub(crate) fn refresh_mem_check(&mut self) {
        // hazard3_csr.v:1357-1358 applies MPRV regardless of the current
        // mode. U-mode cannot reach MPRV=1 architecturally (mret to U clears
        // it and U cannot write mstatus); only `set_privilege` setup can.
        self.effective_data_privilege = if self.mstatus & (1 << 17) != 0 {
            if self.mstatus & 0x1000 != 0 {
                Priv::Machine
            } else {
                Priv::User
            }
        } else {
            self.privilege
        };
        self.fetch_needs_pmp = self.privilege == Priv::User || self.pmp.applies_to_machine();
        self.fetch_boundary_needs_pmp = self.privilege == Priv::Machine && self.pmp.has_enabled();
        self.data_needs_pmp =
            self.effective_data_privilege == Priv::User || self.pmp.applies_to_machine();
    }
    pub fn set_pc(&mut self, pc: u32) {
        self.pc = pc
    }
    /// Set execution privilege for debugger and SoC reset setup.
    pub fn set_privilege(&mut self, privilege: Priv) {
        self.privilege = privilege;
        self.refresh_mem_check();
    }
    pub fn reg(&self, i: usize) -> u32 {
        self.x[i]
    }
    pub fn set_reg(&mut self, i: usize, v: u32) {
        if i != 0 {
            self.x[i] = v
        }
    }
    pub fn irq_levels(&self) -> u64 {
        self.irq.lines()
    }
    pub fn set_irq(&mut self, n: usize, level: bool) {
        self.irq.set(n, level);
        self.refresh_irq();
    }
    pub fn set_soft_irq(&mut self, level: bool) {
        self.mip = (self.mip & !8) | (u32::from(level) << 3);
    }
    pub fn set_timer_irq(&mut self, level: bool) {
        self.mip = (self.mip & !128) | (u32::from(level) << 7);
    }
    /// An enabled interrupt is pending, whatever `mstatus.MIE` says. This ends WFI.
    #[inline]
    pub fn irq_wakes(&self) -> bool {
        self.mip & self.mie != 0
    }
    pub(crate) fn refresh_irq(&mut self) {
        self.mip = (self.mip & !0x800) | (u32::from(self.irq.meip) << 11);
    }
    pub fn post_unblock(&mut self) {
        self.unblock_latch = true;
        if self.sleeping == SleepMode::Block {
            self.sleeping = SleepMode::Awake;
            self.unblock_latch = false;
        }
    }
    pub fn take_unblock_out(&mut self) -> bool {
        std::mem::take(&mut self.unblock_out)
    }
    /// Sleep stalls in virtual time. External deep-sleep and power handshakes are not modelled.
    pub fn sleep_state(&self) -> SleepState {
        SleepState {
            mode: self.sleeping,
            deepsleep: self.sleeping != SleepMode::Awake
                && self.msleep & 1 != 0
                && (self.sleeping != SleepMode::Block || self.msleep & 4 != 0),
            powerdown: self.sleeping != SleepMode::Awake
                && self.msleep & 2 != 0
                && (self.sleeping != SleepMode::Block || self.msleep & 4 != 0),
        }
    }
    fn trap(&mut self, cause: u32) -> StepOutcome {
        self.irq.trap(cause == 0x8000_000b);
        self.refresh_irq();
        self.mepc = self.pc;
        self.mcause = cause;
        self.mstatus = (self.mstatus & !0x1888)
            | ((self.mstatus & 8) << 4)
            | if self.privilege == Priv::Machine {
                0x1800
            } else {
                0
            };
        self.privilege = Priv::Machine;
        self.refresh_mem_check();
        let vector = if cause >> 31 != 0 && self.mtvec & 1 != 0 {
            (cause & 15) << 2
        } else {
            0
        };
        // OR, not add, as in hazard3_csr.v; the RP2350 datasheet requires a
        // 64-byte aligned vectored mtvec, so the two agree for valid bases.
        self.pc = (self.mtvec & !3) | vector;
        StepOutcome::Trap { mcause: cause }
    }
    /// Account for already proven repetitions with no CSR writes.
    pub fn retire_repeated(&mut self, count: u64) {
        if self.inhibit & 1 == 0 {
            self.mcycle = self.mcycle.wrapping_add(count);
        }
        if self.inhibit & 4 == 0 {
            self.minstret = self.minstret.wrapping_add(count);
        }
    }

    fn cycle(&mut self) {
        if self.inhibit & 1 == 0 {
            self.mcycle = self.mcycle.wrapping_add(1)
        }
    }
    fn retire(&mut self, written: Option<u16>, old_cycle: u64, old_instret: u64, old_inhibit: u32) {
        fn advance(current: u64, old: u64, written: Option<u16>, low: u16, high: u16) -> u64 {
            let advanced = old.wrapping_add(1);
            match written {
                Some(a) if a == low => (advanced & !0xffff_ffff) | (current & 0xffff_ffff),
                Some(a) if a == high => (current & !0xffff_ffff) | (advanced & 0xffff_ffff),
                _ => advanced,
            }
        }
        if old_inhibit & 1 == 0 {
            self.mcycle = advance(self.mcycle, old_cycle, written, 0xb00, 0xb80);
        }
        if old_inhibit & 4 == 0 {
            self.minstret = advance(self.minstret, old_instret, written, 0xb02, 0xb82);
        }
    }
    /// Fetch at the current PC without taking a trap. A system can check
    /// handler accessibility without losing the original fault to a second trap.
    #[inline]
    pub fn fetch_instruction<Ctx, B: BusAccessor<Ctx>>(
        &self,
        bus: &mut B,
        ctx: &Ctx,
    ) -> Option<u32> {
        if self.fetch_needs_pmp && !self.pmp.permits_fetch(self.pc, 2, self.privilege) {
            return None;
        }
        let hw = bus.fetch16(ctx, self.pc).ok()? as u32;
        if hw & 3 != 3 {
            return Some(hw);
        }
        // An unlocked U-only region can still cause an M-mode partial
        // match (hazard3_pmp.v:260-276). All regions are naturally aligned
        // to at least the PMP grain, so only this boundary can straddle.
        if (self.fetch_needs_pmp
            || (self.fetch_boundary_needs_pmp
                && self.pc.wrapping_add(2) & self.fetch_boundary_mask == 0))
            && !self.pmp.permits_fetch(self.pc, 4, self.privilege)
        {
            return None;
        }
        let high = bus.fetch16(ctx, self.pc.wrapping_add(2)).ok()?;
        Some(hw | ((high as u32) << 16))
    }

    #[inline(always)]
    fn register_op(&mut self, insn: Insn, next: u32) -> Option<u32> {
        exec::register_op(&mut self.x, self.pc, insn, next)
    }

    // Only reuse successors already fetched under this window's permissions.
    // An unsigned elapsed-time comparison is monotone until the first
    // failing sample. Leave the final lap to materialize every destination.
    fn cycle_span(
        &self,
        rd: u8,
        base: u8,
        mut value: u32,
        mut pc: u32,
        remaining: u64,
        slots: &[Option<(u32, crate::Decoded)>; 64],
    ) -> Option<u64> {
        use crate::decode::{BranchKind, OpKind};
        let cached = |pc: u32| {
            slots[(pc as usize >> 1) & 63]
                .filter(|(tag, _)| *tag == pc)
                .map(|(_, d)| d)
        };
        let mut period = 2;
        let mut dest = rd;
        let d = cached(pc)?;
        if let Insn::Op {
            kind: OpKind::Add,
            sub: 0x20,
            rd: out,
            rs1,
            rs2,
        } = d.insn
        {
            if rs1 != rd || rs2 == rd || rs2 == out || out == 0 {
                return None;
            }
            value = value.wrapping_sub(self.reg(rs2 as usize));
            period += 1;
            dest = out;
            pc = pc.wrapping_add(d.len as u32);
        }
        let Insn::Branch {
            kind: BranchKind::Ltu,
            rs1,
            rs2,
            imm,
        } = cached(pc)?.insn
        else {
            return None;
        };
        if rd == 0
            || base == rd
            || base == dest
            || rs1 != dest
            || rs2 == rd
            || rs2 == dest
            || pc.wrapping_add(imm) != self.pc
        {
            return None;
        }
        let distance = self.reg(rs2 as usize).checked_sub(value)? as u64;

        Some(
            remaining
                .saturating_sub(period)
                .min(distance.saturating_sub(1))
                / period
                * period,
        )
    }

    /// D.6.4 suppresses retirement, destination writes and interrupt claims.
    pub fn breakpoint_csr_write(&mut self, raw: u32) {
        if let Insn::Csr {
            kind,
            rd,
            rs1,
            addr,
        } = crate::decode::decode(raw).insn
        {
            let _ = self.csr_effect(kind, rd, rs1, addr, &mut None);
        }
    }
    fn csr_effect(
        &mut self,
        kind: CsrKind,
        rd: u8,
        rs1: u8,
        addr: u16,
        written_counter: &mut Option<u16>,
    ) -> Result<(u32, Option<usize>), Fault> {
        if !self.csr_accessible(addr) {
            return Err(Fault::Trap(2));
        }
        if matches!(addr, 0x7a0..=0x7a2) {
            return Err(Fault::UnsupportedTriggerCsr(addr));
        }
        let src = if matches!(
            kind,
            CsrKind::WriteImmediate | CsrKind::SetImmediate | CsrKind::ClearImmediate
        ) {
            rs1 as u32
        } else {
            self.reg(rs1 as usize)
        };
        let clearts = addr == 0xbe5
            && src & 2 != 0
            && !matches!(kind, CsrKind::Clear | CsrKind::ClearImmediate);
        let old = self
            .csr_read_indexed(addr, src, clearts)
            .ok_or(Fault::Trap(2))?;
        let write = matches!(kind, CsrKind::Write | CsrKind::WriteImmediate) || rs1 != 0;
        if write && !Self::csr_writable(addr) {
            return Err(Fault::Trap(2));
        };
        // CSRRW(I) with rd = x0 does not read (hazard3_decode.v:396,399),
        // so it has no MEINEXT claim side effect.
        let reads = rd != 0 || !matches!(kind, CsrKind::Write | CsrKind::WriteImmediate);
        let claim = if addr == 0xbe4 && reads {
            self.irq.next_irq()
        } else {
            None
        };
        if write {
            let value = match kind {
                CsrKind::Write | CsrKind::WriteImmediate => src,
                CsrKind::Set | CsrKind::SetImmediate => old | src,
                CsrKind::Clear | CsrKind::ClearImmediate => old & !src,
            };
            self.csr_write_indexed(addr, value, src, clearts);
            if matches!(addr, 0xb00 | 0xb80 | 0xb02 | 0xb82) {
                *written_counter = Some(addr);
            }
        }
        Ok((old, claim))
    }
    fn interrupts_enabled(&self) -> bool {
        self.mstatus & 8 != 0 || (self.privilege == Priv::User && !self.cfg.user_requires_mie)
    }
    /// Run while instruction memory, permissions and interrupt inputs are stable.
    /// The local PC tags expire before any store, CSR change or external event.
    /// The callback admits only repeatable word reads. It returns the
    /// sampled value and the number of proven instruction ticks to elide.
    pub fn run_quiet<B: BusAccessor<()>>(
        &mut self,
        bus: &mut B,
        cache: &mut DecodeCache,
        budget: u64,
        mut poll: impl FnMut(&mut B, u32, u32, &[u32; 32], u64) -> Option<PollRead>,
    ) -> (u64, u64) {
        if self.sleeping != SleepMode::Awake
            || self.mie & self.mip != 0 && self.interrupts_enabled()
        {
            return (0, 0);
        }
        let mut skipped = 0;
        let mut saw_load = false;
        let mut slots = [None; 64];
        let mut count = 0;
        while count < budget && self.pc >= 0x8000 {
            let slot = &mut slots[(self.pc as usize >> 1) & 63];
            let d = match *slot {
                Some((pc, d)) if pc == self.pc => d,
                _ => {
                    let Some(raw) = self.fetch_instruction(bus, &()) else {
                        break;
                    };
                    let d = cache.get(self.pc, raw);
                    *slot = Some((self.pc, d));
                    d
                }
            };
            let next = self.pc.wrapping_add(d.len as u32);
            if let Some(target) = self.register_op(d.insn, next) {
                self.pc = target;
            } else if let Insn::Load {
                kind: LoadKind::Word,
                rd,
                rs1,
                imm,
            } = d.insn
            {
                let addr = self.reg(rs1 as usize).wrapping_add(imm);
                if addr & 3 != 0
                    || self.data_needs_pmp
                        && !self
                            .pmp
                            .permits_data(addr, self.effective_data_privilege, true, false)
                {
                    break;
                }
                saw_load = true;
                let value = match poll(bus, addr, self.pc, &self.x, count) {
                    None => break,
                    Some(PollRead::Skip(skip)) => {
                        assert!(skip > 0 && skip <= budget - count);
                        count += skip;
                        skipped += skip;
                        continue;
                    }
                    Some(PollRead::Cycle(value)) => {
                        let span = self
                            .cycle_span(rd, rs1, value, next, budget - count, &slots)
                            .unwrap_or(0);
                        count += span;
                        skipped += span;
                        value.wrapping_add(span as u32)
                    }
                    Some(PollRead::Value(value)) => value,
                };
                self.set_reg(rd as usize, value);
                self.pc = next;
            } else if let Insn::Csr {
                kind: CsrKind::Set,
                rs1: 0,
                rd,
                addr: addr @ (0xb00 | 0xc00),
            } = d.insn
                && !saw_load
                && self.inhibit & 1 == 0
                && self.csr_accessible(addr)
            {
                let value = self.mcycle.wrapping_add(count) as u32;
                let span = self
                    .cycle_span(rd, 0, value, next, budget - count, &slots)
                    .unwrap_or(0);
                count += span;
                skipped += span;
                self.set_reg(rd as usize, value.wrapping_add(span as u32));
                self.pc = next;
            } else {
                break;
            }
            count += 1;
        }
        self.retire_repeated(count);
        (count, skipped)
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
        if self.sleeping != SleepMode::Awake && pending == 0 {
            return StepOutcome::Sleeping;
        }
        self.sleeping = SleepMode::Awake;
        if pending != 0 && self.interrupts_enabled() {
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
        let Some(raw) = self.fetch_instruction(bus, ctx) else {
            let o = self.trap(1);
            self.cycle();
            return o;
        };
        let d = cache.get(self.pc, raw);

        let mut next = self.pc.wrapping_add(d.len as u32);
        let mut written_counter = None;
        let old_cycle = self.mcycle;
        let old_instret = self.minstret;
        let old_inhibit = self.inhibit;
        let result: Result<(), Fault> = (|| {
            match d.insn {
                insn @ (Insn::Lui { .. }
                | Insn::Auipc { .. }
                | Insn::Jal { .. }
                | Insn::Jalr { .. }
                | Insn::Branch { .. }
                | Insn::OpImm { .. }
                | Insn::Op { .. }) => {
                    next = self.register_op(insn, next).unwrap();
                }
                Insn::Illegal => return Err(Fault::Trap(2)),
                Insn::Bit {
                    kind,
                    rd,
                    rs1,
                    rs2,
                    imm,
                    immediate,
                    width,
                } => {
                    let b = if immediate {
                        u32::from(imm)
                    } else {
                        self.reg(rs2 as usize)
                    };
                    self.set_reg(
                        rd as usize,
                        exec::bitop(kind, self.reg(rs1 as usize), b, width),
                    );
                }
                Insn::ZcmpStack { mode, rlist, spimm } => {
                    self.zcmp_stack(bus, ctx, mode, rlist, spimm, &mut next)?;
                }
                Insn::ZcmpMove { to_saved, r1, r2 } => {
                    let reg = |v: u8| if v < 2 { 8 + v } else { 16 + v };
                    if to_saved {
                        self.set_reg(reg(r1) as usize, self.reg(10));
                        self.set_reg(reg(r2) as usize, self.reg(11));
                    } else {
                        self.set_reg(10, self.reg(reg(r1) as usize));
                        self.set_reg(11, self.reg(reg(r2) as usize));
                    }
                }
                Insn::Load { kind, rd, rs1, imm } => {
                    let addr = self.reg(rs1 as usize).wrapping_add(imm);
                    let width = match kind {
                        LoadKind::Byte | LoadKind::ByteUnsigned => 1,
                        LoadKind::Half | LoadKind::HalfUnsigned => 2,
                        LoadKind::Word => 4,
                    };
                    if addr & (width - 1) != 0 {
                        return Err(Fault::Trap(4));
                    };
                    if self.data_needs_pmp
                        && !self
                            .pmp
                            .permits_data(addr, self.effective_data_privilege, true, false)
                    {
                        return Err(Fault::Trap(5));
                    }
                    let v = match kind {
                        LoadKind::Byte | LoadKind::ByteUnsigned => {
                            bus.read8(ctx, addr).map(u32::from)
                        }
                        LoadKind::Half | LoadKind::HalfUnsigned => {
                            bus.read16(ctx, addr).map(u32::from)
                        }
                        LoadKind::Word => bus.read32(ctx, addr),
                    }
                    .map_err(|_| Fault::Trap(5))?;
                    let value = match kind {
                        LoadKind::Byte => (v as i8 as i32) as u32,
                        LoadKind::Half => (v as i16 as i32) as u32,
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
                    let addr = self.reg(rs1 as usize).wrapping_add(imm);
                    let width = match kind {
                        StoreKind::Byte => 1,
                        StoreKind::Half => 2,
                        StoreKind::Word => 4,
                    };
                    if addr & (width - 1) != 0 {
                        return Err(Fault::Trap(6));
                    };
                    if self.data_needs_pmp
                        && !self
                            .pmp
                            .permits_data(addr, self.effective_data_privilege, false, true)
                    {
                        return Err(Fault::Trap(7));
                    }
                    let v = self.reg(rs2 as usize);
                    match kind {
                        StoreKind::Byte => bus.write8(ctx, addr, v as u8),
                        StoreKind::Half => bus.write16(ctx, addr, v as u16),
                        StoreKind::Word => bus.write32(ctx, addr, v),
                    }
                    .map_err(|_| Fault::Trap(7))?;
                }
                Insn::Atomic { kind, rd, rs1, rs2 } => {
                    if kind != AtomicKind::Sc {
                        self.reservation = None;
                    }
                    let addr = self.reg(rs1 as usize);
                    if addr & 3 != 0 {
                        return Err(Fault::Trap(if kind == AtomicKind::Lr { 4 } else { 6 }));
                    };
                    let (read, write) = match kind {
                        AtomicKind::Lr => (true, false),
                        AtomicKind::Sc => (false, true),
                        _ => (true, true),
                    };
                    if self.data_needs_pmp
                        && !self
                            .pmp
                            .permits_data(addr, self.effective_data_privilege, read, write)
                    {
                        return Err(Fault::Trap(if kind == AtomicKind::Lr { 5 } else { 7 }));
                    }
                    match kind {
                        AtomicKind::Lr => {
                            let (v, ok) = bus
                                .read_exclusive_status(ctx, addr, AccessWidth::Word)
                                .map_err(|_| Fault::Trap(5))?;
                            self.set_reg(rd as usize, v);
                            self.reservation =
                                ok.then_some((addr & !15, self.effective_data_privilege))
                        }
                        AtomicKind::Sc => {
                            let reserved = self.reservation
                                == Some((addr & !15, self.effective_data_privilege));
                            self.reservation = None;
                            bus.probe(ctx, addr, AccessWidth::Word, BusAccessKind::Write)
                                .map_err(|_| Fault::Trap(7))?;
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
                            let new = exec::amo(kind, v, b);
                            self.reservation = None;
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
                    let (old, claim) =
                        self.csr_effect(kind, rd, rs1, addr, &mut written_counter)?;
                    if claim.is_some() {
                        self.irq.claim_read(claim);
                        self.refresh_irq();
                    }
                    self.set_reg(rd as usize, old)
                }
                Insn::Fence | Insn::FenceI => {}
                Insn::Ecall => {
                    return Err(Fault::Trap(if self.privilege == Priv::User {
                        8
                    } else {
                        11
                    }));
                }
                Insn::Ebreak => return Err(Fault::Trap(3)),
                Insn::Mret => {
                    if self.privilege == Priv::User {
                        return Err(Fault::Trap(2));
                    }
                    next = self.mepc;
                    self.privilege = if self.mstatus & 0x1000 != 0 {
                        Priv::Machine
                    } else {
                        Priv::User
                    };
                    self.mstatus = (self.mstatus & !0x1888) | ((self.mstatus & 0x80) >> 4) | 0x80;
                    if self.privilege == Priv::User {
                        self.mstatus &= !(1 << 17);
                    }
                    self.refresh_mem_check();
                    self.reservation = None;
                    self.irq.mret();
                    self.refresh_irq();
                }
                Insn::Wfi => {
                    if self.privilege == Priv::User && self.mstatus & (1 << 21) != 0 {
                        return Err(Fault::Trap(2));
                    }
                    self.sleeping = SleepMode::Wfi;
                }
                Insn::Block | Insn::Unblock => {
                    if self.privilege == Priv::User && self.mstatus & (1 << 21) != 0 {
                        return Err(Fault::Trap(2));
                    }
                    if matches!(d.insn, Insn::Block) {
                        if self.unblock_latch {
                            self.unblock_latch = false;
                        } else {
                            self.sleeping = SleepMode::Block;
                        }
                    } else {
                        self.unblock_out = true;
                    }
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.pc = next;
                self.retire(written_counter, old_cycle, old_instret, old_inhibit);
                StepOutcome::Retired
            }
            Err(Fault::UnsupportedTriggerCsr(addr)) => {
                self.cycle();
                StepOutcome::UnsupportedTriggerCsr { addr }
            }
            Err(Fault::UnrecoverablePopret) => {
                self.cycle();
                StepOutcome::UnrecoverablePopret
            }
            Err(Fault::AmoRetry) => {
                self.cycle();
                StepOutcome::AmoRetry
            }
            Err(Fault::Trap(cause)) => {
                let o = self.trap(cause);
                if matches!(cause, 3 | 8 | 11) && old_inhibit & 4 == 0 {
                    self.minstret = self.minstret.wrapping_add(1);
                }
                self.cycle();
                o
            }
        }
    }
}

impl Hart {
    /// Debug execution leaves the interrupted PC and both retirement counters untouched.
    pub fn debug_instruction<B: BusAccessor<()>>(&mut self, raw: u32, bus: &mut B) -> bool {
        match crate::decode::decode(raw).insn {
            insn @ (Insn::Lui { .. } | Insn::OpImm { .. } | Insn::Op { .. }) => {
                self.register_op(insn, 0).is_some()
            }
            Insn::Fence | Insn::FenceI => true,
            Insn::Load { kind, rd, rs1, imm } => {
                let a = self.reg(rs1 as usize).wrapping_add(imm);
                let result = match kind {
                    LoadKind::Byte => bus.read8(&(), a).map(|x| x as i8 as u32),
                    LoadKind::ByteUnsigned => bus.read8(&(), a).map(u32::from),
                    LoadKind::Half if a & 1 == 0 => bus.read16(&(), a).map(|x| x as i16 as u32),
                    LoadKind::HalfUnsigned if a & 1 == 0 => bus.read16(&(), a).map(u32::from),
                    LoadKind::Word if a & 3 == 0 => bus.read32(&(), a),
                    _ => return false,
                };
                let Ok(v) = result else { return false };
                self.set_reg(rd as usize, v);
                true
            }
            Insn::Store {
                kind,
                rs1,
                rs2,
                imm,
            } => {
                let a = self.reg(rs1 as usize).wrapping_add(imm);
                let v = self.reg(rs2 as usize);
                match kind {
                    StoreKind::Byte => bus.write8(&(), a, v as u8),
                    StoreKind::Half if a & 1 == 0 => bus.write16(&(), a, v as u16),
                    StoreKind::Word if a & 3 == 0 => bus.write32(&(), a, v),
                    _ => return false,
                }
                .is_ok()
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod properties {
    use super::*;
    use mimop::bus::MockBus;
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

#[cfg(test)]
mod mem_check_tests {
    use super::*;

    #[test]
    fn summary_tracks_privilege_mprv_and_pmp_writes() {
        let mut hart = Hart::new(Hazard3Config::rp2350(0));
        assert!(!hart.fetch_needs_pmp);
        assert!(hart.fetch_boundary_needs_pmp);
        assert!(!hart.data_needs_pmp);
        assert_ne!(0x1cu32.wrapping_add(2) & hart.fetch_boundary_mask, 0);
        assert_eq!(0x1eu32.wrapping_add(2) & hart.fetch_boundary_mask, 0);

        hart.set_privilege(Priv::User);
        assert!(hart.fetch_needs_pmp);
        assert!(hart.data_needs_pmp);
        hart.set_privilege(Priv::Machine);
        hart.csr_write_debug(0x300, 1 << 17);
        assert_eq!(hart.data_privilege(), Priv::User);
        assert!(hart.data_needs_pmp);
        hart.csr_write_debug(0x300, 0x1800);
        assert!(!hart.data_needs_pmp);

        hart.csr_write_debug(0x3b0, 3);
        hart.csr_write_debug(0x3a0, 0x18);
        assert!(!hart.fetch_needs_pmp);
        hart.csr_write_debug(0xbd0, 1);
        assert!(hart.fetch_needs_pmp);
        assert!(hart.data_needs_pmp);
    }
}
