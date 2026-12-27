//! Exact command transcripts and telemetry cadence checks.
use super::{Dictionary, Downlink, Value, wire};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;

// GIT_CEILING_DIRECTORIES hides the enclosing repo from generate_version_info.py.
const FALLBACK_VERSION: &str = "v4.3.0";

#[derive(Deserialize)]
pub struct Manifest {
    pub boards: BTreeMap<String, String>,
    pub case: Vec<Case>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Case {
    pub name: String,
    pub replay: Option<String>,
    pub seconds: u64,
    input: Vec<Input>,
    expect: Vec<Expected>,
    pub mute_pings: bool,
    dropped: u32,
    dispatched: u32,
    errors: u32,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Input {
    repeat: Option<usize>,
    at: String,
    command: Option<String>,
    args: Vec<Value>,
    opcode: Option<u32>,
    raw: Option<Vec<u8>>,
    garbage: Vec<u8>,
    corrupt_crc: bool,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Expected {
    Once(Vec<Value>),
    Many { repeat: usize, event: Vec<Value> },
}

impl Input {
    fn frame(&self, d: &Dictionary) -> Result<Vec<u8>, String> {
        let payload = match (&self.command, self.opcode, &self.raw) {
            (Some(name), None, None) => d.encode_command(name, &self.args)?,
            _ if self.args.is_empty() => {
                let opcode = match (&self.command, self.opcode) {
                    (Some(name), None) => {
                        u32::try_from(d.opcode(name)?).map_err(|_| "opcode overflow")?
                    }
                    (None, Some(n)) => n,
                    _ => return Err("expected one command or opcode".into()),
                };
                let mut bytes = vec![0, 0];
                bytes.extend(opcode.to_be_bytes());
                bytes.extend(self.raw.as_deref().unwrap_or_default());
                bytes
            }
            _ => return Err("raw input with typed arguments".into()),
        };
        let mut bytes = wire::encode(&payload);
        if self.corrupt_crc {
            *bytes.last_mut().unwrap() ^= 1;
        }
        Ok(bytes)
    }
}

fn qualified(name: &str) -> String {
    if name.contains('.') {
        name.into()
    } else {
        format!("CdhCore.cmdDisp.{name}")
    }
}

impl Case {
    pub fn script(&self, d: &Dictionary) -> Result<String, String> {
        let mut script = String::from("version = 1\n");
        let mut inputs = self.input.as_slice();
        while let Some(first) = inputs.first() {
            let n = inputs.iter().take_while(|i| i.at == first.at).count();
            let mut bytes = vec![];
            for i in &inputs[..n] {
                let frame = i.frame(d)?;
                for _ in 0..i.repeat.unwrap_or(1) {
                    bytes.extend(&i.garbage);
                    bytes.extend_from_slice(&frame);
                }
            }
            script += &format!(
                "[[event]]\nt = {:?}\nuart = 0\nbaud = 115200\nbytes = {bytes:?}\n",
                first.at
            );
            inputs = &inputs[n..];
        }
        Ok(script)
    }

    pub fn check(
        &self,
        d: &Dictionary,
        versions: &[String; 2],
        packets: &[(u64, Downlink)],
    ) -> Result<(), String> {
        let mut expected = vec![
            json!(["CdhCore.version.FrameworkVersion", versions[0]]),
            json!(["CdhCore.version.ProjectVersion", FALLBACK_VERSION]),
            json!([
                "CdhCore.version.LibraryVersions",
                format!("fprime-zephyr@{}", versions[1])
            ]),
        ];
        for item in &self.expect {
            let (mut row, count) = match item {
                Expected::Once(row) => (row.clone(), 1),
                Expected::Many { repeat, event } => (event.clone(), *repeat),
            };
            let name = row[0].as_str().ok_or("expected event name")?;
            let event = qualified(name);
            if name.starts_with("OpCode") || name == "CommandDroppedQueueOverflow" {
                let cmd = row[1].as_str().ok_or("expected command name")?;
                row[1] = d.opcode(&qualified(cmd))?.into();
            }
            row[0] = event.into();
            expected.extend(std::iter::repeat_n(Value::Array(row), count));
        }
        let mut actual = vec![];
        let mut last = BTreeMap::new();
        let mut tags = vec![];
        let mut arrivals = vec![];
        for (arrival, packet) in packets {
            match packet {
                Downlink::Event(e) => {
                    let mut row = vec![Value::from(e.name.clone())];
                    row.extend(e.args.clone());
                    actual.push(Value::Array(row));
                }
                Downlink::Telemetry(samples) => {
                    for s in samples {
                        let t =
                            u64::from(s.time.seconds) * 1_000_000 + u64::from(s.time.microseconds);
                        if last
                            .insert(s.name.as_str(), (t, &s.value))
                            .is_some_and(|(prev, _)| prev >= t)
                        {
                            return Err(format!("non-increasing time for {s:?}"));
                        }
                        if s.name == "ComFprime.comQueue.comQueueDepth" {
                            tags.push(t);
                            arrivals.push(*arrival);
                        }
                    }
                }
            }
        }
        events(&expected, &actual)?;
        for (name, want) in [
            ("CdhCore.cmdDisp.CommandsDispatched", self.dispatched),
            ("CdhCore.cmdDisp.CommandErrors", self.errors),
            ("CdhCore.cmdDisp.CommandsDropped", self.dropped),
            ("CdhCore.events.EventsDropped", 0),
            ("Demo.comDriver.RxOverrunCount", 0),
            ("Demo.comDriver.RxBackpressureCount", 0),
            ("Demo.comDriver.RxAllocFailCount", 0),
            ("Demo.comDriver.TxDropCount", 0),
        ] {
            let value = last.get(name).map(|(_, v)| *v);
            if value != Some(&json!(want)) {
                return Err(format!("{name}: expected {want}, got {value:?}"));
            }
        }
        let warnings = last.get("CdhCore.health.PingLateWarnings").map(|(_, v)| *v);
        if warnings != self.mute_pings.then_some(&json!(5)) {
            return Err(format!("unexpected PingLateWarnings: {warnings:?}"));
        }
        // The initial channel set spans two frames. Later epochs fit in one.
        let telemetry = packets.len() - actual.len();
        let epochs = self.seconds as usize + 1;
        if telemetry != epochs + 1 {
            return Err(format!("unexpected telemetry packet count {telemetry}"));
        }
        if tags.len() != epochs {
            return Err(format!(
                "expected {epochs} comQueueDepth epochs, got {tags:?}"
            ));
        }
        cadence("tag", &tags)?;
        if self.mute_pings {
            // The ping warnings leave the UART ahead of that epoch's telemetry.
            return Ok(());
        }
        // Startup telemetry shares the UART with version events and a second frame.
        cadence("arrival", &arrivals[1..])
    }
}

fn events(expected: &[Value], actual: &[Value]) -> Result<(), String> {
    if expected != actual {
        return Err(format!("expected events {}", json!(expected)));
    }
    Ok(())
}

fn cadence(clock: &str, times: &[u64]) -> Result<(), String> {
    if times
        .iter()
        .enumerate()
        .any(|(n, t)| t.abs_diff(times[0] + n as u64 * 1_000_000) > 20_000)
    {
        return Err(format!(
            "expected 1 Hz comQueueDepth {clock}, got {times:?} us"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn contiguous_frames_and_bad_crc() {
        let case: Case = toml::from_str(
            r#"
            input = [
                { at = "10ms", opcode = 1, raw = [2], garbage = [99] },
                { at = "10ms", opcode = 3, corrupt_crc = true },
            ]
        "#,
        )
        .unwrap();
        let dictionary = Dictionary::parse(
            r#"{"commands":[],"events":[],"telemetryChannels":[],"typeDefinitions":[]}"#,
        )
        .unwrap();
        let script: Value = toml::from_str(&case.script(&dictionary).unwrap()).unwrap();
        assert_eq!(script["event"].as_array().unwrap().len(), 1);
        let bytes: Vec<u8> = serde_json::from_value(script["event"][0]["bytes"].clone()).unwrap();
        assert_eq!(bytes[0], 99);
        let frame = wire::encode(&[0, 0, 0, 0, 0, 1, 2]);
        assert_eq!(bytes[1..=frame.len()], frame);
        assert!(
            wire::decode(&bytes[1 + frame.len()..])
                .unwrap_err()
                .contains("CRC")
        );
    }

    #[test]
    fn exact_responses() {
        let expected = vec![json!(["InvalidCommand", 7]), json!(["NoOpReceived"])];
        assert!(events(&expected, &expected).is_ok());
        assert!(events(&expected, &expected[..1]).is_err());
        let mut actual = expected.clone();
        actual.reverse();
        assert!(events(&expected, &actual).is_err());
        actual.reverse();
        actual.push(expected[0].clone());
        assert!(events(&expected, &actual).is_err());
        actual.remove(2);
        actual[0][1] = json!(8);
        assert!(events(&expected, &actual).is_err());
    }

    #[test]
    fn telemetry() {
        use super::super::{Event, Sample, Time};

        let dictionary = Dictionary::parse(
            r#"{"commands":[],"events":[],"telemetryChannels":[],"typeDefinitions":[]}"#,
        )
        .unwrap();
        let case = Case {
            seconds: 3,
            ..Default::default()
        };
        let time = |us: u32| Time {
            base: 0,
            context: 0,
            seconds: us / 1_000_000,
            microseconds: us % 1_000_000,
        };
        let sample = |name: &str, us| Sample {
            name: name.into(),
            time: time(us),
            value: json!(0),
        };
        let baseline = || {
            let mut packets = vec![];
            for (name, value) in [
                ("FrameworkVersion", "fw"),
                ("ProjectVersion", FALLBACK_VERSION),
                ("LibraryVersions", "fprime-zephyr@lib"),
            ] {
                packets.push((
                    0,
                    Downlink::Event(Event {
                        name: format!("CdhCore.version.{name}"),
                        severity: String::new(),
                        time: time(0),
                        args: vec![json!(value)],
                    }),
                ));
            }
            let counters = [
                "CdhCore.cmdDisp.CommandsDispatched",
                "CdhCore.cmdDisp.CommandErrors",
                "CdhCore.cmdDisp.CommandsDropped",
                "CdhCore.events.EventsDropped",
                "Demo.comDriver.RxOverrunCount",
                "Demo.comDriver.RxBackpressureCount",
                "Demo.comDriver.RxAllocFailCount",
                "Demo.comDriver.TxDropCount",
            ]
            .map(|name| sample(name, 0));
            packets.push((0, Downlink::Telemetry(counters.into())));
            for us in [0, 1_000_000, 2_000_000, 3_000_000] {
                packets.push((
                    u64::from(us),
                    Downlink::Telemetry(vec![sample("ComFprime.comQueue.comQueueDepth", us)]),
                ));
            }
            packets
        };
        let check = |packets: &[(u64, Downlink)]| {
            case.check(&dictionary, &["fw".into(), "lib".into()], packets)
        };
        check(&baseline()).unwrap();
        let reject = |reason: &str, change: fn(&mut Vec<(u64, Downlink)>)| {
            let mut packets = baseline();
            change(&mut packets);
            let err = check(&packets).unwrap_err();
            assert!(err.contains(reason), "{err}");
        };
        fn samples(packet: &mut (u64, Downlink)) -> &mut Vec<Sample> {
            let Downlink::Telemetry(samples) = &mut packet.1 else {
                panic!()
            };
            samples
        }
        reject("non-increasing time", |p| {
            samples(&mut p[5])[0].time.seconds = 0
        });
        reject("CommandsDispatched: expected 0, got Some", |p| {
            samples(&mut p[3])[0].value = json!(1)
        });
        reject("TxDropCount: expected 0, got None", |p| {
            samples(&mut p[3]).pop();
        });
        reject("telemetry packet count", |p| {
            p.push((3_000_000, Downlink::Telemetry(vec![])))
        });
        reject("1 Hz comQueueDepth tag", |p| {
            samples(&mut p[6])[0].time.microseconds = 20_001
        });
        reject("1 Hz comQueueDepth arrival", |p| p[6].0 += 20_001);
        reject("1 Hz comQueueDepth tag", |p| {
            samples(&mut p[5])[0].time.microseconds = 11_000;
            samples(&mut p[6])[0].time.microseconds = 22_000;
        });
        reject("1 Hz comQueueDepth arrival", |p| {
            p[6].0 += 11_000;
            p[7].0 += 22_000;
        });
    }
}
