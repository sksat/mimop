//! Brendan Gregg folded stacks, weighted in virtual ticks.
use crate::Collector;
use std::collections::BTreeMap;

/// Replaces semicolons with colons and whitespace runs with underscores so each label is one folded-stack component.
pub fn sanitize(label: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in label.chars() {
        if ch.is_whitespace() {
            if !space {
                out.push('_');
                space = true;
            }
        } else {
            out.push(if ch == ';' { ':' } else { ch });
            space = false;
        }
    }
    out.trim_matches('_').into()
}

/// Exports the best-effort shadow-stack profile, with virtual-tick weights and lexicographically sorted stacks.
pub fn write(collector: &Collector) -> String {
    let mut lines = BTreeMap::<String, u64>::new();
    for (node, &weight) in collector.weights.iter().enumerate() {
        if weight == 0 {
            continue;
        }
        let stack = collector
            .stack(node)
            .into_iter()
            .map(|x| sanitize(&collector.label(x)))
            .collect::<Vec<_>>()
            .join(";");
        *lines.entry(stack).or_default() += weight;
    }
    let mut out = String::new();
    for (stack, weight) in lines {
        out.push_str(&format!("{stack} {weight}\n"));
    }
    out
}
