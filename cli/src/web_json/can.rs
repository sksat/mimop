//! One deterministic cable per session. Board images are supplied by the client.
use super::Emulator;
use mimop::can::{CanFrame, CanSession, Event, Kind, Timing};
use mimop::record::time::parse_time_fs;
use serde::Deserialize;

pub fn add(
    s: &mut CanSession,
    board: &str,
    controllers: &[usize],
    image: &[u8],
) -> Result<(), String> {
    let mut b = Emulator::create(board, &Default::default()).map_err(|e| e.to_string())?;
    b.load_firmware(image)?;
    s.add(b, controllers).map_err(String::from)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    #[cfg_attr(not(feature = "cli"), allow(dead_code))]
    #[serde(default)]
    boards: Vec<BoardSpec>,
    #[serde(default)]
    inject: Vec<Injection>,
    expect: Option<Vec<FrameSpec>>,
    until: String,
}
#[cfg_attr(not(feature = "cli"), allow(dead_code))]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoardSpec {
    board: String,
    firmware: std::path::PathBuf,
    #[serde(default = "first_controller")]
    controllers: Vec<usize>,
}
fn first_controller() -> Vec<usize> {
    vec![0]
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Injection {
    at: String,
    bitrate: std::num::NonZeroU32,
    /// The bit rate after the switch in a frame with `brs`.
    data_bitrate: Option<std::num::NonZeroU32>,
    /// Part of the bit before the sample point.
    sample_point: Option<f64>,
    data_sample_point: Option<f64>,
    frame: FrameSpec,
}
/// The length of the data decides the DLC, except in a remote frame.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameSpec {
    id: u32,
    #[serde(default)]
    extended: bool,
    #[serde(default)]
    remote: bool,
    #[serde(default)]
    fd: bool,
    #[serde(default)]
    brs: bool,
    #[serde(default)]
    esi: bool,
    dlc: Option<u8>,
    #[serde(default)]
    data: Vec<u8>,
}
impl FrameSpec {
    fn frame(self) -> Result<CanFrame, String> {
        let length = self.data.len();
        let dlc = CanFrame::dlc_for(length)
            .ok_or_else(|| format!("{length} bytes of data do not fit a CAN frame"))?;
        let f = CanFrame {
            id: self.id,
            extended: self.extended,
            remote: self.remote,
            fd: self.fd || self.brs || self.esi,
            brs: self.brs,
            esi: self.esi,
            dlc: self.dlc.unwrap_or(dlc),
            data: self.data,
        };
        f.validate()?;
        Ok(f)
    }
}
fn picoseconds(time: &str) -> Result<u64, String> {
    let fs = parse_time_fs(time).map_err(|e| format!("{time:?}: {e}"))?;
    u64::try_from(fs / 1000).map_err(|_| format!("{time:?}: time overflow"))
}

pub fn run(s: &mut CanSession, json: &str) -> Result<Vec<Event>, String> {
    run_spec(s, serde_json::from_str(json).map_err(|e| e.to_string())?)
}

fn run_spec(s: &mut CanSession, spec: Spec) -> Result<Vec<Event>, String> {
    for input in spec.inject {
        let at = picoseconds(&input.at)?;
        let bitrate = input.bitrate.get();
        if bitrate > 1_000_000 {
            return Err(format!("bitrate {bitrate}: CAN has at most 1000000 bit/s"));
        }
        let data = input.data_bitrate.map_or(bitrate, |r| r.get());
        if !(bitrate..=8_000_000).contains(&data) {
            return Err(format!(
                "data_bitrate {data}: must be from the bitrate to 8000000 bit/s"
            ));
        }
        let sample = |name, point: Option<f64>| match point {
            Some(p) if !(0.5..1.0).contains(&p) => {
                Err(format!("{name} {p}: must be at least 0.5 and less than 1"))
            }
            _ => Ok(point.map(|p| (p * 1000.0).round() as u16)),
        };
        let node = s.bus.source(
            Timing::from_rate(input.bitrate, sample("sample_point", input.sample_point)?),
            Timing::from_rate(
                input.data_bitrate.unwrap_or(input.bitrate),
                sample("data_sample_point", input.data_sample_point)?,
            ),
            at,
        );
        s.bus.inject(node, at, input.frame.frame()?)?;
    }
    let events = s.run_until(picoseconds(&spec.until)?)?;
    if let Some(expect) = spec.expect {
        let expect = expect
            .into_iter()
            .map(FrameSpec::frame)
            .collect::<Result<Vec<_>, _>>()?;
        let delivered = events.iter().filter(|e| e.kind == Kind::Delivered);
        if !delivered.map(|e| &e.frame).eq(&expect) {
            return Err(format!("CAN trace differs from expectation: {events:?}"));
        }
    }
    Ok(events)
}

