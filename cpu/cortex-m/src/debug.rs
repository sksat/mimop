//! Single-core halting debug. The host supplies power, memory and cache hooks.
/// Keep breakpoint checks outside the normal execution loop.
#[macro_export]
macro_rules! impl_cortex_m_debug {
    ([$($bounds:tt)*] $system:ty, $arch:ident, $count:expr $(, $visible:ident)? $(; $memory:ident)?) => {
        use mimop::debug::{BreakpointId, CoreId, DebugTarget, RegisterId, StopReason};
        impl $($bounds)* $system {
            pub(super) fn write_bus(
                bus: &mut impl mimop::bus::BusAccessor<()>,
                address: u32,
                data: &[u8],
            ) -> Result<(), mimop::bus::BusError> {
                match *data {
                    [v] => bus.write8(&(), address, v),
                    [a, b] => bus.write16(&(), address, u16::from_le_bytes([a, b])),
                    [a, b, c, d] => bus.write32(&(), address, u32::from_le_bytes([a, b, c, d])),
                    _ => unreachable!(),
                }
            }
            fn debug_halt(&mut self) {
                self.debug.halt();
                // Halting debug completes WFI/WFE (DDI0403E B1.5.19).
                self.wake_for_debug();
            }
            fn finish_debug_execution(&mut self, reason: StopReason) -> StopReason {
                if self.debug.end_execution() {
                    self.debug_halt();
                    return StopReason::Breakpoint(self.debug_pc());
                }
                self.stop_or(reason)
            }
            fn stop_or(&self, reason: StopReason) -> StopReason {
                self.halt_reason()
                    .map_or(reason, |s| StopReason::Error(s.into()))
            }
        }

        impl $($bounds)* DebugTarget for $system {
            fn core_count(&self) -> CoreId {
                1
            }
            fn current_tick(&self) -> Tick {
                self.tick
            }
            fn halt(&mut self, core: CoreId) {
                if core == 0 {
                    self.debug_halt();
                }
            }
            fn resume(&mut self, core: CoreId) {
                if core == 0 {
                    self.debug.resume(self.debug_pc());
                }
            }
            fn is_halted(&self, core: CoreId) -> bool {
                core != 0 || self.debug.halted() || self.is_halted()
            }
            fn reset(&mut self) {
                if let Err(reason) = self.reset() {
                    self.halt = Some(reason);
                }
            }
            fn single_step(&mut self, core: CoreId) -> StopReason {
                if core != 0 {
                    return StopReason::Error("invalid core ID".into());
                }
                if let Some(reason) = &self.halt {
                    self.debug.halt();
                    return StopReason::Error(reason.clone());
                }
                self.debug_halt();
                // Exception entry always stacks a frame, so SP tells entry apart
                // even when the vector targets the interrupted PC.
                let sp = |s: &Self| {
                    $crate::$arch::debug_regs::read_debug_register(
                        &s.cpu,
                        mimop::debug::arm_reg::SP,
                    )
                };
                self.debug.begin_execution();
                let before = (self.debug_pc(), sp(self));
                let advance = self.debug_boundary();
                // Exception entry can complete a halting step (DDI0403E C1.5.1).
                if self.halt.is_none() && (self.debug_pc(), sp(self)) == before {
                    advance(self);
                }
                // The pending step event also completes a newly executed WFI/WFE.
                self.debug_halt();
                self.finish_debug_execution(StopReason::SingleStep)
            }
            fn run_until_stop(&mut self, limit: Tick) -> StopReason {
                if self.debug.halted() || self.is_halted() {
                    return self.stop_or(StopReason::HaltRequest);
                }
                self.debug.begin_execution();
                if !self.debug.has_breakpoints() {
                    self.run_until_mode::<true>(limit);
                } else {
                    loop {
                        // At the limit only observe the PC, just as run_until leaves it.
                        let advance = (self.tick < limit).then(|| self.debug_boundary());
                        if self.halt.is_some() {
                            break;
                        }
                        let pc = self.debug_pc();
                        if self.debug.should_stop(pc) {
                            self.debug_halt();
                            return self.finish_debug_execution(StopReason::Breakpoint(pc));
                        }
                        let Some(advance) = advance else { break };
                        self.debug.clear_skip();
                        if !advance(self) || self.debug.trapped() {
                            break;
                        }
                    }
                }
                self.finish_debug_execution(StopReason::HaltRequest)
            }
            fn register_count(&self) -> RegisterId {
                $count
            }
            fn read_register(&self, core: CoreId, id: RegisterId) -> Option<u32> {
                $(if !self.bus.$visible() { return None; })?
                if core != 0 {
                    return None;
                }
                $crate::$arch::debug_regs::read_debug_register(&self.cpu, id)
            }
            fn write_register(&mut self, core: CoreId, id: RegisterId, value: u32) -> bool {
                $(if !self.bus.$visible() { return false; })?
                if core != 0
                    || !$crate::$arch::debug_regs::write_debug_register(
                        &mut self.cpu,
                        id,
                        value,
                    )
                {
                    return false;
                }
                self.boundary_dirty = true;
                true
            }
            fn set_breakpoint(&mut self, addr: u32) -> Option<BreakpointId> {
                self.peek(addr, 1)?;
                self.debug.insert(addr)
            }
            fn clear_breakpoint(&mut self, id: BreakpointId) -> bool {
                self.debug.remove(id)
            }

            fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
                $(if !self.bus.$visible() { return 0; })?
                $(if !self.bus.$memory(addr, buf.len()) { return 0; })?
                for (i, b) in buf.iter_mut().enumerate() {
                    let Some(v) = addr.checked_add(i as u32).and_then(|a| self.peek(a, 1)) else {
                        return i;
                    };
                    *b = v as u8;
                }
                buf.len()
            }
            fn read_memory_mut(&mut self, addr: u32, buf: &mut [u8]) -> usize {
                $(if !self.bus.$visible() { return 0; })?
                $(if !self.bus.$memory(addr, buf.len()) { return 0; })?
                if let Some(ok) = $crate::bmp::Machine::narrow_read(self, addr, buf) {
                    return if ok { buf.len() } else { 0 };
                }
                let mut n = 0;
                while n < buf.len() {
                    let Some(a) = addr.checked_add(n as u32) else {
                        break;
                    };
                    if let Some(v) = self.peek(a, 1) {
                        buf[n] = v as u8;
                        n += 1;
                    } else {
                        // A second read could consume another FIFO entry.
                        let Some(word) = self.debug_read_word(a & !3) else {
                            break;
                        };
                        let offset = (a & 3) as usize;
                        let len = (4 - offset).min(buf.len() - n);
                        buf[n..n + len].copy_from_slice(&word.to_le_bytes()[offset..offset + len]);
                        n += len;
                    }
                }
                n
            }
            fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
                $(if !self.bus.$visible() { return 0; })?
                $(if !self.bus.$memory(addr, data.len()) { return 0; })?
                if let Some(ok) = $crate::bmp::Machine::narrow_write(self, addr, data) {
                    return if ok { data.len() } else { 0 };
                }
                if data.is_empty() {
                    return 0;
                }
                // Some peek windows also cover MMIO, which debug_patch refuses.
                if self.peek(addr, 1).is_none() || !self.debug_patch(addr, data[0]) {
                    if matches!(data.len(), 1 | 2 | 4)
                        && (addr as usize).is_multiple_of(data.len())
                        && self.cpu_write_sized(addr, data).is_ok()
                    {
                        return data.len();
                    }
                    return 0;
                }
                let mut n = 1;
                for &byte in &data[1..] {
                    let Some(a) = addr.checked_add(n) else { break };
                    if !self.debug_patch(a, byte) {
                        break;
                    }
                    n += 1;
                }
                if n != 0 {
                    self.invalidate_debug_code();
                }
                n as usize
            }
        }
    };
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ArmV6M;
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ArmV7M;
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ArmV7EMFpu;
/// Armv8-M Mainline with the FPU and the Security Extension.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ArmV8MFpu;

