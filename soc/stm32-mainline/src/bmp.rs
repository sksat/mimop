/// Define the STM32 debug target next to its private system state.
#[macro_export]
macro_rules! stm32_bmp_target {
    ($system:ty, $($identity:tt)*) => {
use mimop_bmp::{Ap, DapTarget};
use mimop_core::{
    arm::core_debug::*,
    debug::{BreakpointId, DebugTarget, StopReason, arm_reg},
    time::Tick,
};

const FP_COUNT: usize = 8;
const FP_COMP_LAST: u32 = FP_COMP_BASE + 4 * (FP_COUNT as u32 - 1);
const FP_REV2: u32 = 1 << 28;
const FP_CTRL_FIXED: u32 = FP_REV2 | (FP_COUNT as u32) << 4;
/// Ticks to run between checks of the debugger connection.
const POLL_TICKS: u64 = 1000;
const DEBUG_HALT: u32 = dhcsr::C_DEBUGEN | dhcsr::C_HALT;

pub struct Target {
    limit: u64,
    deadline: Option<Box<dyn FnMut(u64, u64) -> u64>>,
    system: $system,
    regs: CoreDebugRegs,
    enabled: bool,
    comp: [u32; FP_COUNT],
    installed: Vec<BreakpointId>,
    dfsr: u32,
}
impl Target {
    pub fn new(system: $system) -> Self {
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
            self.limit = deadline(self.system.tick.0, u64::from(self.system.sys_clk_hz()));
        }
        self.system.tick.0 >= self.limit
    }

    fn sync(&mut self) {
        // DDI0403E C1.11, rev 2. Duplicate comparators can share a single stop.
        for id in self.installed.drain(..) {
            self.system.clear_breakpoint(id);
        }
        if self.enabled {
            for c in self.comp {
                if c & FP_COMP_ENABLE != 0
                    && let Some(id) = self.system.set_breakpoint(c & !FP_COMP_ENABLE)
                {
                    self.installed.push(id)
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
        let (ap, a) = view(ap, a);
        if ap == 2 {
            return self.system.debug_ap_word(ap, a);
        }
        Some(match a {
            DHCSR_ADDR => self
                .regs
                .read_dhcsr(DebugTarget::is_halted(&self.system, 0), false),
            DCRDR_ADDR => self.regs.read_dcrdr(),
            DEMCR_ADDR => self.regs.read_demcr() & !DEMCR_TRCENA | self.system.scs.read(a).ok()?,
            DFSR_ADDR => self.dfsr,
            FP_CTRL_ADDR => FP_CTRL_FIXED | self.enabled as u32,
            FP_COMP_BASE..=FP_COMP_LAST => self.comp[((a - FP_COMP_BASE) / 4) as usize],
            _ => return self.system.debug_ap_word(ap, a),
        })
    }
    fn store(&mut self, ap: u8, a: u32, v: u32) -> bool {
        let (ap, a) = view(ap, a);
        if ap == 2 {
            return alias(a).is_some_and(|addr| self.system.cpu_write32(addr, v).is_ok());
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
                return self.system.scs.write_at(a, v, self.system.tick.0).is_ok();
            }
            DFSR_ADDR => self.dfsr &= !v,
            AIRCR_ADDR if v & 0xffff_0000 == AIRCR_VECTKEY && v & AIRCR_SYSRESETREQ != 0 => {
                if let Err(reason) = self.system.system_reset(mimop_st_ip::ResetCause::Software) {
                    self.system.halt = Some(reason);
                    return false;
                }
                let demcr = self.regs.read_demcr();
                self.system.scs.write(DEMCR_ADDR, demcr).unwrap();
                if demcr & DEMCR_VC_CORERESET != 0 {
                    self.halt(DFSR_VCATCH)
                } else {
                    self.regs.write_dhcsr(DHCSR_DBGKEY | dhcsr::C_DEBUGEN);
                    self.system.resume(0)
                }
            }
            AIRCR_ADDR => {
                return self
                    .system
                    .cpu_write32(a, v & !(AIRCR_VECTRESET | AIRCR_VECTCLRACTIVE))
                    .is_ok();
            }
            FP_CTRL_ADDR => {
                if v & FP_CTRL_KEY != 0 {
                    self.enabled = v & FP_CTRL_ENABLE != 0;
                    self.sync()
                }
            }
            FP_COMP_BASE..=FP_COMP_LAST => {
                self.comp[((a - FP_COMP_BASE) / 4) as usize] = v;
                self.sync()
            }
            _ => return self.system.cpu_write32(a, v).is_ok(),
        }
        true
    }
}
impl DapTarget for Target {
    $($identity)*
    fn memory(&mut self, ap: u8) -> Option<&mut dyn DebugTarget> {
        (ap != 2).then_some(&mut self.system)
    }
    fn read(&mut self, i: u8, a: u32, b: &mut [u8]) -> bool {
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
        if i != 2 && self.system.peek(a, 1).is_some() {
            return self.system.write_memory(a, b) == b.len();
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
    fn poll(&mut self) -> bool {
        let end = self.system.tick.0.saturating_add(POLL_TICKS);
        while self.system.tick.0 < end
            && !self.reached_limit()
            && !DebugTarget::is_halted(&self.system, 0)
            && self.system.halt.is_none()
        {
            let limit = end.min(self.limit);
            if !self.regs.debug_enabled() {
                self.system.run_until_clock_change(Tick(limit));
                continue;
            }
            // A clock change moves the deadline, so re-evaluate it at every step boundary.
            let limit = match self.deadline {
                Some(_) => self.system.tick.0 + 1,
                None => limit,
            };
            if let StopReason::Breakpoint(_) = self.system.run_until_stop(Tick(limit)) {
                self.halt(DFSR_BKPT)
            }
        }
        !self.reached_limit() && !DebugTarget::is_halted(&self.system, 0)
    }
    fn warnings(&self) {
        for w in self.system.lenient_mmio_warnings() {
            eprintln!("warning: {w}")
        }
    }
}

pub fn run_bmp_server(sys: $system, port: u16) -> Result<$system, String> {
    listen(sys, port, None)
}

pub fn listen(
    sys: $system,
    port: u16,
    until: Option<u64>,
) -> Result<$system, String> {
    listen_limited(sys, port, until.is_some(), until.unwrap_or(u64::MAX), None)
}

pub fn listen_limited(
    sys: $system,
    port: u16,
    keep_alive: bool,
    limit: u64,
    deadline: Option<Box<dyn FnMut(u64, u64) -> u64>>,
) -> Result<$system, String> {
    let mut target = Target::new(sys);
    target.limit = limit;
    target.deadline = deadline;
    mimop_bmp::listen(target, port, keep_alive).map(|mut t| {
        t.enabled = false;
        t.sync();
        t.system
    })
}

    };
}
