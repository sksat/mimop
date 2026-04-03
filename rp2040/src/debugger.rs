//! Debugger integration for RP2040 (GDB + LLDB via GDB RSP).
//!
//! Provides the `gdbstub` Arch definition for ARM Cortex-M0+ and the Target
//! adapter that bridges `gdbstub` to our `DebugTarget` trait.
//! Supports both GDB (Tier 1) and LLDB (Tier 2). See DESIGN.md §9.2.
//!
//! Phase G-2: ARM debug semantics (register map, XML target description, LLDB qRegisterInfo)
//! Phase G-3: GDB RSP server (gdbstub Target implementation, qProcessInfo for LLDB)

use core::num::NonZeroUsize;

use gdbstub::arch::{Arch, BreakpointKind, RegId, Registers};

// ---------------------------------------------------------------------------
// ARM Cortex-M0+ Architecture Definition (Phase G-2)
// ---------------------------------------------------------------------------

/// ARM Cortex-M0+ (ARMv6-M) architecture for gdbstub.
///
/// Zero-variant enum — only used at the type level.
pub enum ArmCortexM0Plus {}

impl Arch for ArmCortexM0Plus {
    type Usize = u32;
    type Registers = CortexMRegs;
    type BreakpointKind = CortexMBreakpointKind;
    type RegId = CortexMRegId;

    fn target_description_xml() -> Option<&'static str> {
        Some(TARGET_DESCRIPTION_XML)
    }

    fn lldb_register_info(reg_id: usize) -> Option<gdbstub::arch::lldb::RegisterInfo<'static>> {
        lldb_register_info(reg_id)
    }
}

/// GDB XML target description for ARM Cortex-M0+ (ARMv6-M).
///
/// Features:
/// - `org.gnu.gdb.arm.m-profile`: r0-r12, sp, lr, pc, xpsr
/// - `org.gnu.gdb.arm.m-system`: msp, psp, primask, control
///
/// basepri (reg 20) and faultmask (reg 21) are ARMv7-M only and excluded.
const TARGET_DESCRIPTION_XML: &str = r#"<?xml version="1.0"?>
<!DOCTYPE target SYSTEM "gdb-target.dtd">
<target version="1.0">
  <architecture>arm</architecture>
  <feature name="org.gnu.gdb.arm.m-profile">
    <reg name="r0" bitsize="32" regnum="0" type="uint32"/>
    <reg name="r1" bitsize="32" regnum="1" type="uint32"/>
    <reg name="r2" bitsize="32" regnum="2" type="uint32"/>
    <reg name="r3" bitsize="32" regnum="3" type="uint32"/>
    <reg name="r4" bitsize="32" regnum="4" type="uint32"/>
    <reg name="r5" bitsize="32" regnum="5" type="uint32"/>
    <reg name="r6" bitsize="32" regnum="6" type="uint32"/>
    <reg name="r7" bitsize="32" regnum="7" type="uint32"/>
    <reg name="r8" bitsize="32" regnum="8" type="uint32"/>
    <reg name="r9" bitsize="32" regnum="9" type="uint32"/>
    <reg name="r10" bitsize="32" regnum="10" type="uint32"/>
    <reg name="r11" bitsize="32" regnum="11" type="uint32"/>
    <reg name="r12" bitsize="32" regnum="12" type="uint32"/>
    <reg name="sp" bitsize="32" regnum="13" type="data_ptr"/>
    <reg name="lr" bitsize="32" regnum="14" type="code_ptr"/>
    <reg name="pc" bitsize="32" regnum="15" type="code_ptr"/>
    <reg name="xpsr" bitsize="32" regnum="16" type="uint32"/>
  </feature>
  <feature name="org.gnu.gdb.arm.m-system">
    <reg name="msp" bitsize="32" regnum="17" type="data_ptr"/>
    <reg name="psp" bitsize="32" regnum="18" type="data_ptr"/>
    <reg name="primask" bitsize="32" regnum="19" type="uint32"/>
    <reg name="control" bitsize="32" regnum="20" type="uint32"/>
  </feature>
</target>"#;

// ---------------------------------------------------------------------------
// LLDB register info (qRegisterInfo)
// ---------------------------------------------------------------------------

