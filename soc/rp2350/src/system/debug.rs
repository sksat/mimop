//! Halting debug is session-local. Normal execution needs no breakpoint checks.
mod cti;
mod dwt;
use super::*;
use mimop::arm::core_debug::*;
use mimop::debug::{BreakpointId, DebugTarget, StopReason, arm_reg};
use mimop_cortex_m::{
    debug::{Ap, ArmV8MFpu, CortexMDebug, DapTarget, DebugExecution},
    v7m::debug_regs,
};
// AHB-AP CSW fields, IHI 0074 and §3.5.9.1.
const CSW_DEVICE_EN: u32 = 1 << 6;
const CSW_SDEVICE_EN: u32 = 1 << 23;
const CSW_HNONSEC: u32 = 1 << 30;

// Debug Security Control and Status Register, DDI0553 D1.2.
const DSCSR_ADDR: u32 = 0xe000_ee08;
const DSCSR_CDS: u32 = 1 << 16;
const DSCSR_CDSKEY: u32 = 1 << 17;

#[derive(Default)]
struct Core {
    halted: bool,
    regs: CoreDebugRegs,
    dfsr: u32,
    cti: cti::Cti,
    dwt: dwt::Dwt,
    fp: bool,
    comp: [u32; 8],
    /// DSCSR.SBRSEL and DSCSR.SBRSELEN.
    dscsr: u32,
    skip: Option<u32>,
    /// C_HALT or C_STEP waits for a state that the host may debug.
    halt_wanted: bool,
}
pub struct Target {
    pub sys: Rp2350System,
    cores: [Core; 2],
    breaks: std::collections::BTreeSet<u32>,
    selected: usize,
    rescue: u32,
    key: EnteredKey,
    limit: u64,
    /// The security attribute of the transfer that the access port makes.
    non_secure_transfer: bool,
}

/// §3.5.9.2. The key that the host shifts into the RP-AP. The always-on domain keeps it.
#[derive(Default)]
struct EnteredKey {
    bits: u128,
    count: u8,
}

impl EnteredKey {
    fn write(&mut self, value: u32) {
        if value & 4 != 0 {
            *self = Self::default();
        }
        if value & 2 != 0 {
            self.bits = self.bits >> 1 | u128::from(value & 1) << 127;
            self.count = 128.min(self.count + 1);
        }
    }
    fn value(&self) -> Option<[u16; 8]> {
        (self.count == 128).then(|| std::array::from_fn(|n| (self.bits >> (16 * n)) as u16))
    }
}

impl Target {
    fn access(&self) -> sysctrl::DebugAccess {
        let otp = &self.sys.periph.sysctrl.rom.otp;
        otp.debug_access(self.key.value())
    }

