//! Exact command transcripts and firmware-clock telemetry checks.
use super::{Dictionary, Downlink, Value, wire};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;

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
    expect: Vec<Value>,
    dispatched: u32,
    errors: u32,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Input {
    at: String,
    command: Option<String>,
    args: Vec<Value>,
    opcode: Option<u32>,
    raw: Option<Vec<u8>>,
    garbage: Vec<u8>,
    corrupt_crc: bool,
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
                bytes.extend(&i.garbage);
                bytes.extend(i.frame(d)?);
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
        packets: &[Downlink],
    ) -> Result<(), String> {
        let mut expected = vec![
            json!(["CdhCore.version.FrameworkVersion", versions[0]]),
            json!(["CdhCore.version.ProjectVersion", "v4.3.0"]),
            json!([
                "CdhCore.version.LibraryVersions",
                format!("fprime-zephyr@{}", versions[1])
            ]),
        ];
        for mut row in self.expect.clone() {
            let name = row[0].as_str().ok_or("expected event name")?;
            let event = qualified(name);
            if name.starts_with("OpCode") {
                let cmd = row[1].as_str().ok_or("expected command name")?;
                row[1] = d.opcode(&qualified(cmd))?.into();
            }
            row[0] = event.into();
            expected.push(row);
        }
        let mut actual = vec![];
        let mut last = BTreeMap::new();
        let mut tags = vec![];
        for packet in packets {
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
                        }
                    }
                }
            }
        }
        events(&expected, &actual)?;
        for (name, want) in [
            ("CdhCore.cmdDisp.CommandsDispatched", self.dispatched),
            ("CdhCore.cmdDisp.CommandErrors", self.errors),
            ("CdhCore.cmdDisp.CommandsDropped", 0),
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
        // The initial channel set spans two frames. Later epochs fit in one.
        let telemetry = packets.len() - actual.len();
        if telemetry != self.seconds as usize + 2 {
            return Err(format!("unexpected telemetry packet count {telemetry}"));
        }
        cadence(self.seconds, &tags)
    }
}

fn events(expected: &[Value], actual: &[Value]) -> Result<(), String> {
    if expected != actual {
        return Err(format!("expected events {}", json!(expected)));
    }
    Ok(())
}

fn cadence(seconds: u64, tags: &[u64]) -> Result<(), String> {
    if tags.len() != seconds as usize + 1
        || tags
            .windows(2)
            .any(|w| w[1].abs_diff(w[0] + 1_000_000) > 20_000)
    {
        return Err(format!(
            "expected 1 Hz comQueueDepth for {seconds}s, got {tags:?} us"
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
    fn periodic_tags() {
        assert!(cadence(2, &[0, 999999, 2000000]).is_ok());
        assert!(cadence(2, &[0, 2000000]).is_err());
        assert!(cadence(2, &[0, 500000, 2000000]).is_err());
    }
}
