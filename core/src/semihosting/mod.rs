//! Deterministic Arm AArch32 semihosting (Arm Semihosting ABI, "Semihosting operations").
//!
//! Supports SYS_OPEN, CLOSE, WRITEC, WRITE0, WRITE, READ, READC, ISERROR,
//! ISTTY, SEEK, FLEN, CLOCK, TIME, ERRNO, GET_CMDLINE, HEAPINFO, EXIT,
//! EXIT_EXTENDED, ELAPSED, and TICKFREQ. Host files are unsupported; `:tt`
//! stdin is EOF and SYS_READC returns -1. Unsupported file operations return
//! newlib-style ENOSYS (88); bad handles use EBADF (9), missing files ENOENT
//! (2), and invalid arguments EINVAL (22). Unreadable or unwritable guest pointers
//! return -1 with EINVAL, except SYS_WRITE returns the full length unwritten
//! with EINVAL. An unreadable SYS_EXIT_EXTENDED block exits with failure and
//! a warning. SYS_TIME is the configured Unix
//! epoch plus whole virtual seconds. A service call advances zero virtual time.

use crate::{board::BoardSystem, debug::CoreId, rtt_poller::RttMemory, time::Tick};

const BADF: u32 = 9;
const NOENT: u32 = 2;
const INVAL: u32 = 22;
const NOSYS: u32 = 88;
const MAX_TRANSFER: usize = 65536;
const SH_EXT_EXIT_EXTENDED: u8 = 0x01;
const SH_EXT_STDOUT_STDERR: u8 = 0x02;
const FEATURES: &[u8; 5] = &[
    b'S',
    b'H',
    b'F',
    b'B',
    SH_EXT_EXIT_EXTENDED | SH_EXT_STDOUT_STDERR,
];

const SYS_OPEN: u32 = 0x01;
const SYS_CLOSE: u32 = 0x02;
const SYS_WRITEC: u32 = 0x03;
const SYS_WRITE0: u32 = 0x04;
const SYS_WRITE: u32 = 0x05;
const SYS_READ: u32 = 0x06;
const SYS_READC: u32 = 0x07;
const SYS_ISERROR: u32 = 0x08;
const SYS_ISTTY: u32 = 0x09;
const SYS_SEEK: u32 = 0x0a;
const SYS_FLEN: u32 = 0x0c;
const SYS_CLOCK: u32 = 0x10;
const SYS_TIME: u32 = 0x11;
const SYS_ERRNO: u32 = 0x13;
const SYS_GET_CMDLINE: u32 = 0x15;
const SYS_HEAPINFO: u32 = 0x16;
const SYS_EXIT: u32 = 0x18;
const SYS_EXIT_EXTENDED: u32 = 0x20;
const SYS_ELAPSED: u32 = 0x30;
const SYS_TICKFREQ: u32 = 0x31;
const SYS_REMOVE: u32 = 0x0e;
const SYS_RENAME: u32 = 0x0f;
const SYS_TMPNAM: u32 = 0x0d;
const SYS_SYSTEM: u32 = 0x12;
const SYS_ENSURE: u32 = 0x0b;

const ADP_STOPPED_BRANCH_THROUGH_ZERO: u32 = 0x20020;
const ADP_STOPPED_UNDEFINED_INSTR: u32 = 0x20021;
const ADP_STOPPED_SOFTWARE_INTERRUPT: u32 = 0x20022;
const ADP_STOPPED_RUN_TIME_ERROR_UNKNOWN: u32 = 0x20023;
const ADP_STOPPED_APPLICATION_EXIT: u32 = 0x20026;