    pub fn new(mut sys: Rp2350System, limit: u64) -> Self {
        sys.periph.sysctrl.rom.powman.debug_request = true;
        Self {
            sys,
            limit,
            cores: Default::default(),
            breaks: Default::default(),
            selected: 0,
            rescue: 0,
            key: Default::default(),
            non_secure_transfer: false,
        }
    }
    fn stop(&mut self, i: usize, cause: u32) {
        let c = &mut self.cores[i];
        let entering = !c.halted;
        c.halted = true;
        c.halt_wanted = false;
        self.sys.debug_halted(i, true);
        c.dfsr |= cause;
        if c.regs.debug_enabled() {
            c.regs.write_dhcsr(DHCSR_DBGKEY | 3);
        }
        self.sys.wfe_sleeping[i] = false;
        self.sys.wfi_sleeping[i] = false;
        if entering {
            self.cti_event(i, 1)
        }
    }
    fn is_non_secure(&self, i: usize) -> bool {
        let core = [&self.sys.core0, &self.sys.core1][i];
        matches!(core, CpuCore::Arm(cpu) if cpu.is_non_secure())
    }
    /// Whether the host may stop the core in its security state (CanHaltOnEvent).
    fn may_halt(&self, i: usize) -> bool {
        self.access().secure[i] || self.is_non_secure(i)
    }
    /// The bank of the System Control Space that the host sees.
    fn views_non_secure(&self, i: usize) -> bool {
        if !self.access().secure[i] {
            return true;
        }
        match self.cores[i].dscsr {
            1 => true,
            3 => false,
            _ => self.is_non_secure(i),
        }
    }
    fn execute(&mut self, i: usize, step: bool) -> Option<StopReason> {
        let pc = self.read_register(i as u8, 15)?;
        // A debugger that does not use the access port has no restrictions.
        let allowed = !self.cores[i].regs.debug_enabled() || self.may_halt(i);
        if self.cores[i].halt_wanted && allowed {
            self.stop(i, DFSR_HALTED);
            return Some(StopReason::HaltRequest);
        }
        let c = &mut self.cores[i];
        let mut insn = [0; 2];
        let trap = allowed
            && self.sys.read_memory(pc, &mut insn) == 2
            && insn[1] == 0xbe
            && bootrom::unimplemented_function_at(pc).is_none();
        let bp = self.breaks.contains(&pc) || (allowed && c.fp && c.comp.contains(&(pc | 1)));
        if trap || (bp && !step && c.skip.take() != Some(pc)) {
            c.skip = Some(pc);
            self.stop(i, DFSR_BKPT);
            return Some(StopReason::Breakpoint(pc));
        }
        c.skip = None;
        let scs = if i == 0 {
            &self.sys.scs0
        } else {
            &self.sys.scs1
        };
        let enabled = scs.itm.trace;
        let cycles = scs.cycles(self.sys.current_tick.0);
        c.dwt.control = scs.dwt_control();
        let sleep = self.sys.is_asleep(i);
        let armed = enabled && !sleep && c.dwt.armed();
        let mut raw = [0; 4];
        let access = if armed {
            self.sys.read_memory(pc, &mut raw);
            mimop_cortex_m::debug::thumb_access(u32::from_le_bytes(raw), |r| {
                self.read_register(i as u8, r)
            })
        } else {
            None
        };
        let data = mimop_cortex_m::debug::thumb_data_register(u32::from_le_bytes(raw));
        let stored = match access {
            Some((_, _, true)) => data.and_then(|r| self.read_register(i as u8, r)),
            _ => None,
        };
        let before = enabled.then(|| self.read_register(i as u8, 16).unwrap_or_default() & 511);
        let ok = if i == 0 {
            self.sys.step_core::<0>()
        } else {
            self.sys.step_core::<1>()
        };
        if ok && let Some(ipsr) = before {
            let exception = self.read_register(i as u8, 16).unwrap_or_default() & 511 != ipsr;
            let value = access.and_then(|(a, n, write)| {
                if let Some(r) = data {
                    return if write {
                        stored
                    } else {
                        self.read_register(i as u8, r)
                    };
                }
                // Reading a peripheral back could change it.
                let mut bytes = [0; 4];
                (a < 0x4000_0000
                    && n <= 4
                    && self.sys.read_memory(a, &mut bytes[..n as usize]) == n as usize)
                    .then(|| u32::from_le_bytes(bytes))
            });
            let c = &mut self.cores[i];
            let hit = armed && !exception && c.dwt.check(pc, access, value, cycles);
            c.dwt.tick(sleep, exception);
            let events = c.dwt.events;
            let stop = hit && allowed && c.regs.debug_enabled();
            if armed && !exception && events != 0 {
                self.cti_event(i, events)
            }
            if stop {
                self.stop(i, 4);
                self.sys.finish_tick();
                return Some(StopReason::Breakpoint(pc));
            }
        }
        (!ok).then(|| StopReason::Error(self.sys.halt_reason().unwrap_or("CPU stopped").into()))
    }
    fn restart(&mut self) {
        let w = &mut self.sys.periph.sysctrl.watchdog;
        let bootsel = w.scratch(4) == 0xb007c0d3
            && w.scratch(5) == 0xfffffffe
            && w.scratch(6) == 2
            && w.scratch(7) == 0xb007c0d3;
        if bootsel {
            w.set_scratch(4, 0)
        }
        if let Some(target) = image_def::boot_target(self.sys.bus.xip().as_slice()) {
            self.sys.boot_target = Some(target)
        } else if let (Some(sp), Some(pc)) = (
            self.sys.bus.xip().read32(0x10000000),
            self.sys.bus.xip().read32(0x10000004),
        ) && pc & 1 != 0
            && self.sys.bus.xip().contains(pc & !1)
        {
            self.sys.boot_target = Some(image_def::BootTarget {
                pc: pc & !1,
                sp,
                vtor: 0x10000000,
                msplim: None,
                arch: Arch::Arm,
            });
        }
        self.sys.chip_reset(19);
        for (i, c) in self.cores.iter_mut().enumerate() {
            c.halted = false;
            c.skip = None;
            c.dfsr = 0;
            self.sys.debug_halted(i, false);
        }
        if bootsel {
            // Park in the ROM until the second SYSRESETREQ. USB enumeration is outside debug.
            self.sys.halted = false;
            self.sys.halt_reason = None;
            self.cores[0].halted = true;
        } else {
            for i in 0..2 {
                if self.access().secure[i]
                    && self.cores[i].regs.read_demcr() & DEMCR_VC_CORERESET != 0
                {
                    self.stop(i, DFSR_VCATCH)
                }
            }
        }
    }
}
impl CortexMDebug for Target {
    type Profile = ArmV8MFpu;
    fn select_memory_core(&mut self, c: u8) {
        self.selected = usize::from(c == 1)
    }
}
impl DebugTarget for Target {
    fn core_count(&self) -> u8 {
        2
    }
    fn current_tick(&self) -> Tick {
        self.sys.time()
    }
    fn halt(&mut self, c: u8) {
        if c < 2 {
            self.stop(c as usize, DFSR_HALTED)
        }
    }
    fn resume(&mut self, c: u8) {
        let i = c as usize;
        if let Some(c) = self.cores.get_mut(i)
            && !c.cti.requesting()
        {
            c.halted = false;
            self.sys.debug_halted(i, false);
        }
    }
    fn is_halted(&self, c: u8) -> bool {
        self.sys.halted || self.cores.get(c as usize).is_none_or(|c| c.halted)
    }
    fn reset(&mut self) {
        self.restart()
    }
    fn single_step(&mut self, c: u8) -> StopReason {
        if self.sys.is_dormant() {
            self.sys.step_one();
            return self
                .sys
                .halt_reason()
                .map_or(StopReason::SingleStep, |s| StopReason::Error(s.into()));
        }
        if c > 1 {
            return StopReason::Error("invalid core".into());
        }
        if self.cores[c as usize].cti.requesting() {
            return StopReason::HaltRequest;
        }
        self.halt(c);
        if c == 0 {
            self.sys.scs1.defer_cycles(1);
        } else {
            self.sys.scs0.defer_cycles(1);
        }
        if let Some(reason) = self.execute(c as usize, true) {
            return reason;
        }
        self.sys.finish_tick();
        StopReason::SingleStep
    }
    fn register_count(&self) -> u16 {
        96
    }
    fn read_register(&self, c: u8, r: u16) -> Option<u32> {
        let CpuCore::Arm(cpu) = (match c {
            0 => &self.sys.core0,
            1 => &self.sys.core1,
            _ => return None,
        }) else {
            return None;
        };
        debug_regs::read_debug_register(cpu, r)
    }
    fn write_register(&mut self, c: u8, r: u16, v: u32) -> bool {
        let CpuCore::Arm(cpu) = (match c {
            0 => &mut self.sys.core0,
            1 => &mut self.sys.core1,
            _ => return false,
        }) else {
            return false;
        };
        let written = debug_regs::write_debug_register(cpu, r, v);
        self.sys.follow_security_state(c.into());
        written
    }
    fn read_memory(&self, a: u32, b: &mut [u8]) -> usize {
        if b.len() == 4 && Self::debug_addr(a) {
            b.copy_from_slice(&self.word(self.selected, a).to_le_bytes());
            return 4;
        }
        self.sys.read_memory(a, b)
    }
    fn write_memory(&mut self, a: u32, b: &[u8]) -> usize {
        if b.len() == 4 && Self::debug_addr(a) {
            self.write_word(self.selected, a, u32::from_le_bytes(b.try_into().unwrap()));
            return 4;
        }
        self.sys.debug_store(self.selected as u8, a, b)
    }
    fn set_breakpoint(&mut self, a: u32) -> Option<BreakpointId> {
        self.breaks.insert(a);
        Some(BreakpointId(a))
    }
    fn clear_breakpoint(&mut self, id: BreakpointId) -> bool {
        self.breaks.remove(&id.0)
    }
    fn run_until_stop(&mut self, end: Tick) -> StopReason {
        while self.sys.time() < end && !self.sys.halted {
            let last = self.sys.periph.sysctrl.sys_clock.tick(end.0);
            if self.sys.is_dormant() && self.sys.wait_dormant(Tick(last)) {
                continue;
            }
            let mut active = false;
            for i in 0..2 {
                if self.cores[i].halted || (i == 1 && !self.sys.core1_running) {
                    continue;
                }
                active = true;
                if let Some(reason) = self.execute(i, false) {
                    return reason;
                }
            }
            if !active {
                break;
            }
            if self.cores[0].halted {
                self.sys.scs0.defer_cycles(1);
            }
            if self.cores[1].halted || !self.sys.core1_running {
                self.sys.scs1.defer_cycles(1);
            }
            if !self.sys.finish_tick() {
                break;
            }
        }
        self.sys
            .halt_reason()
            .map_or(StopReason::HaltRequest, |s| StopReason::Error(s.into()))
    }
}
impl DebugExecution for Target {
    fn poll(&mut self) -> bool {
        if self.rescue >> 31 != 0 {
            return false;
        }
        let start = self.current_tick();
        self.run_until_stop(Tick((start.0 + 256).min(self.limit)));
        self.current_tick() != start
    }
}

