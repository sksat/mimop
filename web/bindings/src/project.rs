use mimop::project::{Project, ProjectBoard};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

#[cfg(test)]
#[test]
fn project_json_preserves_order_and_positions() {
    let text = include_str!("../../../examples/press/mimop.toml");
    let p = project_json(text).unwrap();
    assert_eq!(p["components"][0], "button,pin=GP2,name=Press");
    assert_eq!(p["scenario"], "press.ts");
    assert_eq!(p["fixedSysClock"], false);
    assert!(project_json(&text.replace("press.elf", "../fw")).is_err());
}

#[cfg(test)]
#[test]
fn the_json_of_a_network_has_its_boards_wires_and_cables() {
    let text = include_str!("../../../examples/uart-ping-pong/mimop.toml");
    let p = project_json(text).unwrap();
    assert_eq!(p["boards"], serde_json::json!(["pico"]));
    assert_eq!(p["network"]["boards"][1]["id"], "pong");
    assert_eq!(p["network"]["boards"][1]["file"], "uart-pong.elf");
    assert_eq!(
        p["network"]["wires"][0],
        serde_json::json!([["ping", "GP4"], ["pong", "GP5"]])
    );
    let text = include_str!("../../../examples/ethernet-ping-pong/mimop.toml");
    let p = project_json(text).unwrap();
    assert_eq!(
        p["network"]["cables"][0],
        serde_json::json!({"boards":["ping","pong"],"latency":10_000,"jitter":0,"seed":"0"})
    );
}

/// What the browser needs of one board.
fn board_json(p: &Project<String>, member: &ProjectBoard<String>) -> Result<Value, String> {
    let board = &member.config;
    if board.load_addr.is_some()
        || board.revision.is_some()
        || board.gpin0_hz.is_some()
        || board.gpin1_hz.is_some()
        || board.timer2_clock.is_some()
        || !board.errata.is_empty()
        || board.boot.as_deref().is_some_and(|s| s != "direct")
        || board.mmio.is_some()
    {
        return Err("This project needs board settings unavailable in the browser.".into());
    }
    let at: serde_json::Map<_, _> = p
        .arrangement(member)
        .into_iter()
        .map(|(key, pt)| (key, json!({"x":pt.x,"y":pt.y})))
        .collect();
    let components = member.components.iter().map(|(_, s)| s.to_string());
    Ok(json!({
        "id": board.id,
        "board": board.kind,
        "file": member.firmware,
        "view": board.view,
        "fixedSysClock": board.fixed_sys_clock,
        "usbPeer": board.usb_peer,
        "components": components.collect::<Vec<_>>(),
        "at": at,
    }))
}

fn network_json(p: &Project<String>) -> Result<Value, String> {
    if p.scenario.is_some() {
        return Err("Scenarios do not support several boards yet.".into());
    }
    let boards: Result<Vec<_>, _> = p
        .boards
        .iter()
        .map(|member| board_json(p, member))
        .collect();
    let cables = p.ethernet.iter().map(|(boards, delay)| {
        json!({
            "boards": boards,
            "latency": delay.latency.as_nanos() as u64,
            "jitter": delay.jitter.as_nanos() as u64,
            "seed": delay.seed.to_string(),
        })
    });
    Ok(json!({"boards":boards?,"wires":p.wires,"cables":cables.collect::<Vec<_>>()}))
}

fn project_json(text: &str) -> Result<Value, String> {
    let p = mimop::project::parse(text, |_, path| Ok::<_, String>(path.to_owned()))
        .map_err(|e| e.to_string())?;
    let first = board_json(&p, &p.boards[0])?;
    let mut kinds: Vec<_> = p.boards.iter().map(|member| &member.config.kind).collect();
    kinds.sort();
    kinds.dedup();
    let mut project = json!({
        "title":p.name, "description":p.description.as_deref().unwrap_or_default(),
        "boards":kinds,
        "scenario":p.scenario.as_ref().map(|(file,_)|file),
        "seed":p.scenario.as_ref().and_then(|(_,seed)|*seed).map(|n|n.to_string())
    });
    for key in [
        "file",
        "view",
        "fixedSysClock",
        "usbPeer",
        "components",
        "at",
    ] {
        project[key] = first[key].clone();
    }
    if p.is_network() {
        project["network"] = network_json(&p)?;
    }
    Ok(project)
}

#[wasm_bindgen]
pub fn parse_project(text: &str) -> Result<String, JsValue> {
    project_json(text)
        .map(|v| v.to_string())
        .map_err(|e| JsValue::from_str(&e))
}