/// Register set and cores currently visible to a debugger.
pub trait CortexMDebug: mimop::debug::DebugTarget {
    fn dwt(&mut self) -> Option<&mut crate::v7m::scs::Dwt> {
        None
    }
    fn dwt_hit(&self) -> Option<(u32, u32)> {
        None
    }
    /// Select the thread's private peripheral view for a debugger memory request.
    fn select_memory_core(&mut self, _core: u8) {}
    type Profile;
    fn core_active(&self, core: mimop::debug::CoreId) -> bool {
        core < self.core_count()
    }
}

pub struct Ap {
    pub idr: u32,
    pub base: u32,
    pub cfg: u32,
}
/// ADIv5 (IHI 0031, MEM-AP). Report failed transfers to the port.
/// A transfer stays within one aligned word.
pub trait DapTarget: Sized {
    fn jtag(&mut self, _cmd: &[u8]) -> Option<u32> {
        None
    }
    const DPIDR: u32;
    const TARGETID: u32;
    fn ap_register(&mut self, _i: u8, _a: u16, _w: Option<u32>) -> Option<Result<u32, ()>> {
        None
    }
    fn ap(index: u8) -> Option<Ap>;
    /// Map a CoreSight component base to a MEM-AP.
    fn mem_ap(_base: u64) -> Option<u8> {
        None
    }
    /// ADIv6 root components outside the MEM-AP register window.
    fn root_access(&mut self, _addr: u64, _write: Option<u32>) -> u32 {
        0
    }
    /// Route a transfer through the DP instance selected by SWD TARGETSEL.
    fn select_dp(&mut self, _instance: u8) {}
    /// A busy target can request an SWD retry without latching STICKYERR.
    fn wait(&mut self) -> bool {
        false
    }
    fn memory(&mut self, _ap: u8) -> Option<&mut dyn mimop::debug::DebugTarget> {
        None
    }
    /// The CSW that the host reads back. Targets that lock their debug access clear the
    /// enable bits.
    fn csw(&self, _ap: u8, csw: u32) -> u32 {
        csw
    }
    /// Whether the access port may issue a transfer with the attributes in `csw`. The
    /// transfer itself follows.
    fn permits(&mut self, _ap: u8, _csw: u32, _addr: u32) -> bool {
        true
    }
    fn read(&mut self, ap: u8, addr: u32, data: &mut [u8]) -> bool {
        self.memory(ap)
            .is_some_and(|core| core.read_memory(addr, data) == data.len())
    }
    fn write(&mut self, ap: u8, addr: u32, data: &[u8]) -> bool {
        self.memory(ap)
            .is_some_and(|core| core.write_memory(addr, data) == data.len())
    }
    fn reset(&mut self);
    fn rescue_request(&mut self, asserted: bool) {
        if !asserted {
            self.reset();
        }
    }
}

