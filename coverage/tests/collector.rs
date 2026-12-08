use essiun_core::exec_observe::ExecObserver;
use essiun_coverage::{CodeImage, Collector, FirmwareInfo, Isa, Symbols, folded, json, report};
use proptest::prelude::*;

fn firmware(isa: Isa, words: &[u16]) -> FirmwareInfo {
    FirmwareInfo {
        isa,
        image: CodeImage::from_bytes(0, words.iter().flat_map(|w| w.to_le_bytes()).collect()),
        executable_sections: vec![(0, (words.len() * 2) as u32)],
        symbols: Symbols::default(),
        lines: None,
        lines_error: Some("synthetic firmware has no line table".into()),
    }
}

#[test]
fn call_return_and_idle() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0xd000, 0, 0]));
    c.retired(0, 0, 0, 2);
    c.retired(0, 4, 4, 1);
    c.retired(0, 2, 7, 1);
    c.finish(10);
    assert_eq!(c.instruction_hits(), vec![(0, 1), (2, 1), (4, 1)]);
    assert_eq!(
        folded::write(&c),
        "core0;[unknown] 3\ncore0;[unknown];[idle] 2\ncore0;[unknown];[unknown] 1\ncore0;[unknown];[unknown];[idle] 4\n"
    );
    assert!(json::coverage(&c).contains("\"addr\":4"));
}

#[test]
fn reset_and_exception_tail_chain() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0, 0]));
    c.retired(0, 0, 0, 1);
    c.exception_entry(0, 5, 2, 0, 2);
    c.exception_return(0, 2, 3);
    c.exception_entry(0, 6, 2, 0, 3);
    c.retired(0, 0, 4, 1);
    c.retired(0, 2, 6, 1);
    c.core_reset(0, 0, 8);
    c.finish(10);
    let out = folded::write(&c);
    assert!(out.contains("[exception_6]"));
    assert!(!out.contains("[exception_5];[unknown];[exception_6]"));
    assert_eq!(c.instruction_hits(), vec![(0, 2), (2, 1)]);
}

#[test]
fn shared_return_address_does_not_pop_exception() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0, 0, 0]));
    c.retired(0, 0, 0, 1);
    c.exception_entry(0, 5, 2, 4, 1);
    c.retired(0, 2, 1, 1);
    c.exception_return(0, 2, 2);
    c.retired(0, 2, 2, 1);
    c.finish(3);
    let out = folded::write(&c);
    assert!(
        out.lines()
            .any(|line| line.contains("[exception_5]") && line.ends_with(" 1"))
    );
    assert_eq!(
        out.lines()
            .filter(|line| line.contains("[exception_5]"))
            .count(),
        1
    );
}

#[test]
fn exception_return_unwinds_call_at_same_return_address() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0xd000, 0, 0, 0]));
    c.retired(0, 0, 0, 1);
    c.retired(0, 6, 1, 1);
    c.exception_entry(0, 5, 2, 4, 2);
    c.retired(0, 4, 2, 1);
    c.exception_return(0, 2, 3);
    c.retired(0, 2, 3, 1);
    c.retired(0, 4, 4, 1);
    c.finish(5);
    assert_eq!(
        folded::write(&c),
        "core0;[unknown] 3\ncore0;[unknown];[unknown] 1\ncore0;[unknown];[unknown];[exception_5];[unknown] 1\n"
    );
}

#[test]
fn boundary_rewind_never_counts_phantom_idle() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0]));
    c.retired(0, 0, 0, 3);
    c.exception_entry(0, 1, 2, 4, 1);
    c.exception_return(0, 2, 1);
    c.core_reset(0, 0, 1);
    c.board_reset(1);
    c.finish(4);
    assert_eq!(c.summary().profile_ticks, 4);
}

#[test]
fn dense_and_sparse_hits_merge_in_address_order() {
    let mut fw = firmware(Isa::Thumb, &[0, 0, 0, 0]);
    fw.executable_sections = vec![(0, 4), (6, 8)];
    let mut c = Collector::new(fw);
    for (core, pc, tick) in [
        (0, 0, 0),
        (0, 6, 1),
        (0, 4, 2),
        (0, 0x100, 3),
        (1, 0, 0),
        (1, 5, 1),
        (1, 0x100, 2),
    ] {
        c.retired(core, pc, tick, 1);
    }
    assert_eq!(
        c.instruction_hits(),
        vec![(0, 2), (4, 1), (5, 1), (6, 1), (0x100, 2)]
    );
    assert_eq!(c.core_hits(0).unwrap().get(&0x100), Some(&1));
}