fn component(offset: u32, arch: u32) -> u32 {
    match offset {
        0xfbc => 0x47700000 | arch,
        0xfd0 => 4,
        0xfe4 => 0xb0,
        0xfe8 => 0xb,
        0xff0 => 13,
        0xff4 => 0x90,
        0xff8 => 5,
        0xffc => 0xb1,
        _ => 0,
    }
}
impl DapTarget for Target {
    const DPIDR: u32 = 0x6ba03477;
    const TARGETID: u32 = 0x01002927;
    fn mem_ap(base: u64) -> Option<u8> {
        match base {
            0x2000 => Some(0),
            0x4000 => Some(1),
            _ => None,
        }
    }
    fn ap(i: u8) -> Option<Ap> {
        (i < 2).then_some(Ap {
            idr: 0x04770005,
            base: 0xe00ff003,
            cfg: 0,
        })
    }
    fn root_access(&mut self, a: u64, write: Option<u32>) -> u32 {
        if a == 0x80000 {
            if let Some(v) = write {
                if v & 0x7f != 0 {
                    eprintln!("warning: unsupported RP-AP power or JTAG controls {v:#x}")
                }
                if v >> 31 == 0 && self.rescue >> 31 != 0 {
                    DapTarget::reset(self);
                    self.sys.periph.sysctrl.rom.powman.rescue();
                }
                self.rescue = v & 0xc0000000;
            }
            return self.rescue;
        }
        if a == 0x80004 {
            if let Some(v) = write {
                self.key.write(v);
            }
            return 0;
        }
        if write.is_some() && (0x80008..0x80f00).contains(&a) {
            eprintln!("warning: unsupported RP-AP write {a:#x}")
        }
        match a {
            0 => 0x2003,
            4 => 0x4003,
            8 => 0x80003,
            0xf00..=0xfff => component(a as u32, 0xaf7),
            0x2000..=0x2fff | 0x4000..=0x4fff => component(a as u32 & 4095, 0xa17),
            0x80000..=0x80fff => component(a as u32 & 4095, 0),
            _ => 0,
        }
    }
    fn reset(&mut self) {
        self.cores = Default::default();
        self.restart();
        self.halt(0)
    }
    fn csw(&self, i: u8, csw: u32) -> u32 {
        let access = self.access();
        let flag = |on: bool, bit: u32| if on { bit } else { 0 };
        csw & !(CSW_DEVICE_EN | CSW_SDEVICE_EN)
            | flag(access.core[usize::from(i)], CSW_DEVICE_EN)
            | flag(access.secure[usize::from(i)], CSW_SDEVICE_EN)
    }
    fn permits(&mut self, i: u8, csw: u32, addr: u32) -> bool {
        self.non_secure_transfer = csw & CSW_HNONSEC != 0;
        let access = self.access();
        let i = usize::from(i);
        if !access.core[i] || access.secure[i] {
            return access.core[i];
        }
        let scs = [&self.sys.scs0, &self.sys.scs1][i];
        let nonsecure = scs.security.as_ref().is_some_and(|s| {
            s.sau.attribute(addr).attribute == crate::security::Attribute::NonSecure
        });
        // Halting control and status exist once for both security states.
        let shared = matches!(addr & !3, DFSR_ADDR | DHCSR_ADDR..=DEMCR_ADDR);
        csw & CSW_HNONSEC != 0 && (nonsecure || shared)
    }
    fn read(&mut self, i: u8, a: u32, b: &mut [u8]) -> bool {
        if i >= 2 || self.rescue >> 31 != 0 || self.sys.periph.sysctrl.syscfg.read(12) & 8 != 0 {
            return false;
        }
        if b.len() == 4 && Self::debug_addr(a) {
            b.copy_from_slice(&self.word(i as usize, a).to_le_bytes());
            true
        } else {
            let non_secure = self.sys.debugger_state(i, self.non_secure_transfer);
            self.sys.debugger_reaches(non_secure, a)
                && self.sys.debug_read(i, non_secure, a, b) == b.len()
        }
    }
    fn write(&mut self, i: u8, a: u32, b: &[u8]) -> bool {
        if i >= 2 || self.rescue >> 31 != 0 || self.sys.periph.sysctrl.syscfg.read(12) & 8 != 0 {
            return false;
        }
        if b.len() == 4 && Self::debug_addr(a) {
            self.write_word(i as usize, a, u32::from_le_bytes(b.try_into().unwrap()));
            true
        } else {
            let non_secure = self.sys.debugger_state(i, self.non_secure_transfer);
            self.sys.debugger_reaches(non_secure, a)
                && self.sys.debug_store_as(i, non_secure, a, b) == b.len()
        }
    }
}
impl Target {
    fn debug_addr(a: u32) -> bool {
        a.is_multiple_of(4)
            && matches!(a, 0x400d_801c..=0x400d_8028 | 0x4010_0000..=0x4010_00ec | 0xd000_0000 | 0xe000_0000..=0xe00f_ffff)
    }
    fn word(&self, i: usize, a: u32) -> u32 {
        let c = &self.cores[i];
        let scs = if i == 0 {
            &self.sys.scs0
        } else {
            &self.sys.scs1
        };
        match a {
            0xd0000000 => i as u32,
            0x4010_0000..=0x4010_00ec => {
                let mut p = self.sys.periph.sysctrl.rom.powman.clone();
                p.advance(self.sys.time().0);
                p.read(a & 4095)
            }
            0xe000_efbc..=0xe000_efff => component(a & 4095, 0x2a04),
            0x400d801c..=0x400d8028 => self
                .sys
                .periph
                .sysctrl
                .watchdog
                .scratch(((a - 0x400d800c) / 4) as usize),
            0xe0042000..=0xe0042fff => c.cti.read(a),
            0xe000ed00 => 0x411f_d210,
            DHCSR_ADDR => {
                // Before its launch, core 1 sleeps in the boot ROM.
                let sleeping = self.sys.is_dormant()
                    || self.sys.is_asleep(i)
                    || i == 1 && !self.sys.core1_running;
                let secure = u32::from(self.access().secure[i]) << 20;
                c.regs.read_dhcsr(c.halted, sleeping) | secure
            }
            DFSR_ADDR => c.dfsr,
            0xe0000000..=0xe0000fff => scs.itm.read(a & 4095),
            DEMCR_ADDR => c.regs.read_demcr() | scs.read(0xdfc),
            DCRDR_ADDR => c.regs.read_dcrdr(),
            FP_CTRL_ADDR => 0x10000080 | c.fp as u32,
            FP_COMP_BASE..=0xe0002024 => c.comp[((a - FP_COMP_BASE) / 4) as usize],
            DSCSR_ADDR => {
                let select = if self.access().secure[i] { c.dscsr } else { 1 };
                select | u32::from(!self.is_non_secure(i)) << 16 | DSCSR_CDSKEY
            }
            0xe0001000 => scs.dwt_control(),
            0xe0001004 => scs.cycles(self.sys.current_tick.0),
            0xe0001008..=0xe0001058 => c.dwt.read(a & 4095),
            0xe000e000..=0xe000efb8 => self.sys.peek_scs(i, self.views_non_secure(i), a & 4095),
            0xe00ff000 => 0xfff0f003,
            0xe00ff004 => 0xfff01003,
            0xe00ff008 => 0xfff02003,
            0xe00fff00..=0xe00fffff => component(a & 4095, 0xaf7),
            0xe0001f00..=0xe0001fff => component(a & 4095, 0x1a02),
            0xe0002f00..=0xe0002fff => component(a & 4095, 0x1a03),
            _ => 0,
        }
    }
    fn write_word(&mut self, i: usize, a: u32, v: u32) {
        let secure = self.access().secure[i];
        let may_halt = self.may_halt(i);
        let c = &mut self.cores[i];
        let scs = if i == 0 {
            &mut self.sys.scs0
        } else {
            &mut self.sys.scs1
        };
        match a {
            0x400d801c..=0x400d8028 => self
                .sys
                .periph
                .sysctrl
                .watchdog
                .set_scratch(((a - 0x400d800c) / 4) as usize, v),
            0x4010_0000..=0x4010_00ec => {
                sysctrl::write(
                    &mut self.sys.periph,
                    a,
                    v,
                    WriteKind::Normal,
                    self.sys.current_tick.0,
                );
            }
            0xe0042000..=0xe0042fff => self.cti_write(i, a, v),
            0xe000ed0c if v & 0xffff0004 == 0x05fa0004 => self.restart(),
            0xe0001000 | 0xe0001004 => {
                scs.write_trace(a, v, self.sys.current_tick.0);
                if a == 0xe0001000 {
                    c.dwt.write(0, v);
                }
            }
            0xe0001008..=0xe0001058 => c.dwt.write(a & 4095, v),
            DFSR_ADDR => c.dfsr &= !v,
            DEMCR_ADDR => {
                if v & !(DEMCR_VC_CORERESET | DEMCR_TRCENA) != 0 {
                    eprintln!("warning: only reset vector catch and TRCENA are supported in DEMCR")
                }
                scs.write_trace(a, v, self.sys.current_tick.0);
                c.regs.write_demcr(v & !DEMCR_TRCENA)
            }
            DCRDR_ADDR => c.regs.write_dcrdr(v),
            DHCSR_ADDR if v >> 16 == 0xa05f => {
                let (changed, step) = c.regs.write_dhcsr(v);
                let halt = c.regs.is_c_halt();
                c.halt_wanted = false;
                if step {
                    self.single_step(i as u8);
                    if !self.may_halt(i) {
                        self.resume(i as u8);
                        self.cores[i].halt_wanted = true;
                    }
                } else if halt && !may_halt {
                    self.cores[i].halt_wanted = true;
                } else if halt {
                    self.halt(i as u8)
                } else if changed || !c.regs.debug_enabled() {
                    self.resume(i as u8)
                }
            }
            DCRSR_ADDR => {
                c.regs.write_dcrsr(v);
                let r = (v & dcrsr::REGSEL_FP_MASK) as u16;
                let data = c.regs.read_dcrdr();
                let (first, count) = match r {
                    dcrsr::SPECIAL => (arm_reg::PRIMASK, 4),
                    dcrsr::SPECIAL_S => (arm_reg::PRIMASK_S, 4),
                    dcrsr::SPECIAL_NS => (arm_reg::PRIMASK_NS, 4),
                    _ => (r, 1),
                };
                let secret = matches!(
                    first,
                    arm_reg::MSP_S..=arm_reg::PSPLIM_S | arm_reg::PRIMASK_S
                );
                let count = if secret && !secure { 0 } else { count };
                let mut result = 0;
                // CONTROL.SFPA belongs to Secure state.
                let special = first == arm_reg::PRIMASK && !secure;
                for k in 0..count {
                    let id = first + k;
                    let hidden = if special && id == arm_reg::CONTROL {
                        8
                    } else {
                        0
                    };
                    if v & dcrsr::REGWNR != 0 {
                        let kept = self.read_register(i as u8, id).unwrap_or_default() & hidden;
                        self.write_register(i as u8, id, data >> (8 * k) & !hidden | kept);
                    } else {
                        let value = self.read_register(i as u8, id).unwrap_or_default();
                        result |= (value & !hidden) << (8 * k);
                    }
                }
                if v & dcrsr::REGWNR == 0 {
                    self.cores[i].regs.set_dcrdr(result);
                }
            }
            FP_CTRL_ADDR if v & 2 != 0 => c.fp = v & 1 != 0,
            FP_COMP_BASE..=0xe0002024 => c.comp[((a - FP_COMP_BASE) / 4) as usize] = v,
            DSCSR_ADDR => {
                if !secure {
                    return;
                }
                c.dscsr = v & 3;
                if c.halted && v & DSCSR_CDSKEY == 0 {
                    let core = if i == 0 {
                        &mut self.sys.core0
                    } else {
                        &mut self.sys.core1
                    };
                    if let CpuCore::Arm(cpu) = core {
                        cpu.set_non_secure(v & DSCSR_CDS == 0);
                    }
                    self.sys.follow_security_state(i as u32);
                }
            }
            0xe000e000..=0xe000efff => {
                let non_secure = self.views_non_secure(i);
                self.sys.poke_scs(i, non_secure, a & 4095, v);
            }
            0xe0000000..=0xe0000fff => {
                if !scs.itm.write(a & 4095, v, 4, true) {
                    eprintln!("warning: unsupported ITM write or host recording full at {a:#x}");
                }
            }
            0xe0040000..=0xe0041fff => {
                eprintln!("warning: unsupported trace write at {a:#x}")
            }
            _ => {}
        }
    }
}