/// Provide LLDB with per-register metadata so it can correctly identify
/// the ARM Cortex-M0+ register set, especially the Thumb mode flag in xPSR.
///
/// Without this, LLDB defaults to ARM A-profile (32-bit ARM instructions)
/// and disassembles Thumb code incorrectly.
fn lldb_register_info(reg_id: usize) -> Option<gdbstub::arch::lldb::RegisterInfo<'static>> {
    use gdbstub::arch::lldb::{Encoding, Format, Generic, Register, RegisterInfo};

    let r = match reg_id {
        0..=12 => {
            static NAMES: [&str; 13] = [
                "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12",
            ];
            Register {
                name: NAMES[reg_id],
                alt_name: None,
                bitsize: 32,
                offset: reg_id * 4,
                encoding: Encoding::Uint,
                format: Format::Hex,
                set: "General Purpose Registers",
                gcc: Some(reg_id),
                dwarf: Some(reg_id),
                generic: match reg_id {
                    0 => Some(Generic::Arg1),
                    1 => Some(Generic::Arg2),
                    2 => Some(Generic::Arg3),
                    3 => Some(Generic::Arg4),
                    7 => Some(Generic::Fp), // r7 is frame pointer on Thumb
                    _ => None,
                },
                container_regs: None,
                invalidate_regs: None,
            }
        }
        13 => Register {
            name: "sp",
            alt_name: Some("r13"),
            bitsize: 32,
            offset: 13 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "General Purpose Registers",
            gcc: Some(13),
            dwarf: Some(13),
            generic: Some(Generic::Sp),
            container_regs: None,
            invalidate_regs: None,
        },
        14 => Register {
            name: "lr",
            alt_name: Some("r14"),
            bitsize: 32,
            offset: 14 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "General Purpose Registers",
            gcc: Some(14),
            dwarf: Some(14),
            generic: Some(Generic::Ra),
            container_regs: None,
            invalidate_regs: None,
        },
        15 => Register {
            name: "pc",
            alt_name: Some("r15"),
            bitsize: 32,
            offset: 15 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "General Purpose Registers",
            gcc: Some(15),
            dwarf: Some(15),
            generic: Some(Generic::Pc),
            container_regs: None,
            invalidate_regs: None,
        },
        16 => Register {
            name: "xpsr",
            alt_name: Some("cpsr"),
            bitsize: 32,
            offset: 16 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "General Purpose Registers",
            gcc: None,
            dwarf: None,
            generic: Some(Generic::Flags),
            container_regs: None,
            invalidate_regs: None,
        },
        17 => Register {
            name: "msp",
            alt_name: None,
            bitsize: 32,
            offset: 17 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "System Registers",
            gcc: None,
            dwarf: None,
            generic: None,
            container_regs: None,
            invalidate_regs: None,
        },
        18 => Register {
            name: "psp",
            alt_name: None,
            bitsize: 32,
            offset: 18 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "System Registers",
            gcc: None,
            dwarf: None,
            generic: None,
            container_regs: None,
            invalidate_regs: None,
        },
        19 => Register {
            name: "primask",
            alt_name: None,
            bitsize: 32,
            offset: 19 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "System Registers",
            gcc: None,
            dwarf: None,
            generic: None,
            container_regs: None,
            invalidate_regs: None,
        },
        20 => Register {
            name: "control",
            alt_name: None,
            bitsize: 32,
            offset: 20 * 4,
            encoding: Encoding::Uint,
            format: Format::Hex,
            set: "System Registers",
            gcc: None,
            dwarf: None,
            generic: None,
            container_regs: None,
            invalidate_regs: None,
        },
        _ => return Some(RegisterInfo::Done),
    };
    Some(RegisterInfo::Register(r))
}

/// Number of registers in the Cortex-M0+ GDB register file.
/// r0-r12 (13) + sp + lr + pc + xpsr + msp + psp + primask + control = 21.
///
/// Note: This differs from the DebugTarget register count (23) because the
/// GDB XML layout omits basepri and faultmask (ARMv7-M only), and renumbers
/// control to regnum 20.
const CORTEX_M0_GDB_REG_COUNT: usize = 21;

