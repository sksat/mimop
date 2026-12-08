//! Exact instruction hits and a best-effort shadow-stack time profile.
use crate::{elf::FirmwareInfo, isa, symbols::SymId};
use essiun_core::exec_observe::ExecObserver;
use std::collections::HashMap;

const CAP: usize = 256;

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
    node: usize,
}

#[derive(Default)]
pub(crate) struct Core {
    pub(crate) first_tick: Option<u64>,
    pub(crate) next_free: Option<u64>,
    last_pc: Option<u32>,
    frames: Vec<Frame>,
    truncated: bool,
    root: usize,
    raw_root: usize,
    pub(crate) hits: HashMap<u32, u64>,
    pub(crate) self_ticks: Vec<u64>,
    pub(crate) retired: Vec<u64>,
    pub(crate) idle_ticks: u64,
    pub(crate) total_ticks: u64,
    cached: Option<(u32, u32, SymId)>,
    leaf: Option<(usize, SymId, usize)>,
}

/// Collects execution observations. Call [`finish`](Self::finish) once at the virtual end tick before exporting.
pub struct Collector {
    /// Parsed firmware metadata.
    pub firmware: FirmwareInfo,
    pub(crate) cores: Vec<Core>,
    nodes: Vec<Node>,
    edges: HashMap<(usize, Label), usize>,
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
            edges: HashMap::new(),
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
            self.cores[index].root = root;
            self.cores[index].raw_root = root;
            self.cores[index].first_tick = Some(tick);
        }
        index
    }
    fn sym(&mut self, core: usize, pc: u32) -> SymId {
        if let Some((start, end, id)) = self.cores[core].cached
            && pc >= start
            && pc < end
        {
            return id;
        }
        let (start, end, id) = self.firmware.symbols.lookup_range(pc);
        self.cores[core].cached = Some((start, end, id));
        id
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
            node,
        });
        if self.cores[core].frames.len() > CAP {
            self.cores[core].frames.remove(0);
            if !self.cores[core].truncated {
                self.cores[core].root = self.child(self.cores[core].raw_root, Label::Truncated);
            }
            self.cores[core].truncated = true;
            self.rebuild(core);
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
            for (&addr, &count) in &c.hits {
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
    /// Per-core exact hits, indexed by core number.
    pub fn core_hits(&self, core: u8) -> Option<&HashMap<u32, u64>> {
        self.cores
            .get(core as usize)
            .filter(|c| c.first_tick.is_some())
            .map(|c| &c.hits)
    }
}

impl ExecObserver for Collector {
    fn retired(&mut self, core: u8, pc: u32, tick: u64, ticks: u32) {
        let c = self.core(core, tick);
        self.gap(c, tick);
        if let Some(i) = self.cores[c]
            .frames
            .iter()
            .rposition(|f| f.return_addr == pc)
        {
            self.cores[c].frames.truncate(i);
        }
        let id = self.sym(c, pc);
        let parent = self.parent(c);
        let node = self.leaf(c, parent, id);
        self.weight(c, node, u64::from(ticks));
        self.cores[c].self_ticks[id] += u64::from(ticks);
        self.cores[c].retired[id] += 1;
        *self.cores[c].hits.entry(pc).or_default() += 1;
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
        if self.cores[c]
            .frames
            .last()
            .is_some_and(|f| matches!(f.kind, Kind::Exception(_)) && f.return_addr == return_pc)
        {
            self.cores[c].frames.pop();
        }
        self.push(c, return_pc, return_pc, Kind::Exception(exception));
        self.cores[c].last_pc = Some(handler_pc);
        self.cores[c].next_free = Some(tick);
    }
    fn core_reset(&mut self, core: u8, pc: u32, tick: u64) {
        let c = self.core(core, tick);
        self.gap(c, tick);
        self.cores[c].frames.clear();
        self.cores[c].truncated = false;
        self.cores[c].root = self.cores[c].raw_root;
        self.cores[c].last_pc = Some(pc);
        self.cores[c].next_free = Some(tick);
    }
}