impl mimop::debug::DebugMachine for Rp2350System {
    fn hardware_breakpoint(&mut self, core: u8, raw: u32) {
        if self.errata.has(crate::errata::RP2350_E29)
            && let CpuCore::RiscV(h) = (match core {
                0 => &mut self.core0,
                1 => &mut self.core1,
                _ => return,
            })
        {
            h.breakpoint_csr_write(raw)
        }
    }
    fn cores(&self) -> u8 {
        2
    }
    fn active(&self, c: u8) -> bool {
        c == 0 || c == 1 && self.core1_running
    }
    fn now(&self) -> Tick {
        self.time()
    }
    fn reg(&self, c: u8, r: u16) -> Option<u32> {
        let CpuCore::RiscV(h) = (match c {
            0 => &self.core0,
            1 => &self.core1,
            _ => return None,
        }) else {
            return None;
        };
        match r {
            0..=31 => Some(h.reg(r as usize)),
            32 => Some(h.pc()),
            _ => h.csr_read_debug(r),
        }
    }
    fn put(&mut self, c: u8, r: u16, v: u32) -> bool {
        let CpuCore::RiscV(h) = (match c {
            0 => &mut self.core0,
            1 => &mut self.core1,
            _ => return false,
        }) else {
            return false;
        };
        match r {
            0..=31 => h.set_reg(r as usize, v),
            32 => h.set_pc(v & !1),
            _ => return h.csr_write_debug(r, v),
        }
        true
    }
    fn read(&self, a: u32, b: &mut [u8]) -> usize {
        self.read_memory(a, b)
    }
    fn patch(&mut self, a: u32, b: &[u8]) -> usize {
        self.debug_store(0, a, b)
    }
    fn execute(&mut self, c: u8) -> Result<(), String> {
        if if c == 0 {
            self.step_core::<0>()
        } else {
            self.step_core::<1>()
        } {
            Ok(())
        } else {
            Err(self.halt_reason().unwrap_or("CPU stopped").into())
        }
    }
    fn finish(&mut self) -> Result<(), String> {
        if self.finish_tick() {
            Ok(())
        } else {
            Err(self.halt_reason().unwrap_or("CPU stopped").into())
        }
    }
    fn read_modify_write(&self, _: u8, raw: u32) -> bool {
        mimop_riscv::debug_read_modify_write(raw)
    }
    fn access(&self, c: u8, raw: u32) -> Option<(u32, u32, bool)> {
        mimop_riscv::debug_access(raw, |i| self.reg(c, i.into()).unwrap_or(0))
    }
}
impl Rp2350System {
    /// Tells the peripherals that a core entered or left debug state.
    fn debug_halted(&mut self, core: usize, halted: bool) {
        self.periph.sysctrl.syscfg.halted(core, halted);
        let cores = self.periph.sysctrl.syscfg.read(0) as u8 & 3;
        for timer in [&mut self.periph.timer0, &mut self.periph.timer1] {
            timer.set_debug_halted(cores, self.current_tick);
        }
    }

    pub(super) fn debug_store(&mut self, core: u8, address: u32, bytes: &[u8]) -> usize {
        self.debug_store_as(core, false, address, bytes)
    }

    fn debug_store_as(&mut self, core: u8, non_secure: bool, address: u32, bytes: &[u8]) -> usize {
        if address < 0x4000_0000 {
            return self.write_memory(address, bytes);
        }
        mimop_rp_common::write_kind::bus_transfers(address, bytes)
            .take_while(|&(address, b)| self.debug_io_transfer(core, non_secure, address, b))
            .map(|(_, b)| b.len())
            .sum()
    }

    /// FORCE_CORE_NS changes the transfers of a debugger like those of the core (§10.6.2).
    fn debugger_state(&self, core: u8, non_secure: bool) -> bool {
        let access = &self.periph.sysctrl.rom.accessctrl;
        non_secure || access.forces_non_secure(core.into())
    }

