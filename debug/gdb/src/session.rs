use super::*;
pub use gdbstub::target::ext::breakpoints::WatchKind;
use mimop::{
    debug::{BreakpointId, DebugMachine, StopReason},
    time::Tick,
};
use std::collections::BTreeSet;
pub type Watch = (u32, u32, WatchKind);
pub trait SessionProfile: CortexMProfile {
    fn trap(raw: u32) -> bool;
}
pub struct Session<M, P> {
    pub machine: M,
    halted: [bool; 2],
    skip: [Option<u32>; 2],
    points: BTreeSet<u32>,
    hardware: BTreeSet<u32>,
    watches: Vec<Watch>,
    hit: Option<(u8, Watch)>,
    profile: PhantomData<P>,
}
impl<M: DebugMachine, P: SessionProfile> Session<M, P> {
    pub fn new(machine: M) -> Self {
        Self {
            machine,
            halted: [false; 2],
            skip: [None; 2],
            points: Default::default(),
            hardware: Default::default(),
            watches: vec![],
            hit: None,
            profile: PhantomData,
        }
    }
    fn cycle(&mut self, step: Option<u8>) -> StopReason {
        let mut active = false;
        self.hit = None;
        for c in 0..self.machine.cores() {
            let i = c as usize;
            if step.map_or(self.halted[i] || !self.machine.active(c), |s| s != c) {
                continue;
            }
            active = true;
            let Some(pc) = self.machine.reg(c, P::PC) else {
                return StopReason::Error("invalid core".into());
            };
            let mut b = [0; 4];
            self.machine.read(pc, &mut b);
            let raw = u32::from_le_bytes(b);
            let skip = self.skip[i].take();
            if P::trap(raw) || (step.is_none() && skip != Some(pc) && self.points.contains(&pc)) {
                if !P::trap(raw) && self.hardware.contains(&pc) {
                    self.machine.hardware_breakpoint(c, raw);
                }
                self.skip[i] = Some(pc);
                self.halted[i] = true;
                return StopReason::Breakpoint(pc);
            }
            if !self.watches.is_empty()
                && let Some((a, n, w)) = self.machine.access(c, raw)
                && let Some(&watch) = self.watches.iter().find(|&&(base, len, k)| {
                    (a as u64) < base as u64 + len as u64
                        && (base as u64) < a as u64 + n as u64
                        && match k {
                            WatchKind::Write => w,
                            WatchKind::Read => !w || self.machine.read_modify_write(c, raw),
                            WatchKind::ReadWrite => true,
                        }
                })
            {
                self.hit = Some((c, watch))
            }
            if let Err(e) = self.machine.execute(c) {
                return StopReason::Error(e);
            }
        }
        if !active {
            return StopReason::HaltRequest;
        }
        if let Err(e) = self.machine.finish() {
            return StopReason::Error(e);
        }
        if let Some((c, (a, _, _))) = self.hit {
            self.halted[c as usize] = true;
            return StopReason::Breakpoint(a);
        }
        StopReason::SingleStep
    }
}
impl<M: DebugMachine, P: SessionProfile> GdbDebuggee for Session<M, P> {
    type Profile = P;
    fn mark_hardware(&mut self, addr: u32, enabled: bool) {
        if enabled {
            self.hardware.insert(addr);
        } else {
            self.hardware.remove(&addr);
        }
    }
    fn watches(&mut self) -> Option<&mut Vec<Watch>> {
        matches!(P::PC, 32 | 34).then_some(&mut self.watches)
    }
    fn hit(&self) -> Option<(u8, Watch)> {
        self.hit
    }
}
impl<M: DebugMachine, P: SessionProfile> DebugTarget for Session<M, P> {
    fn core_count(&self) -> u8 {
        self.machine.cores()
    }
    fn current_tick(&self) -> Tick {
        self.machine.now()
    }
    fn halt(&mut self, c: u8) {
        if let Some(h) = self.halted.get_mut(c as usize) {
            *h = true
        }
    }
    fn resume(&mut self, c: u8) {
        if let Some(h) = self.halted.get_mut(c as usize) {
            *h = false
        }
    }
    fn is_halted(&self, c: u8) -> bool {
        c >= self.core_count() || self.halted[c as usize]
    }
    fn single_step(&mut self, c: u8) -> StopReason {
        self.halt(c);
        self.cycle(Some(c))
    }
    fn reset(&mut self) {
        eprintln!("warning: reset unavailable in GDB session")
    }
    fn register_count(&self) -> u16 {
        P::layout().iter().flat_map(|r| r.words()).max().unwrap() + 1
    }
    fn read_register(&self, c: u8, r: u16) -> Option<u32> {
        self.machine.reg(c, r)
    }
    fn write_register(&mut self, c: u8, r: u16, v: u32) -> bool {
        self.machine.put(c, r, v)
    }
    fn read_memory(&self, a: u32, b: &mut [u8]) -> usize {
        self.machine.read(a, b)
    }
    fn write_memory(&mut self, a: u32, b: &[u8]) -> usize {
        self.machine.patch(a, b)
    }
    fn set_breakpoint(&mut self, a: u32) -> Option<BreakpointId> {
        self.points.insert(a).then_some(BreakpointId(a))
    }
    fn clear_breakpoint(&mut self, id: BreakpointId) -> bool {
        self.points.remove(&id.0)
    }
    fn run_until_stop(&mut self, end: Tick) -> StopReason {
        while self.machine.now() < end {
            let r = self.cycle(None);
            if r != StopReason::SingleStep {
                return r;
            }
        }
        StopReason::HaltRequest
    }
}