/// Guest exit reason and optional status (Arm Semihosting ABI, "SYS_EXIT" and "SYS_EXIT_EXTENDED").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitRequest {
    /// ADP_Stopped reason code (ABI "SYS_EXIT").
    pub reason: u32,
    /// Exit status from ABI "SYS_EXIT_EXTENDED", if supplied.
    pub subcode: Option<u32>,
}
impl ExitRequest {
    /// Convert ABI "SYS_EXIT" or "SYS_EXIT_EXTENDED" to a process status and diagnostic.
    pub fn status(self) -> (i32, Option<String>) {
        if self.reason == ADP_STOPPED_APPLICATION_EXIT {
            match self.subcode.unwrap_or(0) {
                n @ 0..=255 => (n as i32, None),
                n => (1, Some(format!("ApplicationExit status {n} exceeds 255"))),
            }
        } else {
            let name = match self.reason {
                ADP_STOPPED_RUN_TIME_ERROR_UNKNOWN => "RunTimeErrorUnknown",
                ADP_STOPPED_BRANCH_THROUGH_ZERO => "BranchThroughZero",
                ADP_STOPPED_UNDEFINED_INSTR => "UndefinedInstr",
                ADP_STOPPED_SOFTWARE_INTERRUPT => "SoftwareInterrupt",
                _ => "SemihostExit",
            };
            (1, Some(format!("{name} (0x{:x})", self.reason)))
        }
    }
}
/// Result of one semihosting operation (Arm Semihosting ABI, "Semihosting operations").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Retire the ABI call with this value in r0.
    Return(u32),
    /// Stop execution for ABI "SYS_EXIT" or "SYS_EXIT_EXTENDED".
    Exit(ExitRequest),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandleKind {
    Stdin,
    Stdout,
    Stderr,
    Features { offset: usize },
}
#[derive(Debug, Clone, Copy)]
struct Handle {
    id: u32,
    kind: HandleKind,
}