    /// Whether ACCESSCTRL lets the debugger use the bus port of an address. It is a source of
    /// its own there, whatever the processor may access (§3.5.2).
    fn debugger_reaches(&self, non_secure: bool, address: u32) -> bool {
        let access = &self.periph.sysctrl.rom.accessctrl;
        match riscv::permission_register(address) {
            Some(register) => access.debugger_allowed(register, non_secure),
            None => !(non_secure && riscv::always_secure(address)),
        }
    }

    fn debug_io_transfer(
        &mut self,
        core: u8,
        non_secure: bool,
        address: u32,
        bytes: &[u8],
    ) -> bool {
        let (nvic, scs) = if core == 0 {
            (&mut self.nvic0, &mut self.scs0)
        } else {
            (&mut self.nvic1, &mut self.scs1)
        };
        let mut effects = BusEffects {
            nonsecure: non_secure,
            debugger: true,
            ..Default::default()
        };
        let apb = self.periph.sysctrl.clocks.apb;
        let mut bus = SystemBus {
            bus: &mut self.bus,
            periph: &mut self.periph,
            dma: &mut self.dma,
            monitor: &mut self.global_monitor,
            tick: self.current_tick,
            local: CoreBusBinding {
                nvic,
                scs,
                core_id: core.into(),
                arm_privileged: None,
                irq_mask: Default::default(),
            },
            effects: &mut effects,
        };
        let result = match bytes {
            [v] => bus.write8(&(), address, *v),
            [lo, hi] if address.is_multiple_of(2) => {
                bus.write16(&(), address, u16::from_le_bytes([*lo, *hi]))
            }
            [a, b, c, d] if address.is_multiple_of(4) => {
                bus.write32(&(), address, u32::from_le_bytes([*a, *b, *c, *d]))
            }
            _ => return false,
        };
        // Host transfers take no virtual time.
        self.periph.sysctrl.restore_apb(apb);
        self.handle_deferred_side_effects(core.into(), effects.deferred, false);
        self.gpio_dirty |= effects.gpio_dirty;
        result.is_ok()
    }

