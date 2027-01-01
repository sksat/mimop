//! Cortex-M SWD target. Debugger-local registers are outside guest snapshots.

pub use crate::debug::{Ap, DapTarget, DebugExecution};
use mimop::{
    arm::core_debug::*,
    debug::{BreakpointId, DebugTarget, StopReason, arm_reg},
    time::Tick,
};

pub trait Machine: DebugTarget {
    fn fpb_enabled(&self) -> bool {
        true
    }
    fn probe_busy(&self) -> bool {
        false
    }
    fn dwt_trapped(&self) -> bool {
        false
    }
    const DEVICE: u32;
    fn memory_accessible(&self, _ap: u8) -> bool {
        true
    }
    fn ap_register(&mut self, _i: u8, _a: u16, _w: Option<u32>) -> Option<Result<u32, ()>> {
        None
    }
    const CORE: u32;
    fn tick(&self) -> u64;
    fn hz(&self) -> u32;
    fn failed(&self) -> bool;
    fn sleeping(&self) -> bool;
    fn software_reset(&mut self) -> bool;
    fn run(&mut self, end: Tick);
    fn warnings(&self) -> Vec<String>;
    fn mapped(&mut self, ap: u8, a: u32) -> Option<u32>;
    fn bus_write(&mut self, a: u32, b: &[u8]) -> bool;
    fn narrow_read(&mut self, _a: u32, _b: &mut [u8]) -> Option<bool> {
        None
    }
    fn narrow_write(&mut self, _a: u32, _b: &[u8]) -> Option<bool> {
        None
    }
    fn view(ap: u8, a: u32) -> (u8, u32) {
        (ap, a)
    }
    fn alias(_: u32) -> Option<u32> {
        None
    }
    fn ap(i: u8) -> Option<Ap> {
        (i == 0).then_some(Ap {
            idr: if Self::CORE == 0 {
                0x04770031
            } else {
                0x24770011
            },
            base: 0xe00ff003,
            cfg: 0,
        })
    }
}
const FP_COUNT: usize = 8;
const FP_COMP_LAST: u32 = FP_COMP_BASE + 4 * (FP_COUNT as u32 - 1);

/// Ticks to run between checks of the debugger connection.
const POLL_TICKS: u64 = 1000;
const DEBUG_HALT: u32 = dhcsr::C_DEBUGEN | dhcsr::C_HALT;

pub struct Target<S> {
    limit: u64,
    deadline: Option<Box<dyn FnMut(u64, u64) -> u64>>,
    system: S,
    regs: CoreDebugRegs,
    enabled: bool,
    comp: [u32; FP_COUNT],
    installed: Vec<BreakpointId>,
    dfsr: u32,
}
impl<S: Machine> Target<S> {
    pub fn system(&self) -> &S {
        &self.system
    }
    const COUNT: usize = match S::CORE {
        0 => 4,
        7 => 8,
        _ => 6,
    };
    fn ctrl() -> u32 {
        (Self::COUNT as u32) << 4 | if S::CORE == 7 { 1 << 28 } else { 0 }
    }
    pub fn new(system: S) -> Self {
        Self {
            system,
            limit: u64::MAX,
            deadline: None,
            regs: CoreDebugRegs::new(),
            enabled: false,
            comp: [0; FP_COUNT],
            installed: vec![],
            dfsr: 0,
        }
    }
    /// Compute the absolute stop tick from each step boundary and its CPU clock.
    pub fn set_deadline(&mut self, deadline: impl FnMut(u64, u64) -> u64 + 'static) {
        self.deadline = Some(Box::new(deadline));
    }

    fn reached_limit(&mut self) -> bool {
        if let Some(deadline) = &mut self.deadline {
            self.limit = deadline(self.system.tick(), u64::from(self.system.hz()));
        }
        self.system.tick() >= self.limit
    }