/// Deterministic semihosting service state (Arm Semihosting ABI, "Semihosting operations").
pub struct Semihost {
    cmdline: String,
    sys_clk_hz: u64,
    epoch: u64,
    errno: u32,
    next_handle: u32,
    handles: Vec<Handle>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    warnings: Vec<String>,
    refused_paths: Vec<Vec<u8>>,
    refused_paths_suppressed: bool,
    // Survives take_warnings(): hosts drain after every call, and a
    // firmware polling an unsupported op must not flood stderr.
    reported: Vec<u32>,
}
impl Semihost {
    /// Create ABI state with a command line, tick rate, and Unix epoch for "SYS_TIME".
    pub fn new(cmdline: impl Into<String>, sys_clk_hz: u64, epoch: u64) -> Self {
        Self {
            cmdline: cmdline.into(),
            sys_clk_hz,
            epoch,
            errno: 0,
            next_handle: 1,
            handles: Vec::new(),
            stdout: Vec::new(),
            stderr: Vec::new(),
            warnings: Vec::new(),
            reported: Vec::new(),
            refused_paths: Vec::new(),
            refused_paths_suppressed: false,
        }
    }
    /// Drain ABI `:tt` stdout and "SYS_WRITEC"/"SYS_WRITE0" bytes.
    pub fn take_stdout(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.stdout)
    }
    /// Drain ABI `:tt` stderr bytes written through "SYS_WRITE".
    pub fn take_stderr(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.stderr)
    }
    /// Drain human-readable warnings for refused operations and paths.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }
    fn warn_op(&mut self, op: u32) {
        if self.reported.contains(&op) {
            return;
        }
        self.reported.push(op);
        let name = match op {
            SYS_SYSTEM => "SYS_SYSTEM",
            SYS_REMOVE => "SYS_REMOVE",
            SYS_RENAME => "SYS_RENAME",
            SYS_TMPNAM => "SYS_TMPNAM",
            SYS_ENSURE => "SYS_ENSURE",
            _ => "unknown operation",
        };
        self.warnings
            .push(format!("{name} (0x{op:x}) is not supported"));
    }
    fn warn_path(&mut self, path: &[u8]) {
        if self.refused_paths.iter().any(|p| p == path) {
            return;
        }
        if self.refused_paths.len() == 16 {
            if !self.refused_paths_suppressed {
                self.warnings
                    .push("further refused opens suppressed".into());
                self.refused_paths_suppressed = true;
            }
            return;
        }
        self.refused_paths.push(path.to_vec());
        self.warnings.push(format!(
            "SYS_OPEN {:?} refused: host file access is disabled",
            String::from_utf8_lossy(path)
        ));
    }
    fn fail(&mut self, errno: u32) -> Action {
        self.errno = errno;
        Action::Return(u32::MAX)
    }
    fn handle(&self, id: u32) -> Option<HandleKind> {
        self.handles.iter().find(|h| h.id == id).map(|h| h.kind)
    }
    fn words<M: RttMemory + ?Sized>(mem: &M, ptr: u32, n: usize) -> Option<Vec<u32>> {
        let mut bytes = vec![0; n * 4];
        if mem.read_memory(ptr, &mut bytes) != bytes.len() {
            return None;
        }
        Some(
            bytes
                .as_chunks()
                .0
                .iter()
                .map(|&x| u32::from_le_bytes(x))
                .collect(),
        )
    }
    fn write_word<M: RttMemory + ?Sized>(mem: &mut M, ptr: u32, value: u32) -> bool {
        mem.write_memory(ptr, &value.to_le_bytes()) == 4
    }
    fn output(&mut self, kind: HandleKind, bytes: &[u8]) -> Action {
        match kind {
            HandleKind::Stdout => self.stdout.extend_from_slice(bytes),
            HandleKind::Stderr => self.stderr.extend_from_slice(bytes),
            _ => return self.fail(BADF),
        }
        Action::Return(0)
    }
    fn open<M: RttMemory + ?Sized>(&mut self, mem: &mut M, param: u32) -> Action {
        let Some(p) = Self::words(mem, param, 3) else {
            return self.fail(INVAL);
        };
        let Ok(len) = usize::try_from(p[2]) else {
            return self.fail(INVAL);
        };
        if len > 256 {
            return self.fail(INVAL);
        }
        let mut name = vec![0; len];
        if mem.read_memory(p[0], &mut name) != len {
            return self.fail(INVAL);
        }
        let kind = match (name.as_slice(), p[1]) {
            (b":tt", 0..=3) => HandleKind::Stdin,
            (b":tt", 4..=7) => HandleKind::Stdout,
            (b":tt", 8..=11) => HandleKind::Stderr,
            (b":semihosting-features", 0..=1) => HandleKind::Features { offset: 0 },
            (b":semihosting-features", _) | (b":tt", _) => return self.fail(INVAL),
            _ => {
                self.warn_path(&name);
                return self.fail(NOENT);
            }
        };
        let id = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        self.handles.push(Handle { id, kind });
        Action::Return(id)
    }
    fn transfer<M: RttMemory + ?Sized>(&mut self, mem: &mut M, op: u32, param: u32) -> Action {
        let Some(p) = Self::words(mem, param, 3) else {
            return self.fail(INVAL);
        };
        let Some(kind) = self.handle(p[0]) else {
            return self.fail(BADF);
        };
        let len = p[2] as usize;
        let chunk = len.min(MAX_TRANSFER);
        if op == SYS_WRITE {
            if !matches!(kind, HandleKind::Stdout | HandleKind::Stderr) {
                return self.fail(BADF);
            }
            let mut bytes = vec![0; chunk];
            if mem.read_memory(p[1], &mut bytes) != chunk {
                self.errno = INVAL;
                return Action::Return(p[2]);
            }
            self.output(kind, &bytes);
            Action::Return((len - chunk) as u32)
        } else {
            match kind {
                HandleKind::Stdin => Action::Return(p[2]),
                HandleKind::Features { offset } => {
                    if offset >= FEATURES.len() {
                        return Action::Return(p[2]);
                    }
                    let n = chunk.min(FEATURES.len().saturating_sub(offset));
                    if mem.write_memory(p[1], &FEATURES[offset..offset + n]) != n {
                        return self.fail(INVAL);
                    }
                    if let Some(h) = self.handles.iter_mut().find(|h| h.id == p[0]) {
                        h.kind = HandleKind::Features { offset: offset + n };
                    }
                    Action::Return(p[2] - n as u32)
                }
                _ => self.fail(BADF),
            }
        }
    }
    fn seek<M: RttMemory + ?Sized>(&mut self, mem: &mut M, param: u32) -> Action {
        let Some(p) = Self::words(mem, param, 2) else {
            return self.fail(INVAL);
        };
        match self.handles.iter_mut().find(|h| h.id == p[0]) {
            Some(Handle {
                kind: HandleKind::Features { offset },
                ..
            }) => {
                *offset = p[1] as usize;
                Action::Return(0)
            }
            Some(_) => self.fail(INVAL),
            None => self.fail(BADF),
        }
    }

    /// Service one ABI "Semihosting operations" call at `now` without advancing time.
    pub fn service<M: RttMemory + ?Sized>(
        &mut self,
        op: u32,
        param: u32,
        mem: &mut M,
        now: Tick,
    ) -> Action {
        match op {
            SYS_OPEN => self.open(mem, param),
            SYS_CLOSE => {
                let Some(handle) = Self::words(mem, param, 1).map(|p| p[0]) else {
                    return self.fail(INVAL);
                };
                let Some(i) = self.handles.iter().position(|h| h.id == handle) else {
                    return self.fail(BADF);
                };
                self.handles.remove(i);
                Action::Return(0)
            }
            SYS_WRITEC => {
                let mut b = [0];
                if mem.read_memory(param, &mut b) != 1 {
                    self.fail(INVAL)
                } else {
                    self.stdout.push(b[0]);
                    Action::Return(0)
                }
            }
            SYS_WRITE0 => {
                let mut bytes = Vec::new();
                for i in 0..MAX_TRANSFER {
                    let mut b = [0];
                    if mem.read_memory(param.wrapping_add(i as u32), &mut b) != 1 {
                        return self.fail(INVAL);
                    }
                    if b[0] == 0 {
                        self.stdout.extend_from_slice(&bytes);
                        return Action::Return(0);
                    }
                    bytes.push(b[0]);
                }
                self.fail(INVAL)
            }
            SYS_WRITE | SYS_READ => self.transfer(mem, op, param),
            SYS_READC => Action::Return(u32::MAX),
            SYS_ISERROR => {
                let Some(value) = Self::words(mem, param, 1).map(|p| p[0]) else {
                    return self.fail(INVAL);
                };
                Action::Return(u32::from((value as i32) < 0))
            }
            SYS_ISTTY => {
                let Some(handle) = Self::words(mem, param, 1).map(|p| p[0]) else {
                    return self.fail(INVAL);
                };
                match self.handle(handle) {
                    Some(HandleKind::Features { .. }) => Action::Return(0),
                    Some(_) => Action::Return(1),
                    None => self.fail(BADF),
                }
            }
            SYS_SEEK => self.seek(mem, param),
            SYS_FLEN => {
                let Some(handle) = Self::words(mem, param, 1).map(|p| p[0]) else {
                    return self.fail(INVAL);
                };
                match self.handle(handle) {
                    Some(HandleKind::Features { .. }) => Action::Return(FEATURES.len() as u32),
                    Some(_) => self.fail(INVAL),
                    None => self.fail(BADF),
                }
            }
            SYS_ENSURE | SYS_TMPNAM | SYS_REMOVE | SYS_RENAME | SYS_SYSTEM => {
                self.warn_op(op);
                self.fail(NOSYS)
            }
            SYS_CLOCK => Action::Return(if self.sys_clk_hz == 0 {
                0
            } else {
                ((now.0 as u128 * 100 / self.sys_clk_hz as u128) as u64) as u32
            }),
            SYS_TIME => Action::Return(
                self.epoch
                    .wrapping_add(now.0.checked_div(self.sys_clk_hz).unwrap_or(0))
                    as u32,
            ),
            SYS_ERRNO => Action::Return(self.errno),
            SYS_GET_CMDLINE => {
                let Some(p) = Self::words(mem, param, 2) else {
                    return self.fail(INVAL);
                };
                let bytes = self.cmdline.as_bytes();
                if (p[1] as usize) < bytes.len() + 1 {
                    return self.fail(INVAL);
                }
                let mut nul = bytes.to_vec();
                nul.push(0);
                if mem.write_memory(p[0], &nul) != nul.len()
                    || !Self::write_word(mem, param.wrapping_add(4), bytes.len() as u32)
                {
                    return self.fail(INVAL);
                }
                Action::Return(0)
            }
            SYS_HEAPINFO => {
                // All-zero bounds mean "unknown": newlib's crt0 then keeps its
                // linker-script heap/stack. The host has no view of the
                // firmware's memory map, so inventing bounds would be worse.
                let Some(p) = Self::words(mem, param, 1) else {
                    return self.fail(INVAL);
                };
                if mem.write_memory(p[0], &[0; 16]) == 16 {
                    Action::Return(0)
                } else {
                    self.fail(INVAL)
                }
            }
            SYS_EXIT => Action::Exit(ExitRequest {
                reason: param,
                subcode: None,
            }),
            SYS_EXIT_EXTENDED => {
                let Some(p) = Self::words(mem, param, 2) else {
                    self.warnings.push(format!(
                        "SYS_EXIT_EXTENDED argument block at 0x{param:x} is unreadable"
                    ));
                    return Action::Exit(ExitRequest {
                        reason: ADP_STOPPED_RUN_TIME_ERROR_UNKNOWN,
                        subcode: None,
                    });
                };
                Action::Exit(ExitRequest {
                    reason: p[0],
                    subcode: Some(p[1]),
                })
            }
            SYS_ELAPSED => {
                if mem.write_memory(param, &now.0.to_le_bytes()) == 8 {
                    Action::Return(0)
                } else {
                    self.fail(INVAL)
                }
            }
            SYS_TICKFREQ => Action::Return(self.sys_clk_hz as u32),
            _ => {
                self.warn_op(op);
                self.fail(NOSYS)
            }
        }
    }
}