    /// System Bus Access of the RISC-V Debug Module. It has the security of machine mode on
    /// core 1 (§10.6.2).
    pub fn probe_write(&mut self, a: u32, b: &[u8]) -> usize {
        let non_secure = self.debugger_state(1, false);
        if !self.debugger_reaches(non_secure, a) {
            return 0;
        }
        self.debug_store_as(1, non_secure, a, b)
    }
    /// See [`Self::probe_write`].
    pub fn probe_read(&mut self, a: u32, b: &mut [u8]) -> usize {
        let non_secure = self.debugger_state(1, false);
        if !self.debugger_reaches(non_secure, a) {
            return 0;
        }
        self.debug_read(1, non_secure, a, b)
    }
    fn debug_read(&mut self, core: u8, non_secure: bool, a: u32, b: &mut [u8]) -> usize {
        if a < 0x40000000 {
            return self.read_memory(a, b);
        }
        let apb = self.periph.sysctrl.clocks.apb;
        let mut effects = BusEffects {
            nonsecure: non_secure,
            debugger: true,
            ..Default::default()
        };
        let (nvic, scs) = if core == 0 {
            (&mut self.nvic0, &mut self.scs0)
        } else {
            (&mut self.nvic1, &mut self.scs1)
        };
        let mut bus = SystemBus {
            bus: &mut self.bus,
            periph: &mut self.periph,
            dma: &mut self.dma,
            monitor: &mut self.global_monitor,
            tick: self.current_tick,
            local: CoreBusBinding {
                nvic,
                scs,
                core_id: core.into(),
                arm_privileged: None,
                irq_mask: Default::default(),
            },
            effects: &mut effects,
        };
        let v = match b.len() {
            1 => bus.read8(&(), a).map(u32::from),
            2 => bus.read16(&(), a).map(u32::from),
            4 => bus.read32(&(), a),
            _ => return 0,
        };
        self.periph.sysctrl.restore_apb(apb);
        let Ok(v) = v else { return 0 };
        self.handle_deferred_side_effects(core.into(), effects.deferred, false);
        self.gpio_dirty |= effects.gpio_dirty;
        b.copy_from_slice(&v.to_le_bytes()[..b.len()]);
        b.len()
    }
    pub fn probe_reset_harts(&mut self, mask: u32) {
        self.apply_reset_domains((mask & 3) << 23, 0);
    }
    pub fn probe_resume_mode(&mut self, i: usize, machine: bool) {
        use mimop_riscv::hazard3::Priv;
        if let CpuCore::RiscV(h) = if i == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        } {
            h.set_privilege(if machine { Priv::Machine } else { Priv::User })
        }
    }
    pub fn probe_machine_mode(&self, i: usize) -> bool {
        matches!(if i==0{&self.core0}else{&self.core1},CpuCore::RiscV(h) if h.privilege()==mimop_riscv::hazard3::Priv::Machine)
    }

    pub fn probe_reset(&mut self) {
        self.chip_reset(27)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // RP2350 §3.7.5 tables 128–131. Stimulus packet size follows the bus transfer.
    // §12.8.4: DBGPAUSE selects the cores that stop a timer in debug state.
    #[test]
    fn halted_cores_pause_the_timers() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        DebugTarget::write_memory(&mut t, 0x2000_0000, &[0xfe, 0xe7]);
        t.write_register(0, 15, 0x2000_0000);
        t.halt(1);
        assert!(DebugTarget::write_memory(&mut t, 0x400b_802c, &2u32.to_le_bytes()) == 4);
        t.sys.run_until(Tick(1_500));
        let raw = |t: &mut Target| {
            let now = t.sys.current_tick;
            let periph = &mut t.sys.periph;
            [&mut periph.timer0, &mut periph.timer1].map(|timer| timer.read(now, 0x28))
        };
        assert_eq!(raw(&mut t), [0, 10]);
        t.resume(1);
        t.sys.run_until(Tick(3_000));
        assert_eq!(raw(&mut t), [10, 20]);
    }

    #[test]
    fn itm_stimulus() {
        use mimop::state::SaveState;
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        let port = 0xe000000c;
        t.write_word(1, DEMCR_ADDR, DEMCR_TRCENA);
        t.write_word(1, 0xe0000e00, 8);
        t.write_word(1, 0xe0000e80, 0x120001);
        assert_eq!(t.word(0, 0xe0000e80), 0);
        assert_eq!(t.word(1, 0xe0000e80), 0x120001);
        assert_eq!(t.word(1, port), 1);
        assert!(t.write(1, port, &[42]));
        assert!(t.write(1, port + 4, &[10]));
        assert_eq!(t.sys.scs1.take_itm_packets(), [0x19, 42]);
        let saved = t.sys.save_state().unwrap();
        let mut u = Target::new(Rp2350System::new(), u64::MAX);
        u.sys.restore_state(&saved).unwrap();
        assert_eq!(u.word(1, DEMCR_ADDR), DEMCR_TRCENA);
        assert!(u.write(1, port, &[1, 2]));
        u.write_word(1, port, 0x06050403);
        u.write_word(1, DEMCR_ADDR, 0);
        u.write_word(1, port, 0);
        assert_eq!(
            u.sys.scs1.take_itm_packets(),
            [0x1a, 1, 2, 0x1b, 3, 4, 5, 6]
        );
    }
    // RP2350 table 128. The CPU and MEM-AP see one stimulus port per core.
    #[test]
    fn itm_stimulus_thumb_store() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        DebugTarget::write_memory(&mut t, 0x20000000, &[8, 0x70, 8, 0x80, 8, 0x60, 0xfe, 0xe7]);
        t.write_register(0, 15, 0x20000000);
        t.write_register(0, 0, 0x04030201);
        t.write_register(0, 1, 0xe0000000);
        t.write_word(0, DEMCR_ADDR, DEMCR_TRCENA);
        t.write_word(0, 0xe0000e00, 1);
        t.write_word(0, 0xe0000e80, 1);
        t.sys.run_until(Tick(6));
        assert_eq!(
            t.sys.scs0.take_itm_packets(),
            [1, 1, 2, 1, 2, 3, 1, 2, 3, 4]
        );
    }

    // RP2350 §2.1.5. MEM-AP and SBA retain transfer size and alias bits.
    #[test]
    fn narrow_debug_store() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        let a = 0x400d_800c;
        assert!(t.write(1, a + 1, &[0x3c]));
        assert_eq!(t.sys.periph.sysctrl.watchdog.scratch(0), 0x3c3c_3c3c);
        assert_eq!(
            mimop::debug::DebugMachine::patch(&mut t.sys, a + 0x4002, &[0x0d, 0xf0]),
            2
        );
        assert_eq!(t.sys.periph.sysctrl.watchdog.scratch(0), 0xf00d_0000);

        let block: Vec<u8> = (1..=8).chain([9, 9]).collect();
        assert_eq!(mimop::debug::DebugMachine::patch(&mut t.sys, a, &block), 10);
        let scratch = |i| t.sys.periph.sysctrl.watchdog.scratch(i);
        assert_eq!(
            [scratch(0), scratch(1), scratch(2)],
            [0x0403_0201, 0x0807_0605, 0x0909_0909]
        );
    }

    // RP2350 §§3.7.4.10–11, Arm DDI0553 B14.2.
    #[test]
    fn probe_comparators() {
        for (index, function, value) in [
            (0, 5, 0x20000103u32),
            (2, 5, 0x200000f0),
            (3, 0x809, 0x12345678),
        ] {
            let mut t = Target::new(Rp2350System::new(), u64::MAX);
            assert_eq!(t.word(0, 0xe0001000) >> 28, 4);
            DebugTarget::write_memory(&mut t, 0x20000000, &[8, 0x60, 0xfe, 0xe7]);
            t.write_register(0, 15, 0x20000000);
            t.write_register(0, 0, 0x12345678);
            t.write_register(0, 1, 0x20000100);
            t.write_word(0, DEMCR_ADDR, 1 << 24);
            t.write_word(0, DHCSR_ADDR, 0xa05f0001);
            t.write_word(0, 0xe0001000, 1);
            t.write_word(0, 0xe0001004, u32::MAX);
            let a = 0xe0001020 + index * 16;
            t.write_word(0, a, value);
            t.write_word(0, a + 8, function | 0x10);
            if index == 2 {
                t.write_word(0, a + 16, 0x20000100);
                t.write_word(0, a + 24, 7);
            }
            t.run_until_stop(Tick(3));
            assert_eq!(t.word(0, DFSR_ADDR) & 4, 4);
            assert_eq!(t.read_register(0, 15), Some(0x20000002));
            assert_eq!(t.word(0, 0xe0001004), 0);
            assert_eq!(t.word(1, a), 0);
            assert_ne!(t.word(0, a + 8) & (1 << 24), 0);
        }
    }
    // RP2350 §3.7.4.11. The XOR alias reads back the inverse of the stored value.
    #[test]
    fn data_comparator_sees_the_stored_value() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        t.sys.periph.sysctrl.watchdog.set_scratch(0, u32::MAX);
        DebugTarget::write_memory(&mut t, 0x20000000, &[8, 0x60, 0xfe, 0xe7]);
        t.write_register(0, 15, 0x20000000);
        t.write_register(0, 0, 0x12345678);
        t.write_register(0, 1, 0x400d900c);
        t.write_word(0, DEMCR_ADDR, 1 << 24);
        t.write_word(0, DHCSR_ADDR, 0xa05f0001);
        t.write_word(0, 0xe0001050, 0x12345678);
        t.write_word(0, 0xe0001058, 0x819);
        t.run_until_stop(Tick(3));
        assert_eq!(t.sys.periph.sysctrl.watchdog.scratch(0), !0x12345678);
        assert_eq!(t.read_register(0, 15), Some(0x20000002));
        assert_ne!(t.word(0, 0xe0001058) & (1 << 24), 0);
    }
    // RP2350 §3.7.4.11. Restoring the machine while stopped must leave
    // the attached probe armed for the next store.
    #[test]
    fn watch_resume_and_unarmed_batch_equivalence() {
        use mimop::state::SaveState;
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        DebugTarget::write_memory(&mut t, 0x20000000, &[1, 0x30, 8, 0x60, 0xfc, 0xe7]);
        t.write_register(0, 15, 0x20000000);
        t.write_register(0, 1, 0x20000100);
        t.write_word(0, DEMCR_ADDR, 1 << 24);
        t.write_word(0, DHCSR_ADDR, 0xa05f0001);
        t.write_word(0, 0xe0001020, 0x20000100);
        t.write_word(0, 0xe0001028, 0x15);
        t.run_until_stop(Tick(1));
        let saved = t.sys.save_state().unwrap();
        for _ in 0..2 {
            t.sys.restore_state(&saved).unwrap();
            t.resume(0);
            assert_eq!(
                t.run_until_stop(Tick(5)),
                StopReason::Breakpoint(0x20000002)
            );
        }
        let mut a = t.sys;
        let mut b = a.fork().unwrap();
        let mut seed = 42u32;
        for _ in 0..5 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + (seed >> 24) {
                assert!(a.step_one());
            }
            b.run_until(a.current_tick);
            assert!(a.save_state().unwrap() == b.save_state().unwrap());
        }
    }
    // RP2350 §3.7.4.10. The eighth FPB slot belongs to its MEM-AP.
    #[test]
    fn fpb_last_slot_stops_before_execution() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        t.write_register(0, 15, 0x20000000);
        t.write_word(0, FP_COMP_BASE + 28, 0x20000001);
        t.write_word(0, FP_CTRL_ADDR, 3);
        assert_eq!(t.word(1, FP_COMP_BASE + 28), 0);
        assert_eq!(
            t.run_until_stop(Tick(1)),
            StopReason::Breakpoint(0x20000000)
        );
        assert_eq!(t.word(0, DFSR_ADDR), DFSR_BKPT);
        assert_eq!(t.current_tick(), Tick(0));
    }
    #[test]
    fn threads() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        DebugTarget::write_memory(&mut t, 0x20000000, &[7, 32, 254, 231]);
        for c in 0..2 {
            t.write_register(c, 15, 0x20000000);
            assert_eq!(t.single_step(c), StopReason::SingleStep);
            assert_eq!(t.read_register(c, 0), Some(7));
            let mut id = [0; 4];
            assert!(t.read(c, 0xd0000000, &mut id));
            assert_eq!(id[0], c);
        }
        t.set_breakpoint(0x20000002);
        t.resume(0);
        assert_eq!(
            t.run_until_stop(Tick(8)),
            StopReason::Breakpoint(0x20000002)
        );
    }
    #[test]
    fn an_unlaunched_core1_reports_sleep() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        assert_eq!(t.word(0, DHCSR_ADDR) & dhcsr::S_SLEEP, 0);
        assert_ne!(t.word(1, DHCSR_ADDR) & dhcsr::S_SLEEP, 0);
        t.write_word(1, DHCSR_ADDR, 0xa05f_0003);
        assert_eq!(t.word(1, DHCSR_ADDR) & dhcsr::S_SLEEP, 0);
    }
    #[test]
    fn private_banks() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        t.write_word(1, 0xe000ed08, 0x10000000);
        t.write_word(1, 0xe000ee08, 1);
        t.write_word(1, 0xe000ed08, 0x20000000);
        assert_eq!(t.word(1, 0xe000ed08), 0x20000000);
        t.write_word(1, 0xe000ee08, 3);
        assert_eq!(t.word(1, 0xe000ed08), 0x10000000);
        assert_eq!(t.word(0, 0xe000ed08), 0);
    }
    #[test]
    fn rescue() {
        let mut t = Target::new(Rp2350System::new(), u64::MAX);
        // RP2350 §3.5.8. The flag is sampled on release.
        t.root_access(0x80000, Some(1 << 31));
        assert_eq!(t.sys.periph.sysctrl.rom.powman.read(0x2c) & 16, 0);
        assert!(!t.poll());
        assert_eq!(t.root_access(0x80000, Some(0)), 0);
        assert_ne!(t.sys.periph.sysctrl.rom.powman.read(0x2c) & 16, 0);
        for (i, v) in [0xb007c0d3u32, 0xb007c0d3 ^ 0x4ff83f2d, 2, 0xb007c0d3]
            .into_iter()
            .enumerate()
        {
            assert!(t.write(0, 0x400d801c + i as u32 * 4, &v.to_le_bytes()));
        }
        t.write_word(0, 0xe000ed0c, 0x05fa0004);
        assert_eq!(t.sys.periph.sysctrl.watchdog.scratch(4), 0);
        assert!(!t.sys.halted);
        t.sys
            .load_flash_bytes(0x10000000, &[0, 64, 0, 32, 65, 0, 0, 16])
            .unwrap();
        t.write_word(1, DEMCR_ADDR, 1);
        t.write_word(0, DEMCR_ADDR, 1);
        t.write_word(0, 0xe000ed0c, 0x05fa0004);
        assert_eq!(t.read_register(0, 15), Some(0x10000040));
        assert!(t.is_halted(0));
        assert!(t.is_halted(1));
        assert_eq!(t.word(1, DFSR_ADDR), DFSR_VCATCH);
    }
}

