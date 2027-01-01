use std::collections::HashMap;

use gdbstub::common::{Signal, Tid};
use gdbstub::stub::MultiThreadStopReason;
use gdbstub::target;
use gdbstub::target::ext::base::multithread::{
    MultiThreadBase, MultiThreadResume, MultiThreadResumeOps, MultiThreadSingleStep,
    MultiThreadSingleStepOps,
};
use gdbstub::target::{Target, TargetError, TargetResult};
use mimop::debug::{BreakpointId, CoreId, DebugTarget};
use mimop::time::Tick;

use super::*;
use gdbstub::{conn::ConnectionExt, stub::run_blocking};
use target::ext::base::single_register_access::{SingleRegisterAccess, SingleRegisterAccessOps};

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
/// Bridges `gdbstub`'s `Target` trait to our `DebugTarget` trait.
/// Owns the resume action state needed by gdbstub's multi-step resume protocol.
pub struct GdbTarget<T> {
    pub sys: T,
    resume_actions: HashMap<CoreId, ResumeAction>,
    /// Tick limit for `run_until_stop` (configurable, default 1M ticks per batch).
    pub tick_batch_size: u64,
    /// GDB breakpoint addr → DebugTarget BreakpointId mapping.
    gdb_breakpoints: HashMap<u32, BreakpointId>,
    arm_watches: Vec<Watch>,
    hardware: HashMap<u32, BreakpointId>,
}

impl<T: GdbDebuggee> GdbTarget<T> {
    pub fn new(sys: T) -> Self {
        Self {
            sys,
            resume_actions: HashMap::new(),
            tick_batch_size: 1_000_000,
            gdb_breakpoints: HashMap::new(),
            arm_watches: vec![],
            hardware: HashMap::new(),
        }
    }