#[cfg(feature = "cli")]
pub(crate) fn command(path: &std::path::Path, vcd: Option<&std::path::Path>) -> Result<(), String> {
    let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut spec: Spec = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let mut session = CanSession::default();
    let dir = path.parent().ok_or("invalid scenario path")?;
    for board in std::mem::take(&mut spec.boards) {
        let firmware = dir.join(&board.firmware);
        let data = std::fs::read(&firmware).map_err(|e| format!("{}: {e}", firmware.display()))?;
        add(&mut session, &board.board, &board.controllers, &data)?;
    }
    let trace = run_spec(&mut session, spec)?;
    if let Some(out) = vcd {
        std::fs::write(out, mimop::can::vcd(&trace)).map_err(|e| e.to_string())?;
    }
    for e in trace {
        let mut line = serde_json::to_value(&e).map_err(|e| e.to_string())?;
        if let Some(line) = line.as_object_mut() {
            line.retain(|key, _| !["timing", "fd", "reserved"].contains(&key.as_str()));
        }
        println!("{line}")
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::can::Fault;

    const UNANSWERED: [Kind; 2] = [Kind::Start, Kind::Error(Fault::Ack)];

    fn kinds(trace: &[Event]) -> Vec<Kind> {
        trace.iter().map(|e| e.kind).collect()
    }

    #[test]
    fn injected_frames_do_not_acknowledge_each_other() {
        let mut s = CanSession::default();
        let apart = r#"{"until":"1ms","inject":[
            {"at":"0us","bitrate":500000,"frame":{"id":1}},
            {"at":"500us","bitrate":500000,"frame":{"id":2}}]}"#;
        assert_eq!(kinds(&run(&mut s, apart).unwrap()), UNANSWERED.repeat(2));

        let together = r#"{"until":"2ms","inject":[
            {"at":"1.5ms","bitrate":500000,"frame":{"id":1}},
            {"at":"1.5ms","bitrate":500000,"frame":{"id":2}}]}"#;
        let trace = run(&mut s, together).unwrap();
        assert_eq!(trace[0].lost.len(), 1);
        assert_eq!(trace[1].kind, Kind::Delivered);
    }

    #[test]
    fn frames_take_their_length_from_the_data() {
        let frame = |json: &str| serde_json::from_str::<FrameSpec>(json).unwrap().frame();
        assert_eq!(frame(r#"{"id":1,"data":[1,2]}"#).unwrap().dlc, 2);
        assert_eq!(frame(r#"{"id":1,"remote":true,"dlc":4}"#).unwrap().dlc, 4);
        assert!(frame(r#"{"id":1,"data":[1,2,3,4,5,6,7,8,9]}"#).is_err());
        assert!(frame(r#"{"id":1,"data":[1],"dlc":2}"#).is_err());
        assert!(frame(r#"{"id":4096}"#).is_err());
        for (size, dlc) in [(8, 8), (12, 9), (24, 12), (32, 13), (48, 14), (64, 15)] {
            let json = serde_json::json!({"id": 1, "brs": true, "data": vec![1; size]});
            let f = frame(&json.to_string()).unwrap();
            assert!(f.fd && f.dlc == dlc, "{size}");
        }
        assert!(frame(r#"{"id":1,"fd":true,"data":[1,2,3,4,5,6,7,8,9]}"#).is_err());
    }

    #[test]
    fn mistakes_are_errors() {
        let mut s = CanSession::default();
        for json in [
            r#"{"until":"5"}"#,
            r#"{"until":"5ms","injects":[]}"#,
            r#"{"until":"5ms","inject":[{"at":"1ms","bitrate":0,"frame":{"id":1}}]}"#,
            r#"{"until":"5ms","inject":[{"at":"1ms","bitrate":1000001,"frame":{"id":1}}]}"#,
            r#"{"until":"5ms","inject":[{"at":"1ms","bitrate":500000,"data_bitrate":250000,"frame":{"id":1}}]}"#,
            r#"{"until":"5ms","inject":[{"at":"1ms","bitrate":500000,"sample_point":87.5,"frame":{"id":1}}]}"#,
            r#"{"until":"5ms","expect":[{"id":1}]}"#,
        ] {
            assert!(run(&mut s, json).is_err(), "{json}");
        }
    }
}