/// ARM Cortex-M0+ register file for GDB.
///
/// Serialized in the order defined by the XML target description:
/// r0-r12, sp, lr, pc, xpsr, msp, psp, primask, control.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CortexMRegs {
    /// r0-r12
    pub r: [u32; 13],
    /// Stack pointer (active MSP or PSP)
    pub sp: u32,
    /// Link register
    pub lr: u32,
    /// Program counter
    pub pc: u32,
    /// xPSR
    pub xpsr: u32,
    /// Main stack pointer
    pub msp: u32,
    /// Process stack pointer
    pub psp: u32,
    /// PRIMASK (only bit 0 is meaningful)
    pub primask: u32,
    /// CONTROL (bits 0-1: nPRIV, SPSEL)
    pub control: u32,
}

impl Registers for CortexMRegs {
    type ProgramCounter = u32;

    fn pc(&self) -> u32 {
        self.pc
    }

    fn gdb_serialize(&self, mut write_byte: impl FnMut(Option<u8>)) {
        // Serialize all registers as little-endian u32, in XML regnum order.
        let regs: [u32; CORTEX_M0_GDB_REG_COUNT] = [
            self.r[0],
            self.r[1],
            self.r[2],
            self.r[3],
            self.r[4],
            self.r[5],
            self.r[6],
            self.r[7],
            self.r[8],
            self.r[9],
            self.r[10],
            self.r[11],
            self.r[12],
            self.sp,
            self.lr,
            self.pc,
            self.xpsr,
            self.msp,
            self.psp,
            self.primask,
            self.control,
        ];
        for val in regs {
            for b in val.to_le_bytes() {
                write_byte(Some(b));
            }
        }
    }

    fn gdb_deserialize(&mut self, bytes: &[u8]) -> Result<(), ()> {
        if bytes.len() < CORTEX_M0_GDB_REG_COUNT * 4 {
            return Err(());
        }
        let read_u32 =
            |off: usize| -> u32 { u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()) };
        for i in 0..13 {
            self.r[i] = read_u32(i * 4);
        }
        self.sp = read_u32(13 * 4);
        self.lr = read_u32(14 * 4);
        self.pc = read_u32(15 * 4);
        self.xpsr = read_u32(16 * 4);
        self.msp = read_u32(17 * 4);
        self.psp = read_u32(18 * 4);
        self.primask = read_u32(19 * 4);
        self.control = read_u32(20 * 4);
        Ok(())
    }
}

/// ARM Cortex-M0+ register IDs for single-register access.
#[derive(Debug, Clone, Copy)]
pub enum CortexMRegId {
    /// General purpose register r0-r12
    Gpr(u8),
    /// Stack pointer (r13)
    Sp,
    /// Link register (r14)
    Lr,
    /// Program counter (r15)
    Pc,
    /// xPSR
    Xpsr,
    /// Main stack pointer
    Msp,
    /// Process stack pointer
    Psp,
    /// PRIMASK
    Primask,
    /// CONTROL
    Control,
}

impl RegId for CortexMRegId {
    fn from_raw_id(id: usize) -> Option<(Self, Option<NonZeroUsize>)> {
        let size4 = NonZeroUsize::new(4);
        match id {
            0..=12 => Some((CortexMRegId::Gpr(id as u8), size4)),
            13 => Some((CortexMRegId::Sp, size4)),
            14 => Some((CortexMRegId::Lr, size4)),
            15 => Some((CortexMRegId::Pc, size4)),
            16 => Some((CortexMRegId::Xpsr, size4)),
            17 => Some((CortexMRegId::Msp, size4)),
            18 => Some((CortexMRegId::Psp, size4)),
            19 => Some((CortexMRegId::Primask, size4)),
            20 => Some((CortexMRegId::Control, size4)),
            _ => None,
        }
    }

    fn to_raw_id(&self) -> Option<usize> {
        Some(match self {
            CortexMRegId::Gpr(n) => *n as usize,
            CortexMRegId::Sp => 13,
            CortexMRegId::Lr => 14,
            CortexMRegId::Pc => 15,
            CortexMRegId::Xpsr => 16,
            CortexMRegId::Msp => 17,
            CortexMRegId::Psp => 18,
            CortexMRegId::Primask => 19,
            CortexMRegId::Control => 20,
        })
    }
}

/// Breakpoint kind for ARM Cortex-M (Thumb mode).
///
/// Cortex-M0+ only supports 16-bit Thumb instructions, so breakpoints
/// are always 2 bytes (kind=2 in GDB protocol).
#[derive(Debug, Clone, Copy)]
pub enum CortexMBreakpointKind {
    /// 16-bit Thumb breakpoint (BKPT instruction)
    Thumb16,
}