    fn sync(&mut self) {
        // DDI0403E C1.11, rev 2. Duplicate comparators can share a single stop.
        for id in self.installed.drain(..) {
            self.system.clear_breakpoint(id);
        }
        if self.enabled {
            // DDI0403 C1.11 and DDI0419 debug extension. Rev 1 selects halfwords.
            for &c in &self.comp[..Self::COUNT] {
                if c & 1 == 0 {
                    continue;
                }
                for half in 0..2 {
                    let addr = if S::CORE == 7 {
                        if half != 0 {
                            continue;
                        }
                        c & !1
                    } else {
                        if c & (1 << (30 + half)) == 0 {
                            continue;
                        }
                        (c & 0x1ffffffc) | (half << 1)
                    };
                    if let Some(id) = self.system.set_breakpoint(addr) {
                        self.installed.push(id)
                    }
                }
            }
        }
    }
    fn halt(&mut self, reason: u32) {
        self.system.halt(0);
        self.regs.write_dhcsr(DHCSR_DBGKEY | DEBUG_HALT);
        self.dfsr |= reason;
    }
    fn transfer(&mut self, v: u32) {
        // ARMv7-M with FP uses seven REGSEL bits. Selector 20 packs four special registers.
        let reg = (v & dcrsr::REGSEL_FP_MASK) as u16;
        if matches!(S::CORE, 0 | 3) && reg > 20 {
            return;
        }
        let write = matches!(self.regs.write_dcrsr(v), DcrsrAction::WriteReg { .. });
        let data = self.regs.read_dcrdr();
        let mut result = 0;
        let ids = match reg {
            dcrsr::SPECIAL => arm_reg::PRIMASK..=arm_reg::CONTROL,
            arm_reg::R0..=arm_reg::PSP | arm_reg::FPSCR | arm_reg::S0..=arm_reg::S31 => reg..=reg,
            _ => return,
        };
        for (i, id) in ids.enumerate() {
            if write {
                self.system.write_register(0, id, data >> (8 * i));
            } else {
                result |= self.system.read_register(0, id).unwrap_or(0) << (8 * i);
            }
        }
        if !write {
            self.regs.set_dcrdr(result);
        }
    }
    fn word(&mut self, ap: u8, a: u32) -> Option<u32> {
        let (ap, a) = S::view(ap, a);
        if ap == 2 {
            return self.system.mapped(ap, a);
        }
        Some(match a {
            DHCSR_ADDR => self.regs.read_dhcsr(
                DebugTarget::is_halted(&self.system, 0),
                self.system.sleeping(),
            ),
            DCRDR_ADDR => self.regs.read_dcrdr(),
            DEMCR_ADDR => {
                self.regs.read_demcr() & !DEMCR_TRCENA
                    | if S::CORE == 0 {
                        0
                    } else {
                        self.system.mapped(ap, a).unwrap_or(0) & DEMCR_TRCENA
                    }
            }
            DFSR_ADDR => self.dfsr,
            FP_CTRL_ADDR => Self::ctrl() | self.enabled as u32,
            FP_COMP_BASE..=FP_COMP_LAST if (a - FP_COMP_BASE) / 4 < Self::COUNT as u32 => {
                self.comp[((a - FP_COMP_BASE) / 4) as usize]
            }
            _ => return self.system.mapped(ap, a),
        })
    }
    fn store(&mut self, ap: u8, a: u32, v: u32) -> bool {
        let (ap, a) = S::view(ap, a);
        if ap == 2 {
            return S::alias(a).is_some_and(|addr| self.system.bus_write(addr, &v.to_le_bytes()));
        }
        match a {
            DHCSR_ADDR if v & DHCSR_DBGKEY_MASK == DHCSR_DBGKEY => {
                let (_, step) = self.regs.write_dhcsr(v);
                if v & DEBUG_HALT == DEBUG_HALT {
                    self.system.halt(0);
                    self.dfsr |= DFSR_HALTED;
                } else if step && v & dhcsr::C_DEBUGEN != 0 {
                    let trapped = !self.reached_limit()
                        && matches!(self.system.single_step(0), StopReason::Breakpoint(_));
                    self.halt(if trapped { DFSR_BKPT } else { DFSR_HALTED })
                } else {
                    self.system.resume(0)
                }
            }
            DHCSR_ADDR => {}
            DCRSR_ADDR => self.transfer(v),
            DCRDR_ADDR => self.regs.write_dcrdr(v),
            DEMCR_ADDR => {
                self.regs.write_demcr(v);
                return S::CORE == 0 || self.system.bus_write(a, &v.to_le_bytes());
            }
            DFSR_ADDR => self.dfsr &= !v,
            AIRCR_ADDR if v & 0xffff_0000 == AIRCR_VECTKEY && v & AIRCR_SYSRESETREQ != 0 => {
                if !self.system.software_reset() {
                    return false;
                }
                let demcr = self.regs.read_demcr();
                if S::CORE != 0 {
                    self.system.bus_write(DEMCR_ADDR, &demcr.to_le_bytes());
                }
                if demcr & DEMCR_VC_CORERESET != 0 {
                    self.halt(DFSR_VCATCH)
                } else {
                    self.regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN);
                    self.system.resume(0)
                }
            }
            AIRCR_ADDR => {
                return self.system.bus_write(
                    a,
                    &(v & !(AIRCR_VECTRESET | AIRCR_VECTCLRACTIVE)).to_le_bytes(),
                );
            }
            FP_CTRL_ADDR..=FP_COMP_LAST if !self.system.fpb_enabled() => {}
            FP_CTRL_ADDR => {
                if v & FP_CTRL_KEY != 0 {
                    self.enabled = v & FP_CTRL_ENABLE != 0;
                    self.sync()
                }
            }
            FP_COMP_BASE..=FP_COMP_LAST if (a - FP_COMP_BASE) / 4 < Self::COUNT as u32 => {
                self.comp[((a - FP_COMP_BASE) / 4) as usize] = v;
                self.sync()
            }
            _ => return self.system.bus_write(a, &v.to_le_bytes()),
        }
        true
    }
}
impl<S: Machine> DapTarget for Target<S> {
    const DPIDR: u32 = match S::CORE {
        0 => 0x0bc11477,
        3 => 0x1ba01477,
        7 => 0x6ba02477,
        _ => 0x2ba01477,
    };
    const TARGETID: u32 = (S::DEVICE << 16) | 0x41;
    fn ap(i: u8) -> Option<Ap> {
        S::ap(i)
    }
    fn ap_register(&mut self, i: u8, a: u16, w: Option<u32>) -> Option<Result<u32, ()>> {
        self.system.ap_register(i, a, w)
    }
    fn memory(&mut self, ap: u8) -> Option<&mut dyn DebugTarget> {
        (ap != 2 && self.system.memory_accessible(ap)).then_some(&mut self.system)
    }
    fn read(&mut self, i: u8, a: u32, b: &mut [u8]) -> bool {
        if !self.system.memory_accessible(i) {
            return false;
        }
        if S::view(i, a).0 != 2
            && let Some(ok) = self.system.narrow_read(a, b)
        {
            return ok;
        }
        if self
            .memory(i)
            .is_some_and(|core| core.read_memory(a, b) == b.len())
        {
            return true;
        }
        let Some(v) = self.word(i, a & !3) else {
            return false;
        };
        let off = (a & 3) as usize;
        b.copy_from_slice(&v.to_le_bytes()[off..off + b.len()]);
        true
    }
    fn write(&mut self, i: u8, a: u32, b: &[u8]) -> bool {
        if !self.system.memory_accessible(i) {
            return false;
        }
        if S::view(i, a).0 != 2
            && let Some(ok) = self.system.narrow_write(a, b)
        {
            return ok;
        }
        // Only SRAM uses the bulk debugger patch path. Flash stores need PG.
        if i != 2 && (0x20000000..0x40000000).contains(&a) {
            return self.system.write_memory(a, b) == b.len();
        }
        if i != 2 && a < 0x20000000 {
            return self.system.bus_write(a, b);
        }
        if let Ok(bytes) = b.try_into() {
            return self.store(i, a, u32::from_le_bytes(bytes));
        }
        false
    }
    fn reset(&mut self) {
        DebugTarget::reset(&mut self.system);
        self.halt(DFSR_VCATCH)
    }
}
impl<S: Machine> DebugExecution for Target<S> {
    fn poll(&mut self) -> bool {
        let end = self.system.tick().saturating_add(POLL_TICKS);
        while self.system.tick() < end
            && !self.reached_limit()
            && (self.system.probe_busy() || !DebugTarget::is_halted(&self.system, 0))
            && !self.system.failed()
        {
            let limit = end.min(self.limit);
            if self.system.probe_busy() || !self.regs.debug_enabled() {
                self.system.run(Tick(limit));
                continue;
            }
            // A clock change moves the deadline, so re-evaluate it at every step boundary.
            let limit = match self.deadline {
                Some(_) => self.system.tick() + 1,
                None => limit,
            };
            if let StopReason::Breakpoint(_) = self.system.run_until_stop(Tick(limit)) {
                self.halt(if self.system.dwt_trapped() {
                    1 << 2
                } else {
                    DFSR_BKPT
                })
            }
        }
        !self.reached_limit()
            && (self.system.probe_busy() || !DebugTarget::is_halted(&self.system, 0))
    }
    fn warnings(&self) {
        for w in self.system.warnings() {
            eprintln!("warning: {w}")
        }
    }
}

