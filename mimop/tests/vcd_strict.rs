use mimop::record::signal::{SignalKind, Value};
use mimop::record::vcd::writer::VcdWriter;
use std::collections::HashSet;

fn validate(text: &str) {
    let mut tokens = text.split_whitespace().peekable();
    let mut ids = HashSet::new();
    let mut dumped = HashSet::new();
    let mut in_dumpvars = false;
    let mut definitions_ended = false;
    let mut timescale = false;
    let mut last_stamp = None;
    while let Some(token) = tokens.next() {
        match token {
            "$version" | "$date" | "$comment" => {
                assert!(
                    tokens.by_ref().any(|part| part == "$end"),
                    "{token} lacks $end"
                );
            }
            "$timescale" => {
                let scale = tokens.next().unwrap();
                let split = scale.find(|ch: char| !ch.is_ascii_digit()).unwrap();
                assert!(["1", "10", "100"].contains(&&scale[..split]));
                assert!(["s", "ms", "us", "ns", "ps", "fs"].contains(&&scale[split..]));
                assert_eq!(tokens.next(), Some("$end"));
                timescale = true;
            }
            "$scope" => {
                assert_eq!(tokens.next(), Some("module"));
                assert!(!tokens.next().unwrap().is_empty());
                assert_eq!(tokens.next(), Some("$end"));
            }
            "$upscope" => assert_eq!(tokens.next(), Some("$end")),
            "$var" => {
                assert_eq!(tokens.next(), Some("wire"));
                assert_eq!(tokens.next(), Some("1"));
                let id = tokens.next().unwrap();
                assert!(id.bytes().all(|b| (33..=126).contains(&b)));
                assert!(ids.insert(id.to_owned()), "duplicate identifier {id}");
                assert!(!tokens.next().unwrap().is_empty());
                assert_eq!(tokens.next(), Some("$end"));
            }
            "$enddefinitions" => {
                assert_eq!(tokens.next(), Some("$end"));
                assert!(timescale && !ids.is_empty());
                definitions_ended = true;
            }
            "$dumpvars" => {
                assert!(definitions_ended);
                assert!(!in_dumpvars);
                in_dumpvars = true;
            }
            "$end" => {
                assert!(in_dumpvars);
                assert_eq!(dumped, ids);
                in_dumpvars = false;
            }
            _ if token.starts_with('#') => {
                let stamp = token[1..].parse::<u64>().unwrap();
                assert!(last_stamp.is_none_or(|old| stamp > old));
                last_stamp = Some(stamp);
            }
            _ => {
                assert!(definitions_ended);
                assert!(matches!(
                    token.as_bytes().first(),
                    Some(b'0' | b'1' | b'x' | b'z')
                ));
                let id = &token[1..];
                assert!(ids.contains(id), "unknown id {id}");
                if in_dumpvars {
                    assert!(dumped.insert(id.to_owned()));
                }
            }
        }
    }
    assert!(definitions_ended && !in_dumpvars && dumped == ids);
}

#[test]
fn writer_is_strict_vcd_for_board_selections() {
    for (board, hz, signals) in [
        (
            "pico",
            125_000_000,
            vec![SignalKind::Pad(0), SignalKind::In(0), SignalKind::UartRx(0)],
        ),
        (
            "pico2",
            150_000_000,
            vec![
                SignalKind::Pad(25),
                SignalKind::Out(25),
                SignalKind::UartTx(1),
            ],
        ),
        (
            "arduino_uno",
            16_000_000,
            vec![SignalKind::Pad(5), SignalKind::Oe(5), SignalKind::UartTx(0)],
        ),
    ] {
        let mut output = Vec::new();
        let mut writer = VcdWriter::new(&mut output, board, hz, &signals, &[]).unwrap();
        writer.begin(&vec![Value::V0; signals.len()]).unwrap();
        writer.change(1, 0, Value::V1).unwrap();
        writer.change(2, 1, Value::Z).unwrap();
        writer.finish(3).unwrap();
        validate(std::str::from_utf8(&output).unwrap());
    }
}