impl BreakpointKind for CortexMBreakpointKind {
    fn from_usize(kind: usize) -> Option<Self> {
        match kind {
            2 => Some(CortexMBreakpointKind::Thumb16),
            // Accept kind=0 as default (GDB sometimes sends 0)
            0 => Some(CortexMBreakpointKind::Thumb16),
            // Accept kind=4 (LLDB sends 4-byte kind even for Thumb-only targets)
            4 => Some(CortexMBreakpointKind::Thumb16),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// GDB Signal Mapping
// ---------------------------------------------------------------------------

/// GDB signal numbers used in stop reply packets.
pub mod signals {
    /// SIGTRAP (5) — breakpoint hit or single-step complete.
    pub const SIGTRAP: u8 = 5;
    /// SIGINT (2) — debugger halt request (Ctrl+C).
    pub const SIGINT: u8 = 2;
    /// SIGILL (4) — illegal instruction / fatal error.
    pub const SIGILL: u8 = 4;
}

/// Map a `StopReason` to a GDB signal number.
pub fn stop_reason_to_signal(reason: &essiun_core::debug::StopReason) -> u8 {
    use essiun_core::debug::StopReason;
    match reason {
        StopReason::HaltRequest => signals::SIGINT,
        StopReason::Breakpoint(_) => signals::SIGTRAP,
        StopReason::SingleStep => signals::SIGTRAP,
        StopReason::Error(_) => signals::SIGILL,
    }
}

// ---------------------------------------------------------------------------
// Mapping helpers: DebugTarget register IDs ↔ GDB register IDs
// ---------------------------------------------------------------------------

/// Map a GDB register number (from XML) to a DebugTarget RegisterId.
///
/// GDB numbering (from our XML):
///   0-12: r0-r12, 13: sp, 14: lr, 15: pc, 16: xpsr,
///   17: msp, 18: psp, 19: primask, 20: control
///
/// DebugTarget numbering (RP2040 impl):
///   0-15: r0-r15, 16: xpsr, 17: msp, 18: psp, 19: primask,
///   20: basepri, 21: faultmask, 22: control
pub fn gdb_reg_to_debug_reg(gdb_reg: usize) -> Option<u16> {
    match gdb_reg {
        0..=16 => Some(gdb_reg as u16), // r0-r12, sp, lr, pc, xpsr: same numbering
        17 => Some(17),                 // msp
        18 => Some(18),                 // psp
        19 => Some(19),                 // primask
        20 => Some(22),                 // control → DebugTarget reg 22
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// GDB Target adapter (Phase G-3)
// ---------------------------------------------------------------------------

use std::collections::HashMap;

use essiun_core::debug::{BreakpointId, CoreId, DebugTarget};
use essiun_core::time::Tick;
use gdbstub::common::{Signal, Tid};
use gdbstub::stub::MultiThreadStopReason;
use gdbstub::target;
use gdbstub::target::ext::base::multithread::{
    MultiThreadBase, MultiThreadResume, MultiThreadResumeOps, MultiThreadSingleStep,
    MultiThreadSingleStepOps,
};
use gdbstub::target::{Target, TargetError, TargetResult};

use crate::system::Rp2040System;

/// Map core ID (0, 1) to GDB thread ID (must be non-zero).
pub fn core_to_tid(core: CoreId) -> Tid {
    Tid::new((core as usize) + 1).unwrap()
}

/// Map GDB thread ID back to core ID.
fn tid_to_core(tid: Tid) -> Result<CoreId, &'static str> {
    match tid.get() {
        1 => Ok(0),
        2 => Ok(1),
        _ => Err("invalid thread ID"),
    }
}

/// Per-core resume action for the current resume cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Stop is used when scheduler locking is enabled
enum ResumeAction {
    Continue,
    Step,
    Stop,
}

/// GDB Target adapter wrapping `Rp2040System`.
///
/// Bridges `gdbstub`'s `Target` trait to our `DebugTarget` trait.
/// Owns the resume action state needed by gdbstub's multi-step resume protocol.
pub struct GdbTarget {
    pub sys: Rp2040System,
    resume_actions: HashMap<CoreId, ResumeAction>,
    /// Tick limit for `run_until_stop` (configurable, default 1M ticks per batch).
    pub tick_batch_size: u64,
    /// GDB breakpoint addr → DebugTarget BreakpointId mapping.
    gdb_breakpoints: HashMap<u32, BreakpointId>,
}

impl GdbTarget {
    pub fn new(sys: Rp2040System) -> Self {
        Self {
            sys,
            resume_actions: HashMap::new(),
            tick_batch_size: 1_000_000,
            gdb_breakpoints: HashMap::new(),
        }
    }

    /// Run the emulator until a stop condition, returning the GDB stop reason.
    ///
    /// Called from `BlockingEventLoop::wait_for_stop_reason`.
    pub fn run_until_event(&mut self, mut poll_incoming: impl FnMut() -> bool) -> RunEvent {
        // Apply resume actions in two passes:
        // 1. Stop/Continue first — ensures scheduler locking freezes cores BEFORE step
        // 2. Step — takes immediate effect and returns
        for core in 0..self.sys.core_count() {
            match self
                .resume_actions
                .get(&core)
                .copied()
                .unwrap_or(ResumeAction::Continue)
            {
                ResumeAction::Stop => self.sys.halt(core),
                ResumeAction::Continue => self.sys.resume(core),
                ResumeAction::Step => {} // handled in pass 2
            }
        }
        for core in 0..self.sys.core_count() {
            if self.resume_actions.get(&core).copied() == Some(ResumeAction::Step) {
                let reason = self.sys.single_step(core);
                return match reason {
                    essiun_core::debug::StopReason::SingleStep => {
                        RunEvent::Stop(MultiThreadStopReason::DoneStep)
                    }
                    essiun_core::debug::StopReason::Breakpoint(_) => {
                        RunEvent::Stop(MultiThreadStopReason::SwBreak(core_to_tid(core)))
                    }
                    essiun_core::debug::StopReason::Error(_) => {
                        RunEvent::Stop(MultiThreadStopReason::Terminated(Signal::SIGILL))
                    }
                    essiun_core::debug::StopReason::HaltRequest => {
                        RunEvent::Stop(MultiThreadStopReason::Signal(Signal::SIGINT))
                    }
                };
            }
        }

        // Run in small batches, checking for incoming GDB data (Ctrl+C)
        // between batches. When a batch completes without a stop event,
        // keep running — don't synthesize a spurious SIGINT.
        let small_batch = 10_000u64;
        loop {
            let batch_end = Tick(self.sys.current_tick.0 + small_batch);
            let reason = self.sys.run_until_stop(batch_end);

            match &reason {
                essiun_core::debug::StopReason::Breakpoint(addr) => {
                    // Identify which core hit the breakpoint by checking
                    // which core's PC matches AND is now debug-halted.
                    let tid = if DebugTarget::is_halted(&self.sys, 0)
                        && self.sys.read_register(0, 15) == Some(*addr)
                    {
                        core_to_tid(0)
                    } else {
                        core_to_tid(1)
                    };
                    return RunEvent::Stop(MultiThreadStopReason::SwBreak(tid));
                }
                essiun_core::debug::StopReason::Error(_) => {
                    return RunEvent::Stop(MultiThreadStopReason::Terminated(Signal::SIGILL));
                }
                essiun_core::debug::StopReason::HaltRequest => {
                    // All cores stopped by debug halt?
                    let all_halted =
                        (0..self.sys.core_count()).all(|c| DebugTarget::is_halted(&self.sys, c));
                    if all_halted {
                        return RunEvent::Stop(MultiThreadStopReason::Signal(Signal::SIGINT));
                    }
                    // Otherwise: tick limit reached, keep running
                }
                essiun_core::debug::StopReason::SingleStep => {
                    return RunEvent::Stop(MultiThreadStopReason::DoneStep);
                }
            }

            // Check for incoming GDB data (Ctrl+C)
            if poll_incoming() {
                return RunEvent::IncomingData;
            }
        }
    }
}

/// Events returned by `GdbTarget::run_until_event`.
pub enum RunEvent {
    /// Target stopped for a reason.
    Stop(MultiThreadStopReason<u32>),
    /// Incoming GDB data detected (needs to read from connection).
    IncomingData,
}

// --- gdbstub Target trait ---

impl Target for GdbTarget {
    type Arch = ArmCortexM0Plus;
    type Error = &'static str;

    #[inline(always)]
    fn base_ops(&mut self) -> target::ext::base::BaseOps<'_, Self::Arch, Self::Error> {
        target::ext::base::BaseOps::MultiThread(self)
    }

    #[inline(always)]
    fn support_breakpoints(
        &mut self,
    ) -> Option<target::ext::breakpoints::BreakpointsOps<'_, Self>> {
        Some(self)
    }

    fn guard_rail_implicit_sw_breakpoints(&self) -> bool {
        true
    }

    /// (LLDB extension) Provide process info including the target triple.
    ///
    /// LLDB uses the triple from qProcessInfo to select the disassembler.
    /// We use `armv6m-none-eabi` (NOT `thumbv6m-*`) because LLDB ≤22.1.1
    /// fails to initialize DisassemblerLLVMC with `thumb*` + M-profile
    /// sub-arch triples (thumbv6m, thumbv7m, thumbv7em). Whether this is
    /// an intentional limitation or a bug is unclear; upstream status unknown.
    /// The `armv6m` variant works because LLDB's `IsAlwaysThumbInstructions()`
    /// recognizes `eCore_arm_armv6m` and enables Thumb disassembly regardless.
    #[inline(always)]
    fn support_process_info(
        &mut self,
    ) -> Option<target::ext::process_info::ProcessInfoOps<'_, Self>> {
        Some(self)
    }
}

// --- MultiThreadBase ---

impl MultiThreadBase for GdbTarget {
    fn read_registers(&mut self, regs: &mut CortexMRegs, tid: Tid) -> TargetResult<(), Self> {
        let core = tid_to_core(tid).map_err(TargetError::Fatal)?;
        for i in 0..13 {
            regs.r[i] = self.sys.read_register(core, i as u16).unwrap_or(0);
        }
        regs.sp = self.sys.read_register(core, 13).unwrap_or(0);
        regs.lr = self.sys.read_register(core, 14).unwrap_or(0);
        regs.pc = self.sys.read_register(core, 15).unwrap_or(0);
        regs.xpsr = self.sys.read_register(core, 16).unwrap_or(0);
        regs.msp = self.sys.read_register(core, 17).unwrap_or(0);
        regs.psp = self.sys.read_register(core, 18).unwrap_or(0);
        regs.primask = self.sys.read_register(core, 19).unwrap_or(0);
        regs.control = self.sys.read_register(core, 22).unwrap_or(0);
        Ok(())
    }

