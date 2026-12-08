//! Deterministic per-core flat profile table.
use crate::Collector;
use std::fmt::Write;

/// Formats the N functions with the most exclusive virtual ticks per core.
pub fn top(collector: &Collector, limit: usize) -> String {
    let inclusive = collector.inclusive_ticks();
    let mut out = String::new();
    for (number, core) in collector.cores.iter().enumerate() {
        if core.first_tick.is_none() {
            continue;
        }
        let _ = writeln!(out, "core{number} (total {} ticks)", core.total_ticks);
        out.push_str("rank  self ticks  self %  inclusive ticks  inclusive %  retired  name\n");
        let mut functions = core
            .self_ticks
            .iter()
            .enumerate()
            .filter(|&(id, _)| core.retired[id] > 0)
            .collect::<Vec<_>>();
        functions.sort_by(|&(left, &left_ticks), &(right, &right_ticks)| {
            right_ticks
                .cmp(&left_ticks)
                .then_with(|| {
                    collector
                        .firmware
                        .symbols
                        .name(left)
                        .cmp(collector.firmware.symbols.name(right))
                })
                .then(left.cmp(&right))
        });
        for (rank, (id, &self_ticks)) in functions.into_iter().take(limit).enumerate() {
            let percent = |ticks: u64| {
                if core.total_ticks == 0 {
                    0.0
                } else {
                    ticks as f64 * 100.0 / core.total_ticks as f64
                }
            };
            let _ = writeln!(
                out,
                "{:>4}  {:>10}  {:>6.2}%  {:>15}  {:>11.2}%  {:>7}  {}",
                rank + 1,
                self_ticks,
                percent(self_ticks),
                inclusive[number][id],
                percent(inclusive[number][id]),
                core.retired[id],
                collector.firmware.symbols.name(id)
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CodeImage, FirmwareInfo, Isa, Symbols};
    use essiun_core::exec_observe::ExecObserver;

    #[test]
    fn formats_exact_top_table() {
        let firmware = FirmwareInfo {
            isa: Isa::Avr,
            image: CodeImage::from_bytes(0, vec![0; 4]),
            executable_sections: vec![(0, 4)],
            symbols: Symbols::default(),
            lines: None,
            lines_error: None,
        };
        let mut collector = Collector::new(firmware);
        collector.retired(0, 0, 0, 3);
        collector.retired(0, 2, 3, 1);
        collector.finish(5);
        assert_eq!(
            top(&collector, 1),
            "core0 (total 5 ticks)\nrank  self ticks  self %  inclusive ticks  inclusive %  retired  name\n   1           4   80.00%                5       100.00%        2  [unknown]\n"
        );
    }
}
