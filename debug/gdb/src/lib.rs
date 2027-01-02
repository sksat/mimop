//! Cortex-M DebugTarget adapter for GDB and LLDB via gdbstub.

//! Wrap a Cortex-M system in [`GdbTarget`] and pass it to gdbstub with [`EventLoop`].
//! The system supplies [`DebugTarget`] operations and a
//! [`CortexMDebug`](mimop_cortex_m::debug::CortexMDebug) profile and active cores.
//! This crate translates GDB and LLDB requests, register packets, target XML
//! and stop replies. The caller owns the connection and the SoC executes instructions.
use core::{marker::PhantomData, num::NonZeroUsize};
use gdbstub::arch::{Arch, BreakpointKind, RegId, Registers};
use mimop::debug::{DebugTarget, arm_reg};
mod session;
pub use session::*;
mod profile;
pub use profile::*;
mod adapter;
pub use adapter::*;
#[cfg(test)]
mod tests;

pub trait GdbDebuggee: DebugTarget {
    fn mark_hardware(&mut self, _addr: u32, _enabled: bool) {}
    fn select_memory_core(&mut self, _core: u8) {}
    fn dwt(&mut self) -> Option<&mut mimop_cortex_m::v7m::scs::Dwt> {
        None
    }
    fn watches(&mut self) -> Option<&mut Vec<Watch>> {
        None
    }
    fn hit(&self) -> Option<(u8, Watch)> {
        None
    }
    type Profile: CortexMProfile;
    fn core_active(&self, core: mimop::debug::CoreId) -> bool {
        core < self.core_count()
    }
}

impl<T: mimop_cortex_m::debug::CortexMDebug> GdbDebuggee for T
where
    T::Profile: CortexMProfile,
{
    type Profile = T::Profile;
    fn dwt(&mut self) -> Option<&mut mimop_cortex_m::v7m::scs::Dwt> {
        mimop_cortex_m::debug::CortexMDebug::dwt(self)
    }
    fn hit(&self) -> Option<(u8, Watch)> {
        let (addr, f) = self.dwt_hit()?;
        Some((
            0,
            (
                addr,
                1,
                match f {
                    5 => WatchKind::Read,
                    6 => WatchKind::Write,
                    7 => WatchKind::ReadWrite,
                    _ => return None,
                },
            ),
        ))
    }
    fn select_memory_core(&mut self, core: u8) {
        mimop_cortex_m::debug::CortexMDebug::select_memory_core(self, core)
    }
    fn core_active(&self, core: mimop::debug::CoreId) -> bool {
        mimop_cortex_m::debug::CortexMDebug::core_active(self, core)
    }
}
pub struct CortexM<P>(PhantomData<P>);
pub type ArmCortexM0Plus = CortexM<ArmV6M>;
impl<P: CortexMProfile> Arch for CortexM<P> {
    type Usize = u32;
    type Registers = CortexMRegs<P>;
    type BreakpointKind = CortexMBreakpointKind;
    type RegId = CortexMRegId<P>;
    fn target_description_xml() -> Option<&'static str> {
        Some(P::xml())
    }
    fn lldb_register_info(i: usize) -> Option<gdbstub::arch::lldb::RegisterInfo<'static>> {
        P::lldb_register_info(i)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CortexMRegId<P>(usize, PhantomData<P>);
impl<P: CortexMProfile> RegId for CortexMRegId<P> {
    fn from_raw_id(i: usize) -> Option<(Self, Option<NonZeroUsize>)> {
        Some((
            Self(i, PhantomData),
            NonZeroUsize::new(P::layout().get(i)?.size()),
        ))
    }
    fn to_raw_id(&self) -> Option<usize> {
        Some(self.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CortexMRegs<P> {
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
    pub basepri: u32,
    pub faultmask: u32,
    pub s: [u32; 32],
    pub fpscr: u32,
    extra: Vec<u32>,
    profile: PhantomData<P>,
}
impl<P: CortexMProfile> CortexMRegs<P> {
    fn word_mut(&mut self, id: u16) -> &mut u32 {
        if P::PC != 15 {
            if id == P::PC {
                return &mut self.pc;
            }
            return self.extra_mut(id);
        }
        use arm_reg::*;
        match id {
            R0..=R12 => &mut self.r[id as usize],
            SP => &mut self.sp,
            LR => &mut self.lr,
            PC => &mut self.pc,
            XPSR => &mut self.xpsr,
            MSP => &mut self.msp,
            PSP => &mut self.psp,
            PRIMASK => &mut self.primask,
            BASEPRI => &mut self.basepri,
            FAULTMASK => &mut self.faultmask,
            CONTROL => &mut self.control,
            S0..=S31 => &mut self.s[(id - S0) as usize],
            FPSCR => &mut self.fpscr,
            _ => self.extra_mut(id),
        }
    }
    fn extra_mut(&mut self, id: u16) -> &mut u32 {
        let i = id as usize;
        if self.extra.len() <= i {
            self.extra.resize(i + 1, 0)
        }
        &mut self.extra[i]
    }
    fn ids() -> impl Iterator<Item = u16> {
        P::layout().iter().flat_map(|r| r.words())
    }
}
impl<P: CortexMProfile> Registers for CortexMRegs<P> {
    type ProgramCounter = u32;
    fn pc(&self) -> u32 {
        self.pc
    }
    fn gdb_serialize(&self, mut write_byte: impl FnMut(Option<u8>)) {
        let mut regs = self.clone();
        for spec in P::layout() {
            for id in spec.words() {
                for b in regs
                    .word_mut(id)
                    .to_le_bytes()
                    .into_iter()
                    .take(spec.size())
                {
                    write_byte(Some(b))
                }
            }
        }
    }
    fn gdb_deserialize(&mut self, mut bytes: &[u8]) -> Result<(), ()> {
        if bytes.len() != P::layout().iter().map(|r| r.size()).sum::<usize>() {
            return Err(());
        }
        for spec in P::layout() {
            for id in spec.words() {
                let n = spec.size().min(4);
                let mut b = [0; 4];
                b[..n].copy_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
                *self.word_mut(id) = u32::from_le_bytes(b)
            }
        }
        Ok(())
    }
}
pub fn gdb_reg_to_debug_reg(i: usize) -> Option<u16> {
    ArmV6M::layout().get(i)?.words().next()
}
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
pub fn stop_reason_to_signal(reason: &mimop::debug::StopReason) -> u8 {
    use mimop::debug::StopReason;
    match reason {
        StopReason::Dormant | StopReason::HaltRequest => signals::SIGINT,
        StopReason::Breakpoint(_) => signals::SIGTRAP,
        StopReason::SingleStep => signals::SIGTRAP,
        StopReason::Error(_) => signals::SIGILL,
    }
}
