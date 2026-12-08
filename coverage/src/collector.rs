//! Exact instruction hits and a best-effort shadow-stack time profile.
use crate::{elf::FirmwareInfo, isa, symbols::SymId};
use essiun_core::exec_observe::ExecObserver;
use rustc_hash::FxHashMap;
use std::collections::HashMap;

const CAP: usize = 256;

type FastMap<K, V> = FxHashMap<K, V>;

#[derive(Default)]
struct HitSection {
    start: u32,
    end: u32,
    counts: Vec<u64>,
}

impl HitSection {
    fn slot(&self, pc: u32) -> Option<usize> {
        let offset = pc.checked_sub(self.start)?;
        (pc < self.end && offset % 2 == 0).then_some((offset / 2) as usize)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum Label {
    Core(u8),
    Truncated,
    Sym(SymId),
    Exception(u16),
    Idle,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    parent: Option<usize>,
    label: Label,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Call,
    Exception(u16),
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    call_site: u32,
    return_addr: u32,
    kind: Kind,
    entered: bool,
    node: usize,
}

#[derive(Default)]
pub(crate) struct Core {
    pub(crate) first_tick: Option<u64>,
    pub(crate) next_free: Option<u64>,
    last_pc: Option<u32>,
    entry_boundary: bool,
    frames: Vec<Frame>,
    exception_floor: usize,
    truncated: bool,
    root: usize,
    raw_root: usize,
    hits: Vec<HitSection>,
    hit_section: Option<usize>,
    sparse_hits: FastMap<u32, u64>,
    pub(crate) self_ticks: Vec<u64>,
    pub(crate) retired: Vec<u64>,
    entries: Vec<u64>,
    pub(crate) idle_ticks: u64,
    pub(crate) total_ticks: u64,
    cached: Option<(u32, u32, SymId, Option<usize>)>,
    leaf: Option<(usize, SymId, usize)>,
}

/// Collects execution observations. Call [`finish`](Self::finish) once at the virtual end tick before exporting.
pub struct Collector {
    /// Parsed firmware metadata.
    pub firmware: FirmwareInfo,
    pub(crate) cores: Vec<Core>,
    nodes: Vec<Node>,
    edges: FastMap<(usize, Label), usize>,
    pub(crate) weights: Vec<u64>,
    /// Last supplied end tick.
    pub end_tick: u64,
}

/// Aggregate execution counts for a finished collector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Summary {
    /// Total retired instructions across cores.
    pub retired: u64,
    /// Distinct instruction addresses reached.
    pub covered_instructions: usize,
    /// Covered and available source lines, when DWARF lines exist.
    pub covered_lines: Option<(usize, usize)>,
    /// Total attributed virtual ticks across cores.
    pub profile_ticks: u64,
}

impl Collector {
    /// Creates an empty collector for one firmware image.
    pub fn new(firmware: FirmwareInfo) -> Self {
        Self {
            firmware,
            cores: Vec::new(),
            nodes: Vec::new(),
            edges: FastMap::default(),
            weights: Vec::new(),
            end_tick: 0,
        }
    }
    fn child(&mut self, parent: usize, label: Label) -> usize {
        if let Some(&id) = self.edges.get(&(parent, label)) {
            return id;
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            parent: Some(parent),
            label,
        });
        self.weights.push(0);
        self.edges.insert((parent, label), id);
        id
    }
    fn core(&mut self, core: u8, tick: u64) -> usize {
        let index = core as usize;
        if self.cores.len() <= index {
            self.cores.resize_with(index + 1, Core::default);
        }
        if self.cores[index].first_tick.is_none() {
            let root = self.nodes.len();
            self.nodes.push(Node {
                parent: None,
                label: Label::Core(core),
            });
            self.weights.push(0);
            self.cores[index]
                .self_ticks
                .resize(self.firmware.symbols.len(), 0);
            self.cores[index]
                .retired
                .resize(self.firmware.symbols.len(), 0);
            self.cores[index]
                .entries
                .resize(self.firmware.symbols.functions.len(), 0);
            self.cores[index].hits = self
                .firmware
                .executable_sections
                .iter()
                .map(|&(start, end)| HitSection {
                    start,
                    end,
                    counts: vec![0; (end - start).div_ceil(2) as usize],
                })
                .collect();
            self.cores[index].root = root;
            self.cores[index].raw_root = root;
            self.cores[index].first_tick = Some(tick);
        }
        index
    }
    fn sym(&mut self, core: usize, pc: u32) -> SymId {
        if let Some((start, end, id, _)) = self.cores[core].cached
            && pc >= start
            && pc < end
        {
            return id;
        }
        let (start, end, id) = self.firmware.symbols.lookup_range(pc);
        let function = self
            .firmware
            .symbols
            .functions
            .binary_search_by_key(&start, |f| f.start)
            .ok();
        self.cores[core].cached = Some((start, end, id, function));
        id
    }
    fn truncate_frames(&mut self, core: usize, len: usize) {
        let c = &mut self.cores[core];
        c.frames.truncate(len);
        if len < c.exception_floor {
            c.exception_floor = c
                .frames
                .iter()
                .rposition(|f| matches!(f.kind, Kind::Exception(_)))
                .map_or(0, |i| i + 1);
        }
    }
    fn parent(&self, core: usize) -> usize {
        self.cores[core]
            .frames
            .last()
            .map_or(self.cores[core].root, |f| f.node)
    }
    fn leaf(&mut self, core: usize, parent: usize, sym: SymId) -> usize {
        if let Some((cached_parent, cached_sym, node)) = self.cores[core].leaf
            && cached_parent == parent
            && cached_sym == sym
        {
            return node;
        }
        let node = self.child(parent, Label::Sym(sym));
        self.cores[core].leaf = Some((parent, sym, node));
        node
    }