/// Host scheduling and diagnostics during a debug session.
pub trait DebugExecution {
    /// Advance a bounded batch. False allows the transport to sleep while halted.
    fn poll(&mut self) -> bool;
    fn warnings(&self) {}
}

// RP2350 §3.7.4.11. Compare the entire transfer, including its last byte.
#[test]
fn thumb_watch_ranges() {
    let r = |i| Some(if i == 1 { 0x20000000 } else { 4 });
    assert_eq!(thumb_access(0x6048, r), Some((0x20000004, 4, true)));
    assert_eq!(thumb_access(0x5808, r), Some((0x20000004, 4, false)));
    assert_eq!(thumb_access(0x2003f891, r), Some((0x20000003, 1, false)));
    assert_eq!(thumb_access(0x4770, r), None);
    assert_eq!(thumb_access(0x0f01e851, r), Some((0x20000004, 4, false)));
    assert_eq!(thumb_access(0x000ce8a1, r), Some((0x20000000, 8, true)));
    let eq = |i| if i == 16 { Some(8 << 8) } else { r(i) };
    assert_eq!(thumb_access(0x6048, eq), None);
}

// A data-value comparator sees the transferred register, not the target's readback.
#[test]
fn thumb_data_registers() {
    for (raw, r) in [
        (0x6048, Some(0)),
        (0x5808, Some(0)),
        (0x9304, Some(3)),
        (0x4d00, Some(5)),
        (0x2003f891, Some(2)),
        (0x0f01e851, None),
        (0xb510, None),
    ] {
        assert_eq!(thumb_data_register(raw), r, "{raw:#x}");
    }
}

/// Register that holds the data of a single-register Thumb load or store.
pub fn thumb_data_register(raw: u32) -> Option<u16> {
    let op = raw as u16;
    Some(match op {
        0x5000..=0x8fff => op & 7,
        0x4800..=0x4fff | 0x9000..=0x9fff => op >> 8 & 7,
        0xf800..=0xf9ff => (raw >> 28) as u16,
        _ => return None,
    })
}