#[test]
fn dbgforce_disconnects_external_debug() {
    // RP2350 §3.5.5.
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    let mut word = [0; 4];
    assert!(DapTarget::read(&mut t, 0, 0xd0000000, &mut word));
    t.sys.periph.sysctrl.syscfg.write(12, 8, WriteKind::Set);
    assert!(!DapTarget::read(&mut t, 0, 0xd0000000, &mut word));
}

// RP2350 §3.5.9.2. Key 5 opens all debug access, key 6 the Non-secure part.
#[test]
fn debug_keys_unlock_the_access_ports() {
    const DEVICE: u32 = 1 << 6;
    const SECURE: u32 = 1 << 23;
    const NONSECURE: u32 = 1 << 30;
    let keys = [
        [1u16, 2, 3, 4, 5, 6, 7, 8],
        [0xffff, 0, 0x8001, 0, 0, 0, 0, 0xa5a5],
    ];
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    t.write_word(0, DHCSR_ADDR, 0xa05f_0001);
    assert_eq!(t.csw(0, 0) & (DEVICE | SECURE), DEVICE | SECURE);
    assert_ne!(t.word(0, DHCSR_ADDR) & 1 << 20, 0);
    let otp = &mut t.sys.periph.sysctrl.rom.otp;
    for (n, key) in (4..).zip(keys) {
        for (i, half) in (0..).zip(key) {
            otp.preload_row(0xf48 + 8 * n + i, sysctrl::otp_encode(half));
        }
        otp.preload_row(0xf79 + n, 0x01_0101);
    }
    let enter = |t: &mut Target, key: [u16; 8]| {
        t.root_access(0x80004, Some(4));
        for bit in 0..128 {
            let csw = t.csw(0, NONSECURE);
            assert!(!t.permits(0, csw, DHCSR_ADDR));
            t.root_access(
                0x80004,
                Some(2 | u32::from(key[bit / 16] >> (bit % 16) & 1)),
            );
        }
    };
    for core in 0..2 {
        assert_eq!(t.csw(core, u32::MAX) & (DEVICE | SECURE), 0);
        assert!(!t.permits(core, NONSECURE, DHCSR_ADDR));
    }

    enter(&mut t, keys[1]);
    assert_eq!(t.csw(0, 0), DEVICE);
    assert!(t.permits(0, NONSECURE, DHCSR_ADDR));
    assert!(!t.permits(0, 0, DHCSR_ADDR));
    assert!(!t.permits(0, NONSECURE, 0x2000_0000));
    assert!(t.write(0, DHCSR_ADDR, &0xa05f_0003u32.to_le_bytes()));
    assert!(!t.is_halted(0));
    assert_eq!(t.word(0, DHCSR_ADDR) & 1 << 20, 0);

    enter(&mut t, keys[0]);
    assert_eq!(t.csw(0, 0), DEVICE | SECURE);
    assert!(t.permits(0, 0, 0x2000_0000));
    assert!(t.write(0, DHCSR_ADDR, &0xa05f_0003u32.to_le_bytes()));
    assert!(t.is_halted(0));

    t.root_access(0x80004, Some(4));
    assert_eq!(t.csw(0, 0), 0);
}

/// A core in Non-secure Thread mode, at a loop in Non-secure memory.
#[cfg(test)]
fn non_secure_loop() -> Target {
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    DebugTarget::write_memory(&mut t, 0x2000_0000, &[0xfe, 0xe7]);
    t.write_word(0, DHCSR_ADDR, 0xa05f_0003);
    // SAU region 0: the first 4 KiB of SRAM is Non-secure.
    for (address, value) in [
        (0xe000_edd8, 0),
        (0xe000_eddc, 0x2000_0000),
        (0xe000_ede0, 0x2000_0fe1),
        (0xe000_edd0, 1),
    ] {
        t.write_word(0, address, value);
    }
    t.write_word(0, DSCSR_ADDR, 0);
    t.write_register(0, 15, 0x2000_0000);
    t.write_register(0, 13, 0x2000_0800);
    t
}

// DDI0553 DSCSR and RDQQS: the host sees one bank of the System Control Space, and can
// move a halted core to the other state.
#[test]
fn banked_registers_follow_dscsr() {
    const VTOR: u32 = 0xe000_ed08;
    const MPU_RNR: u32 = 0xe000_ed98;
    const ITNS: u32 = 0xe000_e380;
    const ISER: u32 = 0xe000_e100;
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    t.write_word(0, DHCSR_ADDR, 0xa05f_0003);
    assert_eq!(t.word(0, DSCSR_ADDR), 3 << 16);
    for (select, vtor, region) in [(3, 0x1000_0000, 2), (1, 0x2000_0000, 5)] {
        t.write_word(0, DSCSR_ADDR, select | DSCSR_CDSKEY);
        t.write_word(0, VTOR, vtor);
        t.write_word(0, MPU_RNR, region);
    }
    for (cds, select, vtor, region) in [
        (DSCSR_CDS, 0, 0x1000_0000, 2),
        (0, 0, 0x2000_0000, 5),
        (0, 3, 0x1000_0000, 2),
        (DSCSR_CDS, 1, 0x2000_0000, 5),
    ] {
        t.write_word(0, DSCSR_ADDR, cds | select);
        assert_eq!(t.word(0, DSCSR_ADDR), cds | select | DSCSR_CDSKEY);
        assert_eq!([VTOR, MPU_RNR].map(|a| t.word(0, a)), [vtor, region]);
    }
    // The Non-secure view has the interrupts that ITNS gives to it, and no SAU.
    t.write_word(0, DSCSR_ADDR, 3 | DSCSR_CDSKEY);
    t.write_word(0, ITNS, 2);
    t.write_word(0, ISER, 3);
    assert_eq!([ITNS, ISER].map(|a| t.word(0, a)), [2, 3]);
    t.write_word(0, DSCSR_ADDR, 1 | DSCSR_CDSKEY);
    t.write_word(0, 0xe000_edd0, 1);
    assert_eq!([ITNS, ISER, 0xe000_edd0].map(|a| t.word(0, a)), [0, 2, 0]);
    assert_eq!(t.word(1, DSCSR_ADDR), 3 << 16);
}