    fn weight(&mut self, core: usize, node: usize, ticks: u64) {
        self.weights[node] += ticks;
        self.cores[core].total_ticks += ticks;
    }
    fn hit(&mut self, core: usize, pc: u32) {
        let c = &mut self.cores[core];
        if let Some(section) = c.hit_section
            && let Some(slot) = c.hits[section].slot(pc)
        {
            c.hits[section].counts[slot] += 1;
            return;
        }
        if let Some((section, slot)) = c
            .hits
            .iter()
            .enumerate()
            .find_map(|(i, s)| s.slot(pc).map(|slot| (i, slot)))
        {
            c.hit_section = Some(section);
            c.hits[section].counts[slot] += 1;
        } else {
            *c.sparse_hits.entry(pc).or_default() += 1;
        }
    }
    fn gap(&mut self, core: usize, tick: u64) {
        let Some(next) = self.cores[core].next_free else {
            return;
        };
        if tick <= next {
            return;
        }
        let delta = tick - next;
        let sym = self.sym(core, self.cores[core].last_pc.unwrap_or(0));
        let parent = self.parent(core);
        let leaf = self.leaf(core, parent, sym);
        let idle = self.child(leaf, Label::Idle);
        self.weight(core, idle, delta);
        self.cores[core].idle_ticks += delta;
        self.cores[core].next_free = Some(tick);
    }
    fn rebuild(&mut self, core: usize) {
        let mut parent = self.cores[core].root;
        let frames: Vec<_> = self.cores[core]
            .frames
            .iter()
            .map(|f| (f.call_site, f.kind))
            .collect();
        for (index, (site, kind)) in frames.into_iter().enumerate() {
            let id = self.sym(core, site);
            parent = self.child(parent, Label::Sym(id));
            if let Kind::Exception(exc) = kind {
                parent = self.child(parent, Label::Exception(exc));
            }
            self.cores[core].frames[index].node = parent;
        }
    }
    fn push(&mut self, core: usize, call_site: u32, return_addr: u32, kind: Kind) {
        let id = self.sym(core, call_site);
        let mut node = self.child(self.parent(core), Label::Sym(id));
        if let Kind::Exception(exc) = kind {
            node = self.child(node, Label::Exception(exc));
        }
        self.cores[core].frames.push(Frame {
            call_site,
            return_addr,
            kind,
            entered: false,
            node,
        });
        if matches!(kind, Kind::Exception(_)) {
            self.cores[core].exception_floor = self.cores[core].frames.len();
        }
        if self.cores[core].frames.len() > CAP {
            self.cores[core].frames.remove(0);
            self.cores[core].exception_floor = self.cores[core].exception_floor.saturating_sub(1);
            if !self.cores[core].truncated {
                self.cores[core].root = self.child(self.cores[core].raw_root, Label::Truncated);
            }
            self.cores[core].truncated = true;
            self.rebuild(core);
        }
    }
    fn pop_resumed_calls(&mut self, core: usize, pc: u32) {
        while self.cores[core]
            .frames
            .last()
            .is_some_and(|f| matches!(f.kind, Kind::Call) && f.return_addr == pc)
        {
            self.cores[core].frames.pop();
        }
    }
    /// Attributes final idle time through `end_tick`. Repeated calls at the same tick are harmless.
    pub fn finish(&mut self, end_tick: u64) {
        self.end_tick = end_tick;
        for core in 0..self.cores.len() {
            if self.cores[core].first_tick.is_some() {
                self.gap(core, end_tick);
            }
        }
    }
    /// Exact retired counts merged across cores.
    pub fn instruction_hits(&self) -> Vec<(u32, u64)> {
        let mut hits = std::collections::BTreeMap::new();
        for c in &self.cores {
            for section in &c.hits {
                for (slot, &count) in section.counts.iter().enumerate() {
                    if count != 0 {
                        *hits.entry(section.start + (slot as u32) * 2).or_default() += count;
                    }
                }
            }
            for (&addr, &count) in &c.sparse_hits {
                *hits.entry(addr).or_default() += count;
            }
        }
        hits.into_iter().collect()
    }
    /// Summarizes exact coverage and attributed profile time.
    pub fn summary(&self) -> Summary {
        let hits = self.instruction_hits();
        let covered_lines = crate::lcov::line_counts(self, None).map(|files| {
            files.values().fold((0, 0), |(covered, total), lines| {
                (
                    covered + lines.values().filter(|&&count| count > 0).count(),
                    total + lines.len(),
                )
            })
        });
        Summary {
            retired: hits.iter().map(|&(_, count)| count).sum(),
            covered_instructions: hits.len(),
            covered_lines,
            profile_ticks: self.cores.iter().map(|core| core.total_ticks).sum(),
        }
    }
    pub(crate) fn stack(&self, mut node: usize) -> Vec<Label> {
        let mut labels = Vec::new();
        loop {
            let n = self.nodes[node];
            labels.push(n.label);
            if let Some(parent) = n.parent {
                node = parent;
            } else {
                break;
            }
        }
        labels.reverse();
        labels
    }
    pub(crate) fn label(&self, label: Label) -> String {
        match label {
            Label::Core(c) => format!("core{c}"),
            Label::Truncated => "[truncated]".into(),
            Label::Sym(id) => self.firmware.symbols.name(id).into(),
            Label::Exception(n) => format!("[exception {n}]"),
            Label::Idle => "[idle]".into(),
        }
    }
    /// Function entry counts merged across cores, in symbol-table order.
    pub fn function_entries(&self) -> Vec<u64> {
        (0..self.firmware.symbols.functions.len())
            .map(|id| {
                self.cores
                    .iter()
                    .map(|core| core.entries.get(id).copied().unwrap_or(0))
                    .sum()
            })
            .collect()
    }
    /// Per-core inclusive ticks from weighted stacks, counting each symbol once per stack.
    pub fn inclusive_ticks(&self) -> Vec<Vec<u64>> {
        let mut totals = self
            .cores
            .iter()
            .map(|c| vec![0; c.self_ticks.len()])
            .collect::<Vec<_>>();
        let mut seen = totals
            .iter()
            .map(|row| vec![0; row.len()])
            .collect::<Vec<_>>();
        for (node, &ticks) in self.weights.iter().enumerate() {
            if ticks == 0 {
                continue;
            }
            let stack = self.stack(node);
            let Some(Label::Core(core)) = stack.first() else {
                continue;
            };
            let core = *core as usize;
            for label in stack {
                if let Label::Sym(id) = label
                    && seen[core][id] != node + 1
                {
                    totals[core][id] += ticks;
                    seen[core][id] = node + 1;
                }
            }
        }
        totals
    }
    /// Materializes per-core exact hits, indexed by core number.
    pub fn core_hits(&self, core: u8) -> Option<HashMap<u32, u64>> {
        self.cores
            .get(core as usize)
            .filter(|c| c.first_tick.is_some())
            .map(|c| {
                let mut hits = HashMap::new();
                for section in &c.hits {
                    for (slot, &count) in section.counts.iter().enumerate() {
                        if count != 0 {
                            hits.insert(section.start + (slot as u32) * 2, count);
                        }
                    }
                }
                for (&pc, &count) in &c.sparse_hits {
                    *hits.entry(pc).or_default() += count;
                }
                hits
            })
    }
}