impl<S: Machine> Target<S> {
    pub fn with_limit(
        system: S,
        limit: u64,
        deadline: Option<Box<dyn FnMut(u64, u64) -> u64>>,
    ) -> Self {
        let mut target = Self::new(system);
        target.limit = limit;
        target.deadline = deadline;
        target
    }
    pub fn into_system(mut self) -> S {
        self.enabled = false;
        self.sync();
        self.system
    }
}
/// Who made the chip and which one it is, as its ROM table states it.
/// Debuggers use it to recognise the chip.
#[derive(Clone, Copy)]
pub struct ChipIdentity {
    /// JEP106 bank (number of continuation codes) and code, without parity.
    pub manufacturer: (u8, u8),
    pub part: u16,
}
const ARM: (u8, u8) = (4, 0x3b);

// ADIv5 ROM table with SCS, DWT and FPB/BPU discovery only.
pub fn component(core: u32, a: u32) -> Option<u32> {
    let part = match core {
        0 => 0x4c0,
        3 => 0x4c3,
        _ => 0x4c4,
    };
    chip_component(
        ChipIdentity {
            manufacturer: ARM,
            part,
        },
        core,
        a,
    )
}
/// [`component`] with the ROM table of a chip that carries its own identity.
pub fn chip_component(chip: ChipIdentity, core: u32, a: u32) -> Option<u32> {
    let page = a & !4095;
    let (class, part) = match page {
        0xe00ff000 => (1, chip.part as u32),
        0xe000e000 => (14, if core == 0 { 8 } else { 12 }),
        0xe0001000 => (14, if core == 0 { 10 } else { 2 }),
        0xe0002000 => (14, if core == 0 { 11 } else { 14 }),
        _ => return None,
    };
    let (bank, code) = if class == 1 { chip.manufacturer } else { ARM };
    let code = code as u32;
    Some(match a & 4095 {
        0..0xf00 if class == 1 => [0xe000e000u32, 0xe0001000, 0xe0002000]
            .get(((a & 4095) / 4) as usize)
            .map_or(0, |p| p.wrapping_sub(page) | 3),
        0xfd0 => bank as u32,
        0xfe0 => part & 255,
        0xfe4 => ((code & 15) << 4) | (part >> 8),
        0xfe8 => 8 | (code >> 4),
        0xff0 => 13,
        0xff4 => class << 4,
        0xff8 => 5,
        0xffc => 0xb1,
        0xfbc | 0xfcc | 0xfd4..=0xfdc | 0xfec => 0,
        _ => return None,
    })
}