    fn write_registers(&mut self, regs: &CortexMRegs, tid: Tid) -> TargetResult<(), Self> {
        let core = tid_to_core(tid).map_err(TargetError::Fatal)?;
        for i in 0..13 {
            self.sys.write_register(core, i as u16, regs.r[i]);
        }
        self.sys.write_register(core, 13, regs.sp);
        self.sys.write_register(core, 14, regs.lr);
        self.sys.write_register(core, 15, regs.pc);
        self.sys.write_register(core, 16, regs.xpsr);
        self.sys.write_register(core, 17, regs.msp);
        self.sys.write_register(core, 18, regs.psp);
        self.sys.write_register(core, 19, regs.primask);
        self.sys.write_register(core, 22, regs.control);
        Ok(())
    }

    fn read_addrs(
        &mut self,
        start_addr: u32,
        data: &mut [u8],
        _tid: Tid,
    ) -> TargetResult<usize, Self> {
        Ok(self.sys.read_memory(start_addr, data))
    }

    fn write_addrs(&mut self, start_addr: u32, data: &[u8], _tid: Tid) -> TargetResult<(), Self> {
        let written = self.sys.write_memory(start_addr, data);
        if written == data.len() {
            Ok(())
        } else {
            Err(TargetError::NonFatal)
        }
    }