/// Address, byte count and direction of a Thumb data transfer, before writeback.
/// Only used while the debugger has armed a data comparator.
pub fn thumb_access(raw: u32, r: impl Fn(u16) -> Option<u32>) -> Option<(u32, u32, bool)> {
    use crate::v7m::{CortexM3, execute::eval_condition, state::Apsr};
    let psr = r(16).unwrap_or_default();
    let it = (psr >> 8 & 0xfc) | (psr >> 25 & 3);
    if it & 15 != 0 && !eval_condition((it >> 4) as u8, &Apsr::<CortexM3>::from_xpsr_bits(psr)) {
        return None;
    }
    let op = raw as u16;
    let base = || r(op >> 3 & 7);
    let sp = || r(13);
    let pc = || Some(r(15)?.wrapping_add(4) & !3);
    let store = op & 0x800 == 0;
    let imm = (op >> 6 & 31) as u32;
    let offset = (op & 255) as u32 * 4;
    Some(match op {
        0x4800..=0x4fff => (pc()?.wrapping_add(offset), 4, false),
        0x5000..=0x5fff => {
            let k = (op >> 9 & 7) as usize;
            (
                base()?.wrapping_add(r(op >> 6 & 7)?),
                [4, 2, 1, 1, 4, 2, 1, 2][k],
                k < 3,
            )
        }
        0x6000..=0x8fff => {
            let n = [4, 1, 2][(op >> 12) as usize - 6];
            (base()?.wrapping_add(imm * n), n, store)
        }
        0x9000..=0x9fff => (sp()?.wrapping_add(offset), 4, store),
        0xb400..=0xb5ff | 0xbc00..=0xbdff => {
            let n = (op & 511).count_ones() * 4;
            (if store { sp()?.wrapping_sub(n) } else { sp()? }, n, store)
        }
        0xc000..=0xcfff => (r(op >> 8 & 7)?, (op & 255).count_ones() * 4, store),
        0xe800..=0xffff => return wide_access(raw, r),
        _ => return None,
    })
}

fn wide_access(raw: u32, r: impl Fn(u16) -> Option<u32>) -> Option<(u32, u32, bool)> {
    use crate::v7m::decode::{DecodedInsn::*, LoadStoreOp::*, decode};
    let insn = decode(raw as u16, Some((raw >> 16) as u16)).ok()?;
    let reg = |i: u8| r(i.into());
    let pc = reg(15)?.wrapping_add(4);
    let addr =
        |rn, offset| Some((if rn == 15 { pc & !3 } else { reg(rn)? }).wrapping_add_signed(offset));
    let single = |a, op| match op {
        Ldr => (a, 4, false),
        Str => (a, 4, true),
        Ldrb | Ldrsb => (a, 1, false),
        Strb => (a, 1, true),
        Ldrh | Ldrsh => (a, 2, false),
        Strh => (a, 2, true),
    };
    Some(match insn {
        LoadStoreImm {
            op, rn, imm, index, ..
        } => single(addr(rn, if index { imm } else { 0 })?, op),
        LoadStoreReg {
            op, rn, rm, shift, ..
        } => single(reg(rn)?.wrapping_add(reg(rm)? << shift), op),
        LoadStoreLiteral { op, imm, .. } => single(addr(15, imm)?, op),
        LoadStoreDual {
            rn,
            imm,
            index,
            load,
            ..
        } => (addr(rn, if index { imm } else { 0 })?, 8, !load),
        LdrdLiteral { imm, .. } => (addr(15, imm)?, 8, false),
        LoadExclusive { rn, size, imm, .. } | StoreExclusive { rn, size, imm, .. } => (
            addr(rn, imm.into())?,
            size.bytes(),
            matches!(insn, StoreExclusive { .. }),
        ),
        LoadAcquire { rn, size, .. } | StoreRelease { rn, size, .. } => {
            (reg(rn)?, size.bytes(), matches!(insn, StoreRelease { .. }))
        }
        LdmW {
            rn,
            register_list,
            decrement_before,
            ..
        }
        | StmW {
            rn,
            register_list,
            decrement_before,
            ..
        } => {
            let n = 4 * register_list.count_ones();
            (
                reg(rn)?.wrapping_sub(if decrement_before { n } else { 0 }),
                n,
                matches!(insn, StmW { .. }),
            )
        }
        Vldr { rn, imm, .. } | Vstr { rn, imm, .. } => {
            (addr(rn, imm)?, 4, matches!(insn, Vstr { .. }))
        }
        Vldr64 { rn, imm, .. } | Vstr64 { rn, imm, .. } => {
            (addr(rn, imm)?, 8, matches!(insn, Vstr64 { .. }))
        }
        Vldm {
            rn, count, add, fx, ..
        }
        | Vstm {
            rn, count, add, fx, ..
        } => {
            let n = 4 * u32::from(count);
            (
                reg(rn)?.wrapping_sub(if add { 0 } else { n + 4 * u32::from(fx) }),
                n,
                matches!(insn, Vstm { .. }),
            )
        }
        TableBranch { rn, rm, half } => {
            let n = if half { 2 } else { 1 };
            (
                (if rn == 15 { pc } else { reg(rn)? }).wrapping_add(reg(rm)?.wrapping_mul(n)),
                n,
                false,
            )
        }
        _ => return None,
    })
}
