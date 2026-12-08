//! Stable function labels and address lookup.
use crate::elf::Isa;
use object::{Object, ObjectSymbol, SymbolKind};

/// Index into a [`Symbols`] table.
pub type SymId = usize;
/// A named function with an exact start and size.
#[derive(Clone, Debug)]
pub struct Function {
    /// Display name.
    pub name: String,
    /// Byte address.
    pub start: u32,
    /// Size in bytes.
    pub size: u32,
}

/// Symbols sorted for deterministic lookup and output.
#[derive(Clone, Debug)]
pub struct Symbols {
    /// Sized functions.
    pub functions: Vec<Function>,
    names: Vec<String>,
    ranges: Vec<(u32, u32, SymId)>,
    fallback: Vec<(u32, u32, SymId)>,
}

impl Default for Symbols {
    fn default() -> Self {
        Self {
            functions: Vec::new(),
            names: vec!["[unknown]".into()],
            ranges: Vec::new(),
            fallback: Vec::new(),
        }
    }
}

impl Symbols {
    #[cfg(test)]
    pub(crate) fn test_function(name: &str, start: u32, size: u32) -> Self {
        Self {
            functions: vec![Function {
                name: name.into(),
                start,
                size,
            }],
            names: vec!["[unknown]".into(), name.into()],
            ranges: vec![(start, start + size, 1)],
            fallback: vec![(start, start + size, 1)],
        }
    }

    /// Construct from ELF symbols in executable sections.
    pub fn from_object(file: &object::File<'_>, isa: Isa, executable: &[(u64, u64)]) -> Self {
        let mut candidates = Vec::new();
        for sym in file.symbols() {
            let Ok(raw) = sym.name() else { continue };
            if raw.is_empty()
                || raw.starts_with(".L")
                || matches!(sym.kind(), SymbolKind::Section | SymbolKind::File)
                // Linker-script absolutes such as AVR `__TEXT_REGION_ORIGIN__`
                // share the code's addresses but do not name code.
                || sym.section_index().is_none()
                || (isa == Isa::Thumb
                    && (raw == "$t"
                        || raw == "$a"
                        || raw == "$d"
                        || raw.starts_with("$t.")
                        || raw.starts_with("$a.")
                        || raw.starts_with("$d.")))
            {
                continue;
            }
            let addr = if isa == Isa::Thumb && sym.kind() == SymbolKind::Text {
                sym.address() & !1
            } else {
                sym.address()
            };
            if !executable
                .iter()
                .any(|(start, len)| addr >= *start && addr < start.saturating_add(*len))
            {
                continue;
            }
            let Ok(start) = u32::try_from(addr) else {
                continue;
            };
            let size = u32::try_from(sym.size()).unwrap_or(u32::MAX);
            let rank = if sym.is_global() && !sym.is_weak() {
                0
            } else if sym.is_weak() {
                1
            } else {
                2
            };
            let name = rustc_demangle::try_demangle(raw)
                .map_or_else(|_| raw.to_owned(), |x| format!("{x:#}"));
            candidates.push((start, rank, name, size, sym.kind() == SymbolKind::Text));
        }
        candidates.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        let mut out = Self::default();
        let mut i = 0;
        while i < candidates.len() {
            let start = candidates[i].0;
            let name = candidates[i].2.clone();
            let mut end_group = i + 1;
            while end_group < candidates.len() && candidates[end_group].0 == start {
                end_group += 1;
            }
            let size = candidates[i..end_group]
                .iter()
                .find(|x| x.4 && x.3 > 0)
                .map(|x| x.3);
            i = end_group;
            let id = out.names.len();
            out.names.push(name.clone());
            if let Some(size) = size {
                out.functions.push(Function { name, start, size });
                out.ranges.push((start, start.saturating_add(size), id));
            }
            let end = executable
                .iter()
                .find(|(s, l)| u64::from(start) >= *s && u64::from(start) < s.saturating_add(*l))
                .map(|(s, l)| u32::try_from(s.saturating_add(*l)).unwrap_or(u32::MAX))
                .unwrap_or(start);
            out.fallback.push((start, end, id));
        }
        out.ranges.sort_by_key(|x| x.0);
        out.fallback.sort_by_key(|x| x.0);
        out.functions.sort_by_key(|x| x.start);
        out
    }
    /// Find the label for a byte address; zero is `[unknown]`.
    pub fn lookup(&self, pc: u32) -> SymId {
        self.lookup_range(pc).2
    }
    /// Find a label together with a range safe to cache for adjacent lookups.
    pub fn lookup_range(&self, pc: u32) -> (u32, u32, SymId) {
        if let Some(i) = self.ranges.partition_point(|x| x.0 <= pc).checked_sub(1) {
            let x = self.ranges[i];
            if pc < x.1 {
                let next = self.ranges.get(i + 1).map_or(x.1, |n| n.0.min(x.1));
                return (x.0, next, x.2);
            }
        }
        if let Some(i) = self.fallback.partition_point(|x| x.0 <= pc).checked_sub(1) {
            let x = self.fallback[i];
            if pc < x.1 {
                let next = self.fallback.get(i + 1).map_or(x.1, |n| n.0.min(x.1));
                return (x.0, next, x.2);
            }
        }
        (pc, pc.saturating_add(1), 0)
    }
    /// Stable display name for an identifier.
    pub fn name(&self, id: SymId) -> &str {
        &self.names[id]
    }
    /// Number of interned symbols, including `[unknown]`.
    pub fn len(&self) -> usize {
        self.names.len()
    }
    /// Whether the table has no ELF labels.
    pub fn is_empty(&self) -> bool {
        self.names.len() == 1
    }
}
