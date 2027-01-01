//! Preserve the existing MIMOPCT1 envelope for host controls.
use crate::board_io::{BoardInput, BoardSignals};
use crate::components::component::{ComponentSpec, attach_components};
pub fn split_controls(bytes: &[u8]) -> Result<(&str, &[u8]), String> {
    let Some(data) = bytes.strip_prefix(b"MIMOPCT1") else {
        return Ok(("", bytes));
    };
    let (len, data) = data.split_at_checked(2).ok_or("missing control length")?;
    let n = u16::from_le_bytes([len[0], len[1]]) as usize;
    let (text, state) = data.split_at_checked(n).ok_or("truncated controls")?;
    Ok((
        std::str::from_utf8(text).map_err(|_| "invalid controls")?,
        state,
    ))
}

pub fn save_controls(components: &[ComponentSpec], state: Vec<u8>) -> Result<Vec<u8>, String> {
    if components
        .iter()
        .all(|d| matches!(d, ComponentSpec::Bus(_)))
    {
        return Ok(state);
    }
    let layout = components
        .iter()
        .map(|d| match d {
            ComponentSpec::Bus(_) => String::new(),
            _ => d.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut bytes = b"MIMOPCT1".to_vec();
    bytes.extend(
        u16::try_from(layout.len())
            .map_err(|_| "controls too large")?
            .to_le_bytes(),
    );
    bytes.extend(layout.as_bytes());
    bytes.extend(state);
    Ok(bytes)
}

pub fn restore_controls<B: BoardInput + BoardSignals + crate::board::Board + ?Sized>(
    target: &mut B,
    layout: &str,
) -> Result<Vec<ComponentSpec>, String> {
    let mut buses = target
        .bus_components()
        .into_iter()
        .map(|d| ComponentSpec::Bus(d.spec));
    let mut components = Vec::new();
    let mut controls = Vec::new();
    if !layout.is_empty() {
        for line in layout.split('\n') {
            if line.is_empty() {
                components.push(buses.next().ok_or("missing saved bus component")?);
            } else {
                let component = line.parse::<ComponentSpec>()?;
                if matches!(component, ComponentSpec::Bus(_)) {
                    return Err("invalid saved control".into());
                }
                if !matches!(component, ComponentSpec::Memory(_)) {
                    controls.push(component.clone());
                }
                components.push(component);
            }
        }
        attach_components(target, &controls)?;
    }
    components.extend(buses);
    Ok(components)
}
