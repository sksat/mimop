use crate::board_io::{UartLineConfig, UartParity};
use crate::record::input::{Action, At, InputEvent, Level, PinRef};
use crate::record::signal::Value;
use crate::record::time::fs_to_tick_ceil;
use crate::record::uart_line::UartLineDecoder;
use crate::record::vcd::reader::VcdCapture;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Pin(String),
    Uart {
        port: u8,
        baud: u32,
        cfg: UartLineConfig,
    },
}
#[derive(Debug, Clone, Default)]
pub struct StimulusMap {
    pub entries: Vec<(String, Target)>,
}
impl StimulusMap {
    pub fn parse(entries: &[String]) -> Result<Self, String> {
        let mut out = Vec::new();
        for e in entries {
            let (sig, target) = e
                .split_once('=')
                .ok_or("stimulus map needs signal=target")?;
            let target = if let Some(rest) = target.strip_prefix("uart") {
                let (port, rate) = rest.split_once('@').ok_or("UART map needs baud")?;
                let port = port.parse().map_err(|_| "invalid UART port")?;
                let (baud, format) = rate.split_once(':').unwrap_or((rate, "8N1"));
                let baud: u32 = baud.parse().map_err(|_| "invalid UART baud")?;
                if baud == 0 {
                    return Err("zero UART baud".into());
                }
                let f = format.as_bytes();
                if f.len() != 3 {
                    return Err("invalid UART format".into());
                }
                let data_bits = f[0].wrapping_sub(b'0');
                let parity = match f[1] {
                    b'N' => UartParity::None,
                    b'E' => UartParity::Even,
                    b'O' => UartParity::Odd,
                    _ => return Err("invalid UART parity".into()),
                };
                let stop_bits = f[2].wrapping_sub(b'0');
                if !(5..=8).contains(&data_bits) || !(1..=2).contains(&stop_bits) {
                    return Err("invalid UART format".into());
                }
                Target::Uart {
                    port,
                    baud,
                    cfg: UartLineConfig {
                        bit_ticks_num: 0,
                        bit_ticks_den: 1,
                        data_bits,
                        parity,
                        stop_bits,
                    },
                }
            } else {
                Target::Pin(target.into())
            };
            out.push((sig.into(), target))
        }
        Ok(Self { entries: out })
    }
}
#[derive(Debug, Default)]
pub struct StimulusResult {
    pub events: Vec<InputEvent>,
    pub summary: Vec<(String, String)>,
    pub warnings: Vec<String>,
}
pub fn convert(
    c: &VcdCapture,
    map: &[(String, Target)],
    hz: u64,
    resolve_pin: &dyn Fn(&str) -> Option<u8>,
) -> Result<StimulusResult, String> {
    let mut result = StimulusResult::default();
    let mut matched = vec![false; map.len()];
    let mut seen_ids = std::collections::HashSet::new();
    let host_pins = c
        .vars
        .iter()
        .filter_map(|v| match v.canonical_signal() {
            Some(crate::record::signal::SignalKind::In(pin)) => Some(pin),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut auto_pins = std::collections::BTreeMap::<u8, String>::new();
    for (i, var) in c.vars.iter().enumerate() {
        let path = var
            .scope
            .iter()
            .chain(std::iter::once(&var.name))
            .cloned()
            .collect::<Vec<_>>()
            .join(".");
        let mapped = map
            .iter()
            .enumerate()
            .find(|(_, (s, _))| s == &var.name || s == &path)
            .map(|(index, (_, target))| {
                matched[index] = true;
                target.clone()
            });
        if mapped.is_none() && !seen_ids.insert(var.id.as_str()) {
            continue;
        }
        let target = if let Some(m) = mapped.clone() {
            Some(m)
        } else {
            match var.canonical_signal() {
                Some(crate::record::signal::SignalKind::Pad(pin)) if host_pins.contains(&pin) => {
                    None
                }
                Some(crate::record::signal::SignalKind::In(pin)) => {
                    Some(Target::Pin(format!("gpio{pin}")))
                }
                _ => resolve_pin(&var.name).map(|_| Target::Pin(var.name.clone())),
            }
        };
        let Some(target) = target else {
            if matches!(var.canonical_signal(), Some(crate::record::signal::SignalKind::Pad(pin)) if host_pins.contains(&pin))
                && mapped.is_none()
            {
                continue;
            }
            result
                .warnings
                .push(format!("ignored unmatched signal {path}"));
            continue;
        };
        if var.width != 1 {
            result.warnings.push(format!("ignored vector {path}"));
            continue;
        }
        match target {
            Target::Pin(name) => {
                let pin = resolve_pin(&name).ok_or_else(|| format!("unknown pin {name}"))?;
                if mapped.is_none()
                    && let Some(previous) = auto_pins.insert(pin, path.clone())
                {
                    result.warnings.push(format!(
                        "multiple signals auto-map to gpio{pin}: {previous}, {path}"
                    ));
                }
                if mapped_is_auto(map, &var.name, &path)
                    && name.starts_with('D')
                    && name[1..].bytes().all(|b| b.is_ascii_digit())
                {
                    result.warnings.push(format!(
                        "{path}: sigrok D channel interpreted as board pin; use --stimulus-map"
                    ))
                }
                result.summary.push((path.clone(), format!("gpio{pin}")));
                let mut last = None;
                for ch in c.changes.iter().filter(|ch| ch.var == i) {
                    let level = match ch.value {
                        Value::V0 => Level::Low,
                        Value::V1 => Level::High,
                        Value::X | Value::Z => Level::Release,
                    };
                    if last == Some(level) {
                        continue;
                    }
                    last = Some(level);
                    let fs = u128::from(ch.time)
                        .checked_mul(c.timescale_fs)
                        .ok_or("VCD time overflow")?;
                    result.events.push(InputEvent {
                        at: At::Fs(fs),
                        action: Action::Gpio {
                            pin: PinRef::Number(pin),
                            level,
                        },
                    })
                }
            }
            Target::Uart {
                port,
                baud,
                mut cfg,
            } => {
                cfg.bit_ticks_num = hz;
                cfg.bit_ticks_den = u64::from(baud);
                result
                    .summary
                    .push((path.clone(), format!("uart{port}@{baud}")));
                let mut edges = Vec::new();
                let mut edge_times = std::collections::BTreeMap::new();
                for ch in c.changes.iter().filter(|ch| ch.var == i) {
                    let level = match ch.value {
                        Value::V0 => false,
                        Value::V1 => true,
                        _ => continue,
                    };
                    let fs = u128::from(ch.time)
                        .checked_mul(c.timescale_fs)
                        .ok_or("VCD time overflow")?;
                    let tick = fs_to_tick_ceil(fs, hz)?;
                    edge_times.insert(tick, fs);
                    edges.push((tick, level))
                }
                let mut previous_end = None;
                for d in UartLineDecoder::decode(&edges, true, cfg) {
                    if d.framing_error || d.parity_error {
                        result
                            .warnings
                            .push(format!("{path} tick {}: UART frame error", d.start_tick));
                        continue;
                    }
                    if previous_end.is_some_and(|end: u64| d.start_tick <= end.saturating_add(1))
                        && let Some(InputEvent {
                            action: Action::Uart { bytes, .. },
                            ..
                        }) = result.events.last_mut()
                    {
                        bytes.push(d.byte);
                        previous_end = Some(d.end_tick);
                        continue;
                    }
                    result.events.push(InputEvent {
                        // Follows clock changes together with the file's GPIO events.
                        at: edge_times
                            .get(&d.start_tick)
                            .map_or(At::Tick(d.start_tick), |&fs| At::Fs(fs)),
                        action: Action::Uart {
                            port,
                            bytes: vec![d.byte],
                            baud: Some(baud),
                        },
                    });
                    previous_end = Some(d.end_tick);
                }
            }
        }
    }
    let missing = map
        .iter()
        .zip(matched)
        .filter_map(|((name, _), hit)| (!hit).then_some(name.as_str()))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(format!(
            "unmatched stimulus-map signal(s): {}",
            missing.join(", ")
        ));
    }
    result.events.sort_by_key(|e| match e.at {
        At::Tick(n) => n,
        At::Fs(fs) => fs_to_tick_ceil(fs, hz).unwrap_or(u64::MAX),
    });
    Ok(result)
}
fn mapped_is_auto(map: &[(String, Target)], name: &str, path: &str) -> bool {
    !map.iter().any(|(s, _)| s == name || s == path)
}
#[cfg(test)]
mod uart_tests {
    use super::*;
    use crate::record::signal::SignalKind;
    use crate::record::uart_line::UartLineSynth;
    use crate::record::vcd::writer::VcdWriter;
    #[test]
    fn contiguous_uart_frames_replay_as_one_paced_stream() {
        let hz = 125_000_000;
        let baud = 115_200u32;
        let cfg = UartLineConfig {
            bit_ticks_num: hz,
            bit_ticks_den: u64::from(baud),
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        };
        let mut synth = UartLineSynth::default();
        let mut edges = Vec::new();
        for byte in b"hello world" {
            edges.extend(synth.push(1000, *byte, cfg).unwrap());
        }
        let mut out = Vec::new();
        let mut writer =
            VcdWriter::new(&mut out, "pico", hz, &[SignalKind::UartRx(0)], &[]).unwrap();
        writer.begin(&[Value::V1]).unwrap();
        for (tick, level) in edges {
            writer
                .change(tick, 0, if level { Value::V1 } else { Value::V0 })
                .unwrap();
        }
        writer.finish(synth.line_free_at).unwrap();
        let cap = VcdCapture::parse(std::str::from_utf8(&out).unwrap()).unwrap();
        let map = StimulusMap::parse(&["uart0_rx=uart0@115200".into()]).unwrap();
        let result = convert(&cap, &map.entries, hz, &|_| None).unwrap();
        assert_eq!(result.events.len(), 1);
        assert_eq!(result.events[0].at, At::Fs(8_000_000_000));
        assert_eq!(
            result.events[0].action,
            Action::Uart {
                port: 0,
                bytes: b"hello world".to_vec(),
                baud: Some(baud)
            }
        );
    }
    #[test]
    fn explicit_unmatched_map_is_an_error() {
        let cap = VcdCapture::parse("$timescale 1 ns $end $scope module b $end $var wire 1 ! gpio0 $end $upscope $end $enddefinitions $end #0 $dumpvars 0! $end").unwrap();
        let err = convert(
            &cap,
            &[("missing".into(), Target::Pin("GP0".into()))],
            125_000_000,
            &|_| Some(0),
        )
        .unwrap_err();
        assert!(err.contains("missing"));
    }
    #[test]
    fn synthesized_uart_vcd_decodes_as_stimulus() {
        let hz = 1_000_000;
        let baud = 100_000;
        let cfg = UartLineConfig {
            bit_ticks_num: 10,
            bit_ticks_den: 1,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        };
        let mut synth = UartLineSynth::default();
        let edges = synth.push(10, b'A', cfg).unwrap();
        let mut out = Vec::new();
        {
            let mut w =
                VcdWriter::new(&mut out, "test", hz, &[SignalKind::UartRx(0)], &[]).unwrap();
            w.begin(&[Value::V1]).unwrap();
            for (tick, level) in edges {
                w.change(tick, 0, if level { Value::V1 } else { Value::V0 })
                    .unwrap()
            }
            w.finish(120).unwrap()
        }
        let cap = VcdCapture::parse(std::str::from_utf8(&out).unwrap()).unwrap();
        let mapped = StimulusMap::parse(&["uart0_rx=uart0@100000".into()]).unwrap();
        let result = convert(&cap, &mapped.entries, hz, &|_| None).unwrap();
        assert_eq!(result.events.len(), 1);
        assert_eq!(
            result.events[0].action,
            Action::Uart {
                port: 0,
                bytes: vec![b'A'],
                baud: Some(baud)
            }
        );
    }
    #[test]
    fn parity_and_framing_errors_warn_and_drop_bytes() {
        for (body, map) in [
            ("#10 0! #100 1!", "uart0_rx=uart0@100000:8E1"),
            ("#10 0!", "uart0_rx=uart0@100000:8N1"),
        ] {
            let vcd = format!(
                "$timescale 1 us $end $scope module b $end $var wire 1 ! uart0_rx $end $upscope $end $enddefinitions $end #0 $dumpvars 1! $end {body}"
            );
            let capture = VcdCapture::parse(&vcd).unwrap();
            let map = StimulusMap::parse(&[map.into()]).unwrap();
            let result = convert(&capture, &map.entries, 1_000_000, &|_| None).unwrap();
            assert!(result.events.is_empty());
            assert!(
                result
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("UART frame error"))
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sigrok_pin_event() {
        let c=VcdCapture::parse("$timescale 1 us $end $scope module libsigrok $end $var wire 1 ! GPIO3 $end $upscope $end $enddefinitions $end #0 $dumpvars 0! $end #2 1!").unwrap();
        let result = convert(&c, &[], 125_000_000, &|n| {
            crate::board_io::default_pin_by_name(n)
        })
        .unwrap();
        assert_eq!(result.events.len(), 2);
    }
    #[test]
    fn mimop_host_drive_takes_precedence_over_pad() {
        let c=VcdCapture::parse("$timescale 1 ns $end $scope module pico $end $var wire 1 ! gpio0 $end $var wire 1 \" gpio0_in $end $upscope $end $enddefinitions $end #0 $dumpvars 1! z\" $end #8 0! 0\" #16 1! z\"").unwrap();
        let result = convert(&c, &[], 125_000_000, &crate::board_io::default_pin_by_name).unwrap();
        assert_eq!(result.summary.len(), 1);
        assert_eq!(
            result.events.iter().map(|e| &e.action).collect::<Vec<_>>(),
            vec![
                &Action::Gpio {
                    pin: PinRef::Number(0),
                    level: Level::Release
                },
                &Action::Gpio {
                    pin: PinRef::Number(0),
                    level: Level::Low
                },
                &Action::Gpio {
                    pin: PinRef::Number(0),
                    level: Level::Release
                }
            ]
        );
    }
    #[test]
    fn shared_id_alias_is_not_replayed_twice_and_duplicate_auto_pins_warn() {
        let alias = VcdCapture::parse("$timescale 1 ns $end $scope module uno $end $var wire 1 ! gpio5 $end $var wire 1 ! D13 $end $upscope $end $enddefinitions $end #0 $dumpvars 0! $end #1 1!").unwrap();
        let resolve = |name: &str| {
            if name == "D13" || name == "gpio5" {
                Some(5)
            } else {
                None
            }
        };
        let result = convert(&alias, &[], 16_000_000, &resolve).unwrap();
        assert_eq!(result.summary.len(), 1);
        let duplicate = VcdCapture::parse("$timescale 1 ns $end $scope module uno $end $var wire 1 ! gpio5 $end $var wire 1 \" D13 $end $upscope $end $enddefinitions $end #0 $dumpvars 0! 0\" $end").unwrap();
        let result = convert(&duplicate, &[], 16_000_000, &resolve).unwrap();
        assert!(
            result
                .warnings
                .iter()
                .any(|w| w.contains("multiple signals auto-map"))
        );
    }
}