fn run_weight_stream(events: Vec<(u8, u32, u8)>) -> ([u64; 3], [Option<u64>; 3], u64) {
    let mut c = Collector::new(firmware(Isa::Avr, &[]));
    let mut ticks = [0u64; 3];
    let mut first = [None; 3];
    for (core, duration, kind) in events {
        let i = core as usize;
        let tick = ticks[i] + u64::from(duration % 3);
        first[i].get_or_insert(tick);
        match kind {
            0 => c.core_reset(core, 0, tick),
            1 => c.exception_entry(core, 1, 2, 0, tick),
            2 => c.retired(core, 0, tick, duration),
            _ => c.exception_return(core, 2, tick),
        }
        ticks[i] = tick + if kind == 2 { u64::from(duration) } else { 0 };
    }
    let end = *ticks.iter().max().unwrap() + 3;
    c.finish(end);
    let mut sums = [0u64; 3];
    for line in folded::write(&c).lines() {
        let (stack, weight) = line.rsplit_once(' ').unwrap();
        let core = stack.as_bytes()[4] - b'0';
        sums[core as usize] += weight.parse::<u64>().unwrap();
    }
    (sums, first, end)
}

proptest! {
    #[test]
    fn folded_weight_sum(events in prop::collection::vec((0u8..3, 1u32..5, 0u8..4), 1..100)) {
        let (sums, first, end) = run_weight_stream(events);
        for i in 0..3 {
            if let Some(start) = first[i] {
                prop_assert_eq!(sums[i], end - start);
            }
        }
    }
}
#[test]
fn stack_cap_marks_truncation() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0xd000, 0]));
    for tick in 0..260 {
        c.retired(0, 0, tick, 1);
    }
    c.finish(261);
    assert!(
        folded::write(&c)
            .lines()
            .any(|line| line.starts_with("core0;[truncated];"))
    );
}

#[test]
fn nested_return_unwinds_all_frames() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0xd000, 0, 0xd000, 0, 0]));
    c.retired(0, 0, 0, 1);
    c.retired(0, 4, 1, 1);
    c.retired(0, 8, 2, 1);
    c.retired(0, 2, 3, 1);
    c.finish(4);
    assert!(folded::write(&c).contains("core0;[unknown] 2"));
}

#[test]
fn recursive_calls_pop_one_frame_per_return() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0xd000, 0]));
    c.retired(0, 0, 0, 1);
    c.retired(0, 0, 1, 1);
    c.retired(0, 2, 2, 1);
    c.retired(0, 2, 3, 1);
    c.finish(4);
    assert_eq!(
        folded::write(&c),
        "core0;[unknown] 2\ncore0;[unknown];[unknown] 2\n"
    );
    let value: serde_json::Value = serde_json::from_str(&json::profile(&c)).unwrap();
    assert_eq!(
        value["cores"][0]["functions"],
        serde_json::json!([
            {"name":"[unknown]","self_ticks":4,"inclusive_ticks":4,"retired":4}
        ])
    );
}

#[test]
fn recursive_stack_counts_inclusive_ticks_once_and_keeps_exception_time() {
    let mut c = Collector::new(firmware(Isa::Avr, &[0xd000, 0, 0]));
    c.retired(0, 0, 0, 2);
    c.retired(0, 0, 2, 3);
    c.exception_entry(0, 5, 2, 4, 5);
    c.retired(0, 4, 5, 4);
    c.exception_return(0, 2, 9);
    c.retired(0, 2, 9, 1);
    c.finish(10);
    let value: serde_json::Value = serde_json::from_str(&json::profile(&c)).unwrap();
    assert_eq!(
        value["cores"][0]["functions"],
        serde_json::json!([
            {"name":"[unknown]","self_ticks":10,"inclusive_ticks":10,"retired":4}
        ])
    );
    assert_eq!(
        report::top(&c, 1),
        "core0 (total 10 ticks)\nrank  self ticks  self %  inclusive ticks  inclusive %  retired  name\n   1          10  100.00%               10       100.00%        4  [unknown]\n"
    );
}