    #[inline(always)]
    fn list_active_threads(
        &mut self,
        register_thread: &mut dyn FnMut(Tid),
    ) -> Result<(), Self::Error> {
        register_thread(core_to_tid(0)); // Core 0 is always active
        if self.sys.core1.is_running() {
            register_thread(core_to_tid(1));
        }
        Ok(())
    }

    #[inline(always)]
    fn support_resume(&mut self) -> Option<MultiThreadResumeOps<'_, Self>> {
        Some(self)
    }
}

// --- MultiThreadResume ---

impl MultiThreadResume for GdbTarget {
    fn resume(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn clear_resume_actions(&mut self) -> Result<(), Self::Error> {
        self.resume_actions.clear();
        Ok(())
    }

    fn set_resume_action_continue(
        &mut self,
        tid: Tid,
        signal: Option<Signal>,
    ) -> Result<(), Self::Error> {
        if signal.is_some() {
            return Err("signals not supported");
        }
        let core = tid_to_core(tid)?;
        self.resume_actions.insert(core, ResumeAction::Continue);
        Ok(())
    }

    #[inline(always)]
    fn support_single_step(&mut self) -> Option<MultiThreadSingleStepOps<'_, Self>> {
        Some(self)
    }

    #[inline(always)]
    fn support_scheduler_locking(
        &mut self,
    ) -> Option<gdbstub::target::ext::base::multithread::MultiThreadSchedulerLockingOps<'_, Self>>
    {
        Some(self)
    }
}