/// Core boundary hooks for Arm BKPT #0xAB (Arm Semihosting ABI, "Semihosting calls").
pub trait SemihostTarget: RttMemory {
    /// Return a core whose next instruction in the next step is BKPT #0xAB (ABI "Semihosting calls").
    fn semihost_pending(&self) -> Option<CoreId>;
    /// Read r0 operation and r1 parameter before BKPT (ABI "Semihosting calls").
    fn semihost_args(&self, core: CoreId) -> (u32, u32);
    /// Set r0 and retire BKPT by PC += 2, advancing ITSTATE when inside an IT block.
    fn semihost_complete(&mut self, core: CoreId, r0: u32);
}
/// Object-safe board and semihosting boundary (Arm Semihosting ABI, "Semihosting calls").
pub trait SemihostBoard: BoardSystem + SemihostTarget {}
impl<T: BoardSystem + SemihostTarget + ?Sized> SemihostBoard for T {}
/// Reason a semihosting run returned (Arm Semihosting ABI, "Semihosting calls").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemihostStop {
    /// One ABI call completed on this core.
    Call(CoreId),
    /// The guest requested ABI "SYS_EXIT" or "SYS_EXIT_EXTENDED".
    Exit(ExitRequest),
    /// The board halted before another ABI "Semihosting calls" boundary.
    Halted,
    /// The virtual tick limit was reached before an ABI call.
    Limit,
}
/// Run to one ABI "Semihosting calls" boundary, exit, halt, or tick limit.
/// A core0 write into core1's next BKPT during that same tick can escape this
/// boundary check; RP2040 treats it as NOP, while RP2350 halts on Breakpoint.
pub fn run_semihosting_until<T: SemihostBoard + ?Sized>(
    target: &mut T,
    service: &mut Semihost,
    limit: Tick,
) -> SemihostStop {
    loop {
        // The limit is checked before servicing so a call (in particular an
        // exit) reached at the deadline cannot override a timeout; a caller
        // that only chunked the run services it on its next invocation.
        if target.is_halted() {
            return SemihostStop::Halted;
        }
        if target.current_tick() >= limit {
            return SemihostStop::Limit;
        }
        if let Some(core) = target.semihost_pending() {
            let (op, param) = target.semihost_args(core);
            let now = target.current_tick();
            match service.service(op, param, target, now) {
                Action::Return(value) => {
                    target.semihost_complete(core, value);
                    return SemihostStop::Call(core);
                }
                Action::Exit(exit) => return SemihostStop::Exit(exit),
            }
        }
        if !target.step_one() {
            return SemihostStop::Halted;
        }
    }
}

#[cfg(test)]
mod tests;