    fn watches(&mut self) -> Option<&mut Vec<Watch>> {
        if T::Profile::PC == 15 {
            Some(&mut self.arm_watches)
        } else {
            self.sys.watches()
        }
    }
    /// Watched transfers that the cores are about to execute, with the PC of each.
    fn arm_hits(&self) -> Vec<(u8, u32, Watch)> {
        let hit = |c| {
            if !self.sys.core_active(c) || self.sys.is_halted(c) {
                return None;
            }
            let reg = |r| self.sys.read_register(c, r);
            let mut bytes = [0; 4];
            let pc = reg(15)?;
            if self.sys.read_memory(pc, &mut bytes) < 2 {
                return None;
            }
            let (a, n, w) = mimop_cortex_m::debug::thumb_access(u32::from_le_bytes(bytes), reg)?;
            let watch = self.arm_watches.iter().find(|&&(b, len, k)| {
                u64::from(a) < u64::from(b) + u64::from(len)
                    && u64::from(b) < u64::from(a) + u64::from(n)
                    && match k {
                        WatchKind::Read => !w,
                        WatchKind::Write => w,
                        WatchKind::ReadWrite => true,
                    }
            })?;
            Some((c, pc, *watch))
        };
        (0..self.sys.core_count()).filter_map(hit).collect()
    }
    fn firmware_trap(tid: Tid) -> RunEvent {
        // GDB silently resumes a swbreak stop if it has no breakpoint at the PC.
        RunEvent::Stop(MultiThreadStopReason::SignalWithThread {
            tid,
            signal: Signal::SIGTRAP,
        })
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
                    mimop::debug::StopReason::SingleStep => {
                        RunEvent::Stop(MultiThreadStopReason::DoneStep)
                    }
                    mimop::debug::StopReason::Breakpoint(_) => {
                        Self::firmware_trap(core_to_tid(core))
                    }
                    mimop::debug::StopReason::Dormant => {
                        eprintln!(
                            "DORMANT waiting for external input. Debugger power requests are unsupported"
                        );
                        RunEvent::Stop(MultiThreadStopReason::Signal(Signal::SIGINT))
                    }
                    mimop::debug::StopReason::Error(_) => {
                        RunEvent::Stop(MultiThreadStopReason::Terminated(Signal::SIGILL))
                    }
                    mimop::debug::StopReason::HaltRequest => {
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
            let start = self.sys.current_tick();
            let watched = if self.arm_watches.is_empty() {
                vec![]
            } else {
                self.arm_hits()
            };
            let batch_end = Tick(
                start.0
                    + if self.arm_watches.is_empty() {
                        small_batch
                    } else {
                        1
                    },
            );
            let reason = self.sys.run_until_stop(batch_end);

            // A tick can advance only the other core.
            if matches!(reason, mimop::debug::StopReason::HaltRequest)
                && let Some((c, _, (addr, _, kind))) = watched
                    .into_iter()
                    .find(|&(c, pc, _)| self.sys.read_register(c, 15) != Some(pc))
            {
                self.sys.halt(c);
                return RunEvent::Stop(MultiThreadStopReason::Watch {
                    tid: core_to_tid(c),
                    kind,
                    addr,
                });
            }
            if let Some((c, (addr, _, kind))) = self.sys.hit() {
                return RunEvent::Stop(MultiThreadStopReason::Watch {
                    tid: core_to_tid(c),
                    kind,
                    addr,
                });
            }
            match &reason {
                mimop::debug::StopReason::Breakpoint(addr) => {
                    // Identify which core hit the breakpoint by checking
                    // which core's PC matches AND is now debug-halted.
                    let tid = if DebugTarget::is_halted(&self.sys, 0)
                        && self.sys.read_register(0, T::Profile::PC) == Some(*addr)
                    {
                        core_to_tid(0)
                    } else {
                        core_to_tid(1)
                    };
                    return if self.hardware.contains_key(addr) {
                        RunEvent::Stop(MultiThreadStopReason::HwBreak(tid))
                    } else if self.gdb_breakpoints.contains_key(addr) {
                        RunEvent::Stop(MultiThreadStopReason::SwBreak(tid))
                    } else {
                        Self::firmware_trap(tid)
                    };
                }
                mimop::debug::StopReason::Dormant => {
                    eprintln!(
                        "DORMANT waiting for external input. Debugger power requests are unsupported"
                    );
                    return RunEvent::Stop(MultiThreadStopReason::Signal(Signal::SIGINT));
                }
                mimop::debug::StopReason::Error(_) => {
                    return RunEvent::Stop(MultiThreadStopReason::Terminated(Signal::SIGILL));
                }
                mimop::debug::StopReason::HaltRequest => {
                    // All cores stopped by debug halt?
                    let all_halted =
                        (0..self.sys.core_count()).all(|c| DebugTarget::is_halted(&self.sys, c));
                    if all_halted {
                        return RunEvent::Stop(MultiThreadStopReason::Signal(Signal::SIGINT));
                    }
                    // Otherwise: tick limit reached, keep running
                }
                mimop::debug::StopReason::SingleStep => {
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

impl<T: GdbDebuggee> Target for GdbTarget<T> {
    type Arch = CortexM<T::Profile>;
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

    #[inline(always)]
    fn support_process_info(
        &mut self,
    ) -> Option<target::ext::process_info::ProcessInfoOps<'_, Self>> {
        Some(self)
    }
}

// --- MultiThreadBase ---

impl<T: GdbDebuggee> MultiThreadBase for GdbTarget<T> {
    fn support_single_register_access(&mut self) -> Option<SingleRegisterAccessOps<'_, Tid, Self>> {
        Some(self)
    }
    fn read_registers(
        &mut self,
        regs: &mut CortexMRegs<T::Profile>,
        tid: Tid,
    ) -> TargetResult<(), Self> {
        let core = tid_to_core(tid).map_err(TargetError::Fatal)?;
        for id in CortexMRegs::<T::Profile>::ids() {
            *regs.word_mut(id) = self.sys.read_register(core, id).unwrap_or(0);
        }
        Ok(())
    }
    fn write_registers(
        &mut self,
        regs: &CortexMRegs<T::Profile>,
        tid: Tid,
    ) -> TargetResult<(), Self> {
        let core = tid_to_core(tid).map_err(TargetError::Fatal)?;
        let mut regs = regs.clone();
        for id in CortexMRegs::<T::Profile>::ids() {
            self.sys.write_register(core, id, *regs.word_mut(id));
        }
        Ok(())
    }
    fn read_addrs(
        &mut self,
        start_addr: u32,
        data: &mut [u8],
        _tid: Tid,
    ) -> TargetResult<usize, Self> {
        self.sys
            .select_memory_core(tid_to_core(_tid).map_err(TargetError::Fatal)?);
        Ok(self.sys.read_memory_mut(start_addr, data))
    }

    fn write_addrs(&mut self, start_addr: u32, data: &[u8], _tid: Tid) -> TargetResult<(), Self> {
        self.sys
            .select_memory_core(tid_to_core(_tid).map_err(TargetError::Fatal)?);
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
        for core in 0..self.sys.core_count() {
            if self.sys.core_active(core) {
                register_thread(core_to_tid(core));
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn support_resume(&mut self) -> Option<MultiThreadResumeOps<'_, Self>> {
        Some(self)
    }
}

// --- MultiThreadResume ---

impl<T: GdbDebuggee> MultiThreadResume for GdbTarget<T> {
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

impl<T: GdbDebuggee> MultiThreadSingleStep for GdbTarget<T> {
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

impl<T: GdbDebuggee> gdbstub::target::ext::base::multithread::MultiThreadSchedulerLocking
    for GdbTarget<T>
{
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

impl<T: GdbDebuggee> target::ext::process_info::ProcessInfo for GdbTarget<T> {
    fn process_info(
        &self,
        write_item: &mut dyn FnMut(&target::ext::process_info::ProcessInfoResponse<'_>),
    ) -> Result<(), Self::Error> {
        use gdbstub::common::{Endianness, Pid};
        use target::ext::process_info::ProcessInfoResponse;

        // qProcessInfo takes precedence over the ELF and XML triples in LLDB.
        // LLDB 22.1.1 selects Thumb mode for armv* M-profile triples via
        // IsAlwaysThumbInstructions, but fails to disassemble with thumbv*.
        write_item(&ProcessInfoResponse::Triple(T::Profile::TRIPLE));
        write_item(&ProcessInfoResponse::Endianness(Endianness::Little));
        write_item(&ProcessInfoResponse::PointerSize(4));
        write_item(&ProcessInfoResponse::Pid(Pid::new(1).unwrap()));
        Ok(())
    }
}

// --- Breakpoints ---

impl<T: GdbDebuggee> target::ext::breakpoints::Breakpoints for GdbTarget<T> {
    fn support_hw_breakpoint(
        &mut self,
    ) -> Option<target::ext::breakpoints::HwBreakpointOps<'_, Self>> {
        Some(self)
    }
    fn support_hw_watchpoint(
        &mut self,
    ) -> Option<target::ext::breakpoints::HwWatchpointOps<'_, Self>> {
        if self.sys.dwt().is_none() {
            self.watches()?;
        }
        Some(self)
    }
    #[inline(always)]
    fn support_sw_breakpoint(
        &mut self,
    ) -> Option<target::ext::breakpoints::SwBreakpointOps<'_, Self>> {
        Some(self)
    }
}

impl<T: GdbDebuggee> target::ext::breakpoints::SwBreakpoint for GdbTarget<T> {
    fn add_sw_breakpoint(
        &mut self,
        addr: u32,
        _kind: CortexMBreakpointKind,
    ) -> TargetResult<bool, Self> {
        if self.gdb_breakpoints.contains_key(&addr) {
            return Ok(true);
        }
        if let Some(id) = self
            .hardware
            .get(&addr)
            .copied()
            .or_else(|| self.sys.set_breakpoint(addr))
        {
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
            if !self.hardware.contains_key(&addr) {
                self.sys.clear_breakpoint(id);
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

impl<T: GdbDebuggee> SingleRegisterAccess<Tid> for GdbTarget<T> {
    fn read_register(
        &mut self,
        tid: Tid,
        id: CortexMRegId<T::Profile>,
        buf: &mut [u8],
    ) -> TargetResult<usize, Self> {
        let core = tid_to_core(tid).map_err(TargetError::Fatal)?;
        let spec = T::Profile::layout()[id.0];
        for (word, b) in spec.words().zip(buf[..spec.size()].chunks_mut(4)) {
            b.copy_from_slice(
                &self
                    .sys
                    .read_register(core, word)
                    .ok_or(TargetError::NonFatal)?
                    .to_le_bytes()[..b.len()],
            );
        }
        Ok(spec.size())
    }
    fn write_register(
        &mut self,
        tid: Tid,
        id: CortexMRegId<T::Profile>,
        val: &[u8],
    ) -> TargetResult<(), Self> {
        let core = tid_to_core(tid).map_err(TargetError::Fatal)?;
        let spec = T::Profile::layout()[id.0];
        if val.len() != spec.size() {
            return Err(TargetError::NonFatal);
        }
        for (word, b) in spec.words().zip(val.chunks(4)) {
            let mut bytes = [0; 4];
            bytes[..b.len()].copy_from_slice(b);
            if !self
                .sys
                .write_register(core, word, u32::from_le_bytes(bytes))
            {
                return Err(TargetError::NonFatal);
            }
        }
        Ok(())
    }
}
pub struct EventLoop<T, C>(PhantomData<(T, C)>);
impl<T: GdbDebuggee, C: ConnectionExt> run_blocking::BlockingEventLoop for EventLoop<T, C> {
    type Target = GdbTarget<T>;
    type Connection = C;
    type StopReason = MultiThreadStopReason<u32>;

    fn wait_for_stop_reason(
        target: &mut GdbTarget<T>,
        conn: &mut Self::Connection,
    ) -> Result<
        run_blocking::Event<Self::StopReason>,
        run_blocking::WaitForStopReasonError<
            <Self::Target as Target>::Error,
            <Self::Connection as gdbstub::conn::Connection>::Error,
        >,
    > {
        let poll_incoming = || conn.peek().map(|b| b.is_some()).unwrap_or(true);

        match target.run_until_event(poll_incoming) {
            RunEvent::Stop(reason) => Ok(run_blocking::Event::TargetStopped(reason)),
            RunEvent::IncomingData => {
                let byte = conn
                    .read()
                    .map_err(run_blocking::WaitForStopReasonError::Connection)?;
                Ok(run_blocking::Event::IncomingData(byte))
            }
        }
    }

    fn on_interrupt(
        _target: &mut GdbTarget<T>,
    ) -> Result<Option<MultiThreadStopReason<u32>>, <GdbTarget<T> as Target>::Error> {
        Ok(Some(MultiThreadStopReason::Signal(
            gdbstub::common::Signal::SIGINT,
        )))
    }
}

impl<T: GdbDebuggee> target::ext::breakpoints::HwBreakpoint for GdbTarget<T> {
    fn add_hw_breakpoint(&mut self, a: u32, _k: CortexMBreakpointKind) -> TargetResult<bool, Self> {
        if self.hardware.contains_key(&a) {
            return Ok(true);
        }
        if let Some(id) = self
            .gdb_breakpoints
            .get(&a)
            .copied()
            .or_else(|| self.sys.set_breakpoint(a))
        {
            self.sys.mark_hardware(a, true);
            self.hardware.insert(a, id);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn remove_hw_breakpoint(
        &mut self,
        a: u32,
        _k: CortexMBreakpointKind,
    ) -> TargetResult<bool, Self> {
        let Some(id) = self.hardware.remove(&a) else {
            return Ok(false);
        };
        self.sys.mark_hardware(a, false);
        if !self.gdb_breakpoints.contains_key(&a) {
            self.sys.clear_breakpoint(id);
        }
        Ok(true)
    }
}
impl<T: GdbDebuggee> target::ext::breakpoints::HwWatchpoint for GdbTarget<T> {
    fn add_hw_watchpoint(&mut self, a: u32, n: u32, k: WatchKind) -> TargetResult<bool, Self> {
        if let Some(dwt) = self.sys.dwt() {
            return Ok(dwt.watch(
                a,
                n,
                match k {
                    WatchKind::Read => 5,
                    WatchKind::Write => 6,
                    WatchKind::ReadWrite => 7,
                },
                true,
            ));
        }
        let w = self.watches().ok_or(TargetError::NonFatal)?;
        if n == 0 {
            return Ok(false);
        }
        w.push((a, n, k));
        Ok(true)
    }
    fn remove_hw_watchpoint(&mut self, a: u32, n: u32, k: WatchKind) -> TargetResult<bool, Self> {
        if let Some(dwt) = self.sys.dwt() {
            return Ok(dwt.watch(
                a,
                n,
                match k {
                    WatchKind::Read => 5,
                    WatchKind::Write => 6,
                    WatchKind::ReadWrite => 7,
                },
                false,
            ));
        }
        let w = self.watches().ok_or(TargetError::NonFatal)?;
        let old = w.len();
        w.retain(|x| *x != (a, n, k));
        Ok(old != w.len())
    }
}