// --- MultiThreadSingleStep ---

impl MultiThreadSingleStep for GdbTarget {
    fn set_resume_action_step(
        &mut self,
        tid: Tid,
        signal: Option<Signal>,
    ) -> Result<(), Self::Error> {
        if signal.is_some() {
            return Err("signals not supported");
        }
        let core = tid_to_core(tid)?;
        self.resume_actions.insert(core, ResumeAction::Step);
        Ok(())
    }
}

// --- MultiThreadSchedulerLocking ---

impl gdbstub::target::ext::base::multithread::MultiThreadSchedulerLocking for GdbTarget {
    fn set_resume_action_scheduler_lock(&mut self) -> Result<(), Self::Error> {
        // When scheduler locking is active, unmentioned threads must remain stopped.
        // This includes dormant core 1: if core 0 launches core 1 during a locked
        // resume, debug_halted[1] keeps it frozen until GDB explicitly resumes it.
        for core in 0..self.sys.core_count() {
            self.resume_actions
                .entry(core)
                .or_insert(ResumeAction::Stop);
        }
        Ok(())
    }
}

// --- ProcessInfo (LLDB extension) ---

impl target::ext::process_info::ProcessInfo for GdbTarget {
    fn process_info(
        &self,
        write_item: &mut dyn FnMut(&target::ext::process_info::ProcessInfoResponse<'_>),
    ) -> Result<(), Self::Error> {
        use gdbstub::common::{Endianness, Pid};
        use target::ext::process_info::ProcessInfoResponse;

        // Use "armv6m" (not "thumbv6m").
        //
        // Background: LLDB determines disassembly mode from the target triple,
        // not from xPSR T-bit (unlike GDB). The triple source priority is:
        //   qProcessInfo > qHostInfo > loaded ELF > XML <architecture>
        //
        // Investigation: tested all arm/thumb triple variants on LLDB 22.1.1:
        //   arm, armv6m, armv7m, armv7em, thumb → Thumb disassembly OK
        //   thumbv6m, thumbv7m, thumbv7em       → "Failed to disassemble memory"
        //
        // Root cause analysis (LLDB source):
        // - ArchSpec.cpp: IsAlwaysThumbInstructions() returns true for BOTH
        //   eCore_arm_armv6m and eCore_thumbv6m, so arm* triples correctly
        //   enable Thumb mode.
        // - DisassemblerLLVMC.cpp: has `if (triple.getArch() == llvm::Triple::arm)`
        //   check that takes a different path for thumb arch. This path apparently
        //   fails to initialize the disassembler for thumb* + M-profile sub-arch.
        //   llvm-mc handles the same triples fine, so this is LLDB-specific.
        // - Whether this is a bug or intentional limitation is unclear; no upstream
        //   issue was found. probe-rs also does not use qProcessInfo.
        //
        // RP2040 is Cortex-M0+ (ARMv6-M), so armv6m is architecturally correct.
        write_item(&ProcessInfoResponse::Triple("armv6m-none-eabi"));
        write_item(&ProcessInfoResponse::Endianness(Endianness::Little));
        write_item(&ProcessInfoResponse::PointerSize(4));
        write_item(&ProcessInfoResponse::Pid(Pid::new(1).unwrap()));
        Ok(())
    }
}

// --- Breakpoints ---

impl target::ext::breakpoints::Breakpoints for GdbTarget {
    #[inline(always)]
    fn support_sw_breakpoint(
        &mut self,
    ) -> Option<target::ext::breakpoints::SwBreakpointOps<'_, Self>> {
        Some(self)
    }
}

