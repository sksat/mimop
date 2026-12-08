//! lcov geninfo tracefile export. Branch records are outside this collector's scope.

use crate::Collector;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn line_counts(
    collector: &Collector,
    strip_prefix: Option<&str>,
) -> Option<BTreeMap<String, BTreeMap<u32, u64>>> {
    let lines = collector.firmware.lines.as_ref()?;
    let hits: BTreeMap<_, _> = collector.instruction_hits().into_iter().collect();
    let mut files: BTreeMap<String, BTreeMap<u32, u64>> = BTreeMap::new();
    for row in &lines.rows {
        let file = strip_prefix
            .and_then(|prefix| row.file.strip_prefix(prefix))
            .unwrap_or(&row.file)
            .to_owned();
        let count = hits
            .range(row.start..row.end)
            .map(|(_, &count)| count)
            .max()
            .unwrap_or(0);
        let line = files.entry(file).or_default().entry(row.line).or_default();
        *line = (*line).max(count);
    }
    Some(files)
}

/// Writes sorted source and function records. Returns an error without DWARF lines.
pub fn write(collector: &Collector, strip_prefix: Option<&str>) -> Result<String, String> {
    let lines = collector.firmware.lines.as_ref().ok_or_else(|| {
        format!(
            "ELF has no DWARF line table: {}",
            collector
                .firmware
                .lines_error
                .as_deref()
                .unwrap_or("reason unavailable")
        )
    })?;
    let path = |file: &str| {
        strip_prefix
            .and_then(|prefix| file.strip_prefix(prefix))
            .unwrap_or(file)
            .to_owned()
    };
    let files = line_counts(collector, strip_prefix).expect("line table checked above");
    let mut functions: BTreeMap<String, BTreeSet<(u32, String, u32)>> = BTreeMap::new();
    let entries = collector.function_entries();
    let mut entry_by_start = BTreeMap::new();
    for (index, function) in collector.firmware.symbols.functions.iter().enumerate() {
        entry_by_start.insert(function.start, entries[index]);
        if let Some(row) = lines.line_of(function.start) {
            functions.entry(path(&row.file)).or_default().insert((
                row.line,
                function.name.clone(),
                function.start,
            ));
        }
    }
    let mut out = String::from("TN:\n");
    for (file, da) in files {
        out.push_str(&format!("SF:{file}\n"));
        let funcs = functions.remove(&file).unwrap_or_default();
        for (line, name, _) in &funcs {
            out.push_str(&format!("FN:{line},{name}\n"));
        }
        let mut found = 0;
        for (_, name, addr) in &funcs {
            let entries = entry_by_start.get(addr).copied().unwrap_or(0);
            found += usize::from(entries > 0);
            out.push_str(&format!("FNDA:{entries},{name}\n"));
        }
        out.push_str(&format!("FNF:{}\nFNH:{found}\n", funcs.len()));
        for (line, count) in &da {
            out.push_str(&format!("DA:{line},{count}\n"));
        }
        out.push_str(&format!(
            "LF:{}\nLH:{}\nend_of_record\n",
            da.len(),
            da.values().filter(|&&count| count > 0).count()
        ));
    }
    Ok(out)
}