impl ExecObserver for Collector {
    fn retired(&mut self, core: u8, pc: u32, tick: u64, ticks: u32) {
        let c = self.core(core, tick);
        self.gap(c, tick);
        let floor = self.cores[c].exception_floor;
        if let Some(i) = self.cores[c].frames[floor..]
            .iter()
            .rposition(|f| matches!(f.kind, Kind::Call) && f.return_addr == pc)
        {
            let unwound_multiple = floor + i + 1 < self.cores[c].frames.len();
            self.truncate_frames(c, floor + i);
            if unwound_multiple {
                self.pop_resumed_calls(c, pc);
            }
        }
        let id = self.sym(c, pc);
        if let Some(function) = self.cores[c]
            .cached
            .and_then(|(start, _, _, function)| (pc == start).then_some(function).flatten())
        {
            let f = &self.firmware.symbols.functions[function];
            let previous_outside = self.cores[c].last_pc.is_none_or(|previous| {
                previous < f.start || previous >= f.start.saturating_add(f.size)
            });
            let fresh_call = self.cores[c].frames.len() > floor
                && self.cores[c].frames.last_mut().is_some_and(|frame| {
                    if matches!(frame.kind, Kind::Call) {
                        let fresh = !frame.entered;
                        frame.entered = true;
                        fresh
                    } else {
                        false
                    }
                });
            if self.cores[c].entry_boundary || previous_outside || fresh_call {
                self.cores[c].entries[function] += 1;
            }
        }
        self.cores[c].entry_boundary = false;
        let parent = self.parent(c);
        let node = self.leaf(c, parent, id);
        self.weight(c, node, u64::from(ticks));
        self.cores[c].self_ticks[id] += u64::from(ticks);
        self.cores[c].retired[id] += 1;
        self.hit(c, pc);
        if let Some(len) = isa::call_len(self.firmware.isa, &self.firmware.image, pc) {
            self.push(c, pc, pc.saturating_add(len), Kind::Call);
        }
        self.cores[c].last_pc = Some(pc);
        self.cores[c].next_free = Some(tick.saturating_add(u64::from(ticks)));
    }
    fn exception_entry(
        &mut self,
        core: u8,
        exception: u16,
        return_pc: u32,
        handler_pc: u32,
        tick: u64,
    ) {
        let c = self.core(core, tick);
        self.gap(c, tick);
        self.push(c, return_pc, return_pc, Kind::Exception(exception));
        self.cores[c].last_pc = Some(handler_pc);
        self.cores[c].entry_boundary = true;
        self.cores[c].next_free = Some(self.cores[c].next_free.unwrap_or(tick).max(tick));
    }
    fn exception_return(&mut self, core: u8, return_pc: u32, tick: u64) {
        let c = self.core(core, tick);
        self.gap(c, tick);
        if self.cores[c].exception_floor > 0 {
            self.truncate_frames(c, self.cores[c].exception_floor - 1);
        }
        self.pop_resumed_calls(c, return_pc);
        self.cores[c].last_pc = Some(return_pc);
        self.cores[c].next_free = Some(self.cores[c].next_free.unwrap_or(tick).max(tick));
    }
    fn core_reset(&mut self, core: u8, pc: u32, tick: u64) {
        let c = self.core(core, tick);
        self.gap(c, tick);
        self.cores[c].frames.clear();
        self.cores[c].exception_floor = 0;
        self.cores[c].truncated = false;
        self.cores[c].root = self.cores[c].raw_root;
        self.cores[c].last_pc = Some(pc);
        self.cores[c].entry_boundary = true;
        self.cores[c].next_free = Some(self.cores[c].next_free.unwrap_or(tick).max(tick));
    }
    fn board_reset(&mut self, tick: u64) {
        for c in 0..self.cores.len() {
            if self.cores[c].first_tick.is_none() {
                continue;
            }
            self.gap(c, tick);
            self.cores[c].frames.clear();
            self.cores[c].exception_floor = 0;
            self.cores[c].truncated = false;
            self.cores[c].root = self.cores[c].raw_root;
            self.cores[c].entry_boundary = true;
            self.cores[c].next_free = Some(self.cores[c].next_free.unwrap_or(tick).max(tick));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        elf::{CodeImage, Isa},
        lines::{LineRow, LineTable},
        symbols::Symbols,
    };

    fn recursive_firmware() -> FirmwareInfo {
        let mut bytes = vec![0; 0x20];
        bytes[4..8].copy_from_slice(&[0x00, 0xf0, 0x00, 0xf8]);
        FirmwareInfo {
            isa: Isa::Thumb,
            image: CodeImage::from_bytes(0x1000, bytes),
            executable_sections: vec![(0x1000, 0x1020)],
            symbols: Symbols::test_function("recursive", 0x1000, 0x20),
            lines: Some(LineTable {
                rows: vec![LineRow {
                    start: 0x1000,
                    end: 0x1020,
                    file: "recursive.c".into(),
                    line: 1,
                }],
            }),
            lines_error: None,
        }
    }

    #[test]
    fn self_recursive_calls_count_each_function_entry() {
        let mut c = Collector::new(recursive_firmware());
        c.retired(0, 0x1000, 0, 1);
        for depth in 0..3 {
            c.retired(0, 0x1004, depth * 2 + 1, 1);
            c.retired(0, 0x1000, depth * 2 + 2, 1);
        }
        assert_eq!(c.function_entries(), vec![4]);
        assert!(
            crate::lcov::write(&c, None)
                .unwrap()
                .contains("FNDA:4,recursive\n")
        );
    }

    #[test]
    fn loop_to_function_start_does_not_count_another_entry() {
        let mut c = Collector::new(recursive_firmware());
        c.retired(0, 0x1000, 0, 1);
        c.retired(0, 0x1002, 1, 1);
        c.retired(0, 0x1000, 2, 1);
        assert_eq!(c.function_entries(), vec![1]);
    }

    #[test]
    fn interrupt_before_recursive_callee_retains_pending_entry() {
        let mut c = Collector::new(recursive_firmware());
        c.retired(0, 0x1000, 0, 1);
        c.retired(0, 0x1004, 1, 1);
        c.exception_entry(0, 15, 0x1000, 0x2000, 2);
        c.retired(0, 0x2000, 2, 1);
        c.exception_return(0, 0x1000, 3);
        c.retired(0, 0x1000, 3, 1);
        c.retired(0, 0x1000, 4, 1);
        assert_eq!(c.function_entries(), vec![2]);
    }

    #[test]
    fn exception_floor_tracks_cap_and_truncation() {
        let firmware = FirmwareInfo {
            isa: Isa::Avr,
            image: CodeImage::from_bytes(0, vec![]),
            executable_sections: vec![],
            symbols: Symbols::default(),
            lines: None,
            lines_error: None,
        };
        let mut c = Collector::new(firmware);
        let core = c.core(0, 0);
        c.push(core, 0, 2, Kind::Exception(1));
        for _ in 0..CAP {
            c.push(core, 0, 2, Kind::Call);
        }
        assert_eq!(c.cores[core].frames.len(), CAP);
        assert_eq!(c.cores[core].exception_floor, 0);
        c.push(core, 0, 2, Kind::Exception(2));
        assert_eq!(c.cores[core].exception_floor, CAP);
        c.push(core, 0, 2, Kind::Call);
        assert_eq!(c.cores[core].exception_floor, CAP - 1);
        c.exception_return(0, 2, 0);
        assert_eq!(c.cores[core].exception_floor, 0);
        assert!(
            c.cores[core]
                .frames
                .iter()
                .all(|f| matches!(f.kind, Kind::Call))
        );
    }
}