impl target::ext::breakpoints::SwBreakpoint for GdbTarget {
    fn add_sw_breakpoint(
        &mut self,
        addr: u32,
        _kind: CortexMBreakpointKind,
    ) -> TargetResult<bool, Self> {
        if self.gdb_breakpoints.contains_key(&addr) {
            return Ok(true);
        }
        if let Some(id) = self.sys.set_breakpoint(addr) {
            self.gdb_breakpoints.insert(addr, id);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn remove_sw_breakpoint(
        &mut self,
        addr: u32,
        _kind: CortexMBreakpointKind,
    ) -> TargetResult<bool, Self> {
        if let Some(id) = self.gdb_breakpoints.remove(&addr) {
            self.sys.clear_breakpoint(id);
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_description_xml_is_valid() {
        let xml = ArmCortexM0Plus::target_description_xml();
        assert!(xml.is_some());
        let xml = xml.unwrap();
        assert!(xml.contains("org.gnu.gdb.arm.m-profile"));
        assert!(xml.contains("org.gnu.gdb.arm.m-system"));
        assert!(xml.contains(r#"name="pc""#));
        assert!(xml.contains(r#"name="xpsr""#));
        assert!(xml.contains(r#"name="msp""#));
        assert!(xml.contains(r#"name="control""#));
        // Should NOT contain basepri/faultmask (ARMv7-M only)
        assert!(!xml.contains("basepri"));
        assert!(!xml.contains("faultmask"));
    }

    #[test]
    fn register_serialize_roundtrip() {
        let mut regs = CortexMRegs::default();
        regs.r[0] = 0xDEADBEEF;
        regs.pc = 0x20000100;
        regs.sp = 0x20042000;
        regs.xpsr = 0x61000000;
        regs.msp = 0x20042000;
        regs.primask = 1;
        regs.control = 0x02;

        // Serialize
        let mut bytes = Vec::new();
        regs.gdb_serialize(|b| bytes.push(b.unwrap()));
        assert_eq!(bytes.len(), CORTEX_M0_GDB_REG_COUNT * 4);

        // Deserialize
        let mut regs2 = CortexMRegs::default();
        regs2.gdb_deserialize(&bytes).unwrap();
        assert_eq!(regs, regs2);
    }

    #[test]
    fn reg_id_roundtrip() {
        // Test all valid register IDs
        for id in 0..=20 {
            let (reg, size) = CortexMRegId::from_raw_id(id).unwrap();
            assert_eq!(size, NonZeroUsize::new(4));
            assert_eq!(reg.to_raw_id(), Some(id));
        }
        // Invalid register ID
        assert!(CortexMRegId::from_raw_id(21).is_none());
        assert!(CortexMRegId::from_raw_id(100).is_none());
    }

    #[test]
    fn gdb_reg_mapping() {
        // Core regs: same numbering
        for i in 0..=16 {
            assert_eq!(gdb_reg_to_debug_reg(i), Some(i as u16));
        }
        // System regs
        assert_eq!(gdb_reg_to_debug_reg(17), Some(17)); // msp
        assert_eq!(gdb_reg_to_debug_reg(18), Some(18)); // psp
        assert_eq!(gdb_reg_to_debug_reg(19), Some(19)); // primask
        assert_eq!(gdb_reg_to_debug_reg(20), Some(22)); // control → 22
        // Invalid
        assert_eq!(gdb_reg_to_debug_reg(21), None);
    }

    #[test]
    fn stop_reason_signals() {
        use essiun_core::debug::StopReason;
        assert_eq!(
            stop_reason_to_signal(&StopReason::HaltRequest),
            signals::SIGINT
        );
        assert_eq!(
            stop_reason_to_signal(&StopReason::Breakpoint(0x1000)),
            signals::SIGTRAP
        );
        assert_eq!(
            stop_reason_to_signal(&StopReason::SingleStep),
            signals::SIGTRAP
        );
        assert_eq!(
            stop_reason_to_signal(&StopReason::Error("test".into())),
            signals::SIGILL
        );
    }

    #[test]
    fn breakpoint_kind_thumb() {
        assert!(CortexMBreakpointKind::from_usize(2).is_some());
        assert!(CortexMBreakpointKind::from_usize(0).is_some());
        // kind=4 accepted for LLDB compatibility (sends 4-byte kind for Thumb targets)
        assert!(CortexMBreakpointKind::from_usize(4).is_some());
        assert!(CortexMBreakpointKind::from_usize(3).is_none());
    }
}