// DDI0553 DCRSR: each state has its stack pointers, limits and special registers.
#[test]
fn core_registers_of_both_security_states() {
    let mut t = non_secure_loop();
    let mut transfer = |select: u32, write: Option<u32>| {
        let direction = match write {
            Some(value) => {
                t.write_word(0, DCRDR_ADDR, value);
                dcrsr::REGWNR
            }
            None => 0,
        };
        t.write_word(0, DCRSR_ADDR, select | direction);
        t.word(0, DCRDR_ADDR)
    };
    for select in 24..32 {
        transfer(select, Some(0x0100_0100 * select));
    }
    for select in 24..32 {
        assert_eq!(transfer(select, None), 0x0100_0100 * select);
    }
    transfer(0x22, Some(0x0b01_2001));
    transfer(0x23, Some(0x0200_4000));
    // FPCA exists once. SFPA is a Secure register.
    assert_eq!(transfer(0x22, None), 0x0901_2001 | 0x0200_0000);
    assert_eq!(transfer(0x23, None), 0x0200_4000);
    // The current state is Non-secure, in Thread mode with CONTROL.SPSEL set. A host that
    // may debug Secure state also sees SFPA here.
    assert_eq!(transfer(20, None), 0x0a00_4000);
    assert_eq!(transfer(17, None), 0x0100_0100 * 24);
    assert_eq!(transfer(13, None), 0x0100_0100 * 25);
}

// DDI0553 CanHaltOnEvent: without Secure debug a halt request waits for Non-secure state,
// and nothing Secure can be read.
#[test]
fn nonsecure_debug_halts_only_nonsecure_code() {
    let lock = |t: &mut Target| {
        let otp = &mut t.sys.periph.sysctrl.rom.otp;
        for (i, half) in (0..).zip([1u16, 2, 3, 4, 5, 6, 7, 8]) {
            otp.preload_row(0xf48 + 8 * 4 + i, sysctrl::otp_encode(half));
            otp.preload_row(0xf48 + 8 * 5 + i, sysctrl::otp_encode(half + 8));
        }
        otp.preload_row(0xf7d, 0x01_0101);
        otp.preload_row(0xf7e, 0x01_0101);
        t.key.count = 128;
        t.key.bits = (0..8).fold(0, |key, i| key | (i as u128 + 9) << (16 * i));
    };
    let mut t = non_secure_loop();
    t.write_register(0, arm_reg::MSP_S, 0x2000_1000);
    t.write_word(0, 0xe000_ee08, 3 | DSCSR_CDSKEY);
    lock(&mut t);
    // The selection of a bank has no effect, and Secure registers read as zero.
    assert_eq!(t.word(0, DSCSR_ADDR), 1 | DSCSR_CDSKEY);
    for (select, value) in [(26, 0), (24, 0x2000_0800)] {
        t.write_word(0, DCRSR_ADDR, select);
        assert_eq!(t.word(0, DCRDR_ADDR), value);
    }
    t.write_word(0, DSCSR_ADDR, DSCSR_CDS);
    assert!(t.is_non_secure(0));

    t.write_word(0, DHCSR_ADDR, 0xa05f_0001);
    t.run_until_stop(Tick(t.sys.current_tick.0 + 10));
    t.write_word(0, DHCSR_ADDR, 0xa05f_0003);
    assert!(t.is_halted(0));

    // A Secure loop of 16 instructions that ends with BXNS to the Non-secure loop.
    let mut t = non_secure_loop();
    t.write_word(0, DSCSR_ADDR, DSCSR_CDS);
    let mut code = [0x00, 0xbf].repeat(16);
    code.extend([0x04, 0x47]);
    DebugTarget::write_memory(&mut t, 0x2000_1000, &code);
    t.write_register(0, 15, 0x2000_1000);
    t.write_register(0, 0, 0x2000_0000);
    t.write_word(0, DHCSR_ADDR, 0xa05f_0001);
    lock(&mut t);
    t.write_word(0, DHCSR_ADDR, 0xa05f_0003);
    assert!(!t.is_halted(0));
    let reason = t.run_until_stop(Tick(t.sys.current_tick.0 + 100));
    assert_eq!(reason, StopReason::HaltRequest);
    assert!(t.is_halted(0) && t.is_non_secure(0));
    assert_eq!(t.read_register(0, 15), Some(0x2000_0000));
}

// §3.5.2 and §10.6.2: ACCESSCTRL admits the debugger by its own bit, and its attribute
// selects the SIO bank whatever state the core is in.
#[test]
fn bus_access_follows_the_host() {
    const ACCESSCTRL: u32 = 0x4006_0000;
    const SIO: u32 = 0xd000_0000;
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    let word = |t: &mut Target, csw: u32, address: u32| {
        let mut bytes = [0; 4];
        (t.permits(0, csw, address) && t.read(0, address, &mut bytes))
            .then(|| u32::from_le_bytes(bytes))
    };
    for (permissions, secure, non_secure) in [
        (0xfcu32, true, false),
        (0xff, true, true),
        // No processor may use the port.
        (0x8f, true, true),
        (0x7f, false, false),
    ] {
        // TIMER0
        let value = (0xacce_0000 | permissions).to_le_bytes();
        assert_eq!(t.sys.probe_write(ACCESSCTRL + 0x98, &value), 4);
        assert_eq!(word(&mut t, 0, 0x400b_0024).is_some(), secure);
        assert_eq!(word(&mut t, CSW_HNONSEC, 0x400b_0024).is_some(), non_secure);
    }
    // Spinlocks 0 and 1, one in each bank.
    assert_eq!(word(&mut t, 0, SIO + 0x100), Some(1));
    assert_eq!(word(&mut t, CSW_HNONSEC, SIO + 0x104), Some(2));
    assert_eq!(word(&mut t, 0, SIO + 0x5c), Some(1));
    assert_eq!(word(&mut t, CSW_HNONSEC, SIO + 0x5c), Some(2));
    for always_secure in [0x400e_0000, 0x4015_8000] {
        assert!(word(&mut t, 0, always_secure).is_some());
        assert_eq!(word(&mut t, CSW_HNONSEC, always_secure), None);
    }
}

// §10.6.2: FORCE_CORE_NS applies to the debugger on core 1 and to System Bus Access.
#[test]
fn forced_core1_changes_its_debugger() {
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    let mut bytes = [0; 4];
    for (force, reaches) in [(0xacce_0000u32, true), (0xacce_0002, false)] {
        assert!(t.write(0, 0x4006_0004, &force.to_le_bytes()));
        for address in [0x4008_0000, 0x400e_0000] {
            assert!(t.read(0, address, &mut bytes));
            assert_eq!(t.read(1, address, &mut bytes), reaches, "{address:#x}");
            assert_eq!(t.sys.probe_read(address, &mut bytes) == 4, reaches);
            assert_eq!(t.sys.probe_write(address, &bytes) == 4, reaches);
        }
    }
}
