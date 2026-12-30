use wasm_bindgen::prelude::*;

#[cfg(test)]
#[test]
fn project_json_preserves_order_and_positions() {
    let text = include_str!("../../../examples/press/mimop.toml");
    let p = project_json(text).unwrap();
    assert_eq!(p["components"][0], "button,pin=GP2,name=Press,active=high");
    assert_eq!(p["scenario"], "press.ts");
    assert!(project_json(&text.replace("s1.elf", "../fw")).is_err());
}

fn project_json(text: &str) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let p = mimop_project::parse(text, |_, path| Ok(path.to_owned()))?;
    let board = p.board;
    if board.load_addr.is_some()
        || board.revision.is_some()
        || !board.errata.is_empty()
        || board.boot.as_deref().is_some_and(|s| s != "direct")
        || board.mmio.is_some()
    {
        return Err("This project needs board settings unavailable in the browser.".into());
    }
    let mut at = serde_json::Map::new();
    let mut place = |id: &str, key: &str| {
        if let Some(pt) = p.positions.get(id) {
            at.insert(key.into(), json!({"x":pt.x,"y":pt.y}));
        }
    };
    place(&board.id, "board");
    let specs: Vec<_> = p
        .components
        .iter()
        .map(|(id, spec)| {
            let spec = spec.to_string();
            place(id, &spec);
            spec
        })
        .collect();
    Ok(json!({
        "title":p.name, "description":p.description.unwrap_or_default(),
        "boards":[board.kind], "file":p.firmware,
        "components":specs,"at":at,"componentsOnly":p.components_only,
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