fn lined_firmware() -> FirmwareInfo {
    use essiun_coverage::lines::{LineRow, LineTable};

    let mut firmware = firmware(Isa::Avr, &vec![0; 1_000]);
    firmware.lines = Some(LineTable {
        rows: (0..1_000)
            .map(|index| LineRow {
                start: index * 2,
                end: index * 2 + 2,
                file: "synthetic.c".into(),
                line: index + 1,
            })
            .collect(),
    });
    firmware.lines_error = None;
    firmware
}

#[test]
fn summary_uses_lcov_line_aggregation() {
    use essiun_coverage::lines::{LineRow, LineTable};
    use essiun_coverage::{Summary, lcov};

    let mut firmware = firmware(Isa::Avr, &[0, 0, 0, 0]);
    firmware.lines = Some(LineTable {
        rows: vec![
            LineRow {
                start: 0,
                end: 2,
                file: "a.c".into(),
                line: 1,
            },
            LineRow {
                start: 2,
                end: 4,
                file: "a.c".into(),
                line: 1,
            },
            LineRow {
                start: 4,
                end: 6,
                file: "a.c".into(),
                line: 2,
            },
            LineRow {
                start: 6,
                end: 8,
                file: "b.c".into(),
                line: 1,
            },
        ],
    });
    let mut collector = Collector::new(firmware);
    collector.retired(0, 2, 0, 2);
    collector.retired(0, 2, 2, 3);
    collector.retired(1, 6, 0, 1);
    collector.finish(6);
    assert_eq!(
        collector.summary(),
        Summary {
            retired: 3,
            covered_instructions: 2,
            covered_lines: Some((2, 3)),
            profile_ticks: 12,
        }
    );
    let trace = lcov::write(&collector, None).unwrap();
    assert!(trace.contains("DA:1,2\nDA:2,0\nLF:2\nLH:1"), "{trace}");
}

#[test]
fn identical_streams_have_identical_exports() {
    use essiun_coverage::lcov;

    let mut first = Collector::new(lined_firmware());
    let mut second = Collector::new(lined_firmware());
    for collector in [&mut first, &mut second] {
        for index in 0..2_000u32 {
            let core = (index % 2) as u8;
            collector.retired(core, (index * 37 % 1_000) * 2, u64::from(index) * 2, 1);
        }
        collector.finish(4_002);
    }
    let exports = |collector: &Collector| {
        (
            lcov::write(collector, Some("synthetic")).unwrap(),
            json::coverage(collector),
            json::profile(collector),
            folded::write(collector),
        )
    };
    assert_eq!(exports(&first), exports(&second));
}

#[test]
fn large_stream_scales() {
    use essiun_coverage::lcov;
    use std::time::{Duration, Instant};

    let start = Instant::now();
    let mut collector = Collector::new(lined_firmware());
    for index in 0..100_000u32 {
        collector.retired(0, (index % 1_000) * 2, u64::from(index), 1);
    }
    collector.finish(100_000);
    assert_eq!(collector.instruction_hits().len(), 1_000);
    assert_eq!(
        lcov::write(&collector, None)
            .unwrap()
            .matches("DA:")
            .count(),
        1_000
    );
    assert!(json::coverage(&collector).contains("\"count\":100"));
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "scaling smoke test took {:?}",
        start.elapsed()
    );
}

#[test]
fn board_reset_drops_every_core_stack_and_keeps_tick_totals() {
    // RCALL at 0 pushes a frame; a board reset must not leave it behind.
    let mut c = Collector::new(firmware(Isa::Avr, &[0xd000, 0, 0]));
    c.retired(0, 0, 0, 1);
    c.retired(0, 4, 1, 1);
    c.board_reset(2);
    c.retired(0, 4, 3, 1);
    c.finish(5);
    let out = folded::write(&c);
    assert!(!out.contains("[unknown];[unknown];[idle]"), "{out}");
    let total: u64 = out
        .lines()
        .map(|l| l.rsplit(' ').next().unwrap().parse::<u64>().unwrap())
        .sum();
    assert_eq!(total, 5);
}
