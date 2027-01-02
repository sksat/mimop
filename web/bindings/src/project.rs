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

fn project_json(text: &str) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let p = mimop::project::parse(text, |_, path| Ok::<_, String>(path.to_owned()))
        .map_err(|e| e.to_string())?;
    let board = &p.board;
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
        .arrangement()
        .into_iter()
        .map(|(key, pt)| (key, json!({"x":pt.x,"y":pt.y})))
        .collect();
    let specs: Vec<_> = p.components.iter().map(|(_, s)| s.to_string()).collect();
    Ok(json!({
        "title":p.name, "description":p.description.unwrap_or_default(),
        "boards":[board.kind], "file":p.firmware,
        "view":board.view,
        "fixedSysClock":board.fixed_sys_clock,
         "usbPeer":board.usb_peer,
        "components":specs,"at":at,
        "scenario":p.scenario.as_ref().map(|(file,_)|file),
        "seed":p.scenario.and_then(|(_,seed)|seed).map(|n|n.to_string())
    }))
}

#[wasm_bindgen]
pub fn parse_project(text: &str) -> Result<String, JsValue> {
    project_json(text)
        .map(|v| v.to_string())
        .map_err(|e| JsValue::from_str(&e))
}
