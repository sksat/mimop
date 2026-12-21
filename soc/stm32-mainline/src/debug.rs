//! Host-side single-core debug control, independent of saved machine state.
use essiun_core::debug::BreakpointId;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct DebugState {
    halted: bool,
    points: BTreeMap<u32, BreakpointId>,
    next: u32,
    skip: Option<u32>,
}
impl DebugState {
    pub fn halted(&self) -> bool {
        self.halted
    }
    pub fn halt(&mut self) {
        self.halted = true;
        self.skip = None;
    }
    pub fn resume(&mut self, pc: u32) {
        self.halted = false;
        self.skip = self.points.contains_key(&pc).then_some(pc);
    }
    pub fn insert(&mut self, addr: u32) -> Option<BreakpointId> {
        if self.points.contains_key(&addr) {
            return None;
        }
        self.next = self.next.checked_add(1)?;
        let id = BreakpointId(self.next);
        self.points.insert(addr, id);
        Some(id)
    }
    pub fn remove(&mut self, id: BreakpointId) -> bool {
        let Some((&addr, _)) = self.points.iter().find(|(_, v)| **v == id) else {
            return false;
        };
        if self.skip == Some(addr) {
            self.skip = None;
        }
        self.points.remove(&addr).is_some()
    }
    pub fn has_breakpoints(&self) -> bool {
        !self.points.is_empty()
    }
    pub fn should_stop(&self, pc: u32) -> bool {
        self.skip != Some(pc) && self.points.contains_key(&pc)
    }
    /// A limit check alone must not consume the resume exemption.
    pub fn clear_skip(&mut self) {
        self.skip = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle() {
        let mut d = DebugState::default();
        let id = d.insert(4).unwrap();
        assert!(d.insert(4).is_none());
        d.resume(4);
        assert!(!d.should_stop(4));
        d.clear_skip();
        assert!(d.should_stop(4));
        d.halt();
        assert!(d.halted());
        assert!(d.remove(id));
        assert!(!d.remove(id));
        assert!(d.insert(8).unwrap().0 > id.0);
        d.resume(4);
        assert!(!d.halted());
        assert!(d.should_stop(8));
    }
}
