//! One deterministic cable per session. Board images are supplied by the client.
use super::Emulator;
use mimop::can::{CanFrame, CanSession, Event, Kind};

#[test]
fn injection_and_monitor() {
    let mut s = CanSession::default();
    let trace=run(&mut s,r#"{"until_ps":1000000000,"inject":[{"at_ps":1,"bit_ps":2000000,"frame":{"id":1,"dlc":0}}]}"#).unwrap();
    assert_eq!(
        trace.last().unwrap().kind,
        Kind::Error(mimop::can::Fault::Ack)
    );
}

#[test]
fn injected_frames_do_not_acknowledge_each_other() {
    let mut s = CanSession::default();
    let kinds = |trace: &[Event]| trace.iter().map(|e| e.kind).collect::<Vec<_>>();
    let apart = r#"{"until_ps":1000000000,"inject":[
        {"at_ps":1,"bit_ps":2000000,"frame":{"id":1,"dlc":0}},
        {"at_ps":500000000,"bit_ps":2000000,"frame":{"id":2,"dlc":0}}]}"#;
    let unanswered = [Kind::Start, Kind::Error(mimop::can::Fault::Ack)];
    assert_eq!(kinds(&run(&mut s, apart).unwrap()), unanswered.repeat(2));

    let together = r#"{"until_ps":2000000000,"inject":[
        {"at_ps":1500000000,"bit_ps":2000000,"frame":{"id":1,"dlc":0}},
        {"at_ps":1500000000,"bit_ps":2000000,"frame":{"id":2,"dlc":0}}]}"#;
    let trace = run(&mut s, together).unwrap();
    assert_eq!(trace[0].lost.len(), 1);
    assert_eq!(trace[1].kind, Kind::Delivered);
}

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

pub fn run(s: &mut CanSession, json: &str) -> Result<Vec<Event>, String> {
    let spec: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let until = spec["until_ps"].as_u64().ok_or("missing until_ps")?;
    if let Some(inputs) = spec.get("inject") {
        for input in inputs.as_array().ok_or("expected inject array")? {
            let t = input["at_ps"].as_u64().ok_or("missing at_ps")?;
            let bit = input["bit_ps"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or("expected positive bit_ps")?;
            let f = serde_json::from_value(input["frame"].clone()).map_err(|e| e.to_string())?;
            let node = s.bus.source(bit, t);
            s.bus.inject(node, t, f)?;
        }
    }
    let events = s.run_until(until)?;
    if let Some(value) = spec.get("expect") {
        let frames: Vec<CanFrame> =
            serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        if !events
            .iter()
            .filter(|e| e.kind == Kind::Delivered)
            .map(|e| &e.frame)
            .eq(&frames)
        {
            return Err(format!("CAN trace differs from expectation: {events:?}"));
        }
    }
    Ok(events)
}

#[cfg(feature = "cli")]
pub(crate) fn command(path: &std::path::Path, vcd: Option<&std::path::Path>) -> Result<(), String> {
    let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let spec: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let mut session = CanSession::default();
    for board in spec["boards"].as_array().ok_or("missing boards")? {
        let name = board["board"].as_str().ok_or("missing board name")?;
        let firmware = board["firmware"].as_str().ok_or("missing firmware")?;
        let data = std::fs::read(path.parent().ok_or("invalid scenario path")?.join(firmware))
            .map_err(|e| e.to_string())?;
        let controllers: Vec<usize> =
            serde_json::from_value(board["controllers"].clone()).map_err(|e| e.to_string())?;
        add(&mut session, name, &controllers, &data)?;
    }
    let trace = run(&mut session, &json)?;
    if let Some(out) = vcd {
        std::fs::write(out, mimop::can::vcd(&trace)).map_err(|e| e.to_string())?;
    }
    for e in trace {
        println!("{}", serde_json::to_string(&e).map_err(|e| e.to_string())?)
    }
    Ok(())
}
