//! Deterministic JSON coverage and best-effort profile exports.
use crate::Collector;
use serde::Serialize;

#[derive(Serialize)]
struct Instruction {
    addr: u32,
    count: u64,
}

#[derive(Serialize)]
struct Function {
    name: String,
    start: u32,
    size: u32,
    entries: u64,
    retired: u64,
}

#[derive(Serialize)]
struct Coverage<'a> {
    schema_version: u8,
    isa: &'a str,
    instructions: Vec<Instruction>,
    functions: Vec<Function>,
}

#[derive(Serialize)]
struct FlatFunction {
    name: String,
    self_ticks: u64,
    inclusive_ticks: u64,
    retired: u64,
}

#[derive(Serialize)]
struct Core {
    core: u8,
    first_tick: u64,
    total_ticks: u64,
    idle_ticks: u64,
    functions: Vec<FlatFunction>,
}

#[derive(Serialize)]
struct Profile {
    schema_version: u8,
    best_effort: bool,
    unit: &'static str,
    end_tick: u64,
    cores: Vec<Core>,
}

/// Exact instruction coverage, usable without DWARF.
pub fn coverage(collector: &Collector) -> String {
    let hits = collector.instruction_hits();
    let instructions = hits
        .iter()
        .map(|&(addr, count)| Instruction { addr, count })
        .collect();
    let mut prefix = Vec::with_capacity(hits.len() + 1);
    prefix.push(0u64);
    for &(_, count) in &hits {
        prefix.push(prefix.last().copied().unwrap() + count);
    }
    let mut functions = Vec::new();
    let entries = collector.function_entries();
    for (index, f) in collector.firmware.symbols.functions.iter().enumerate() {
        let first = hits.partition_point(|&(addr, _)| addr < f.start);
        let end = hits.partition_point(|&(addr, _)| addr < f.start.saturating_add(f.size));
        let retired = prefix[end] - prefix[first];
        functions.push(Function {
            name: f.name.clone(),
            start: f.start,
            size: f.size,
            entries: entries[index],
            retired,
        });
    }
    functions.sort_by(|a, b| (&a.name, a.start).cmp(&(&b.name, b.start)));
    serde_json::to_string(&Coverage {
        schema_version: 1,
        isa: collector.firmware.isa.as_str(),
        instructions,
        functions,
    })
    .expect("serializing plain structs")
}

/// Per-core best-effort flat profile. Time is based solely on virtual ticks and the shadow stack.
pub fn profile(collector: &Collector) -> String {
    let mut cores = Vec::new();
    let inclusive = collector.inclusive_ticks();
    for (number, c) in collector.cores.iter().enumerate() {
        let Some(first_tick) = c.first_tick else {
            continue;
        };
        let mut functions = c
            .self_ticks
            .iter()
            .enumerate()
            .filter(|&(id, _)| c.retired[id] > 0)
            .map(|(id, &self_ticks)| FlatFunction {
                name: collector.firmware.symbols.name(id).into(),
                self_ticks,
                inclusive_ticks: inclusive[number][id],
                retired: c.retired[id],
            })
            .collect::<Vec<_>>();
        functions.sort_by(|a, b| b.self_ticks.cmp(&a.self_ticks).then(a.name.cmp(&b.name)));
        cores.push(Core {
            core: number as u8,
            first_tick,
            total_ticks: c.total_ticks,
            idle_ticks: c.idle_ticks,
            functions,
        });
    }
    serde_json::to_string(&Profile {
        schema_version: 1,
        best_effort: true,
        unit: "tick",
        end_tick: collector.end_tick,
        cores,
    })
    .expect("serializing plain structs")
}
