use crate::web_json::WebBoard;
use mimop::board_view::BoardView;

pub(super) fn parse_view(source: &str, board: &dyn WebBoard) -> Result<BoardView, String> {
    use mimop::{board::LedStates, board_view::*};
    if source.len() > 512 * 1024 {
        return Err("line 1: view exceeds 512 KiB".into());
    }
    let v: BoardView = toml::from_str(source).map_err(|e| e.to_string())?;
    let caps = board.input_capabilities();
    let check = |ok: bool, section: &str, index: usize, field: &str| {
        if ok {
            return Ok(());
        }
        let mut lines = source.lines().enumerate();
        if !section.is_empty() {
            lines
                .by_ref()
                .filter(|(_, l)| l.trim() == format!("[[{section}]]"))
                .nth(index);
        }
        let line = lines
            .find(|(_, l)| l.trim_start().starts_with(field))
            .map_or(1, |(n, _)| n + 1);
        Err(format!("line {line}: invalid {section}[{index}].{field}"))
    };
    let label = |s: &str| !s.trim().is_empty() && s.len() <= 64 && !s.chars().any(char::is_control);
    let color = |s: &str| {
        s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
    };
    let size = |s: &Size| {
        [s.width, s.height]
            .into_iter()
            .all(|n| (0.1..=500.).contains(&n))
    };
    let point =
        |p: &Point| (0.0..=v.size.width).contains(&p.x) && (0.0..=v.size.height).contains(&p.y);
    let fits = |p: &Point, s: &Size| {
        size(s) && p.x + s.width <= v.size.width && p.y + s.height <= v.size.height
    };
    check(v.version == 1, "", 0, "version")?;
    check(label(&v.name), "", 0, "name")?;
    check(size(&v.size), "", 0, "size")?;
    check(
        match &v.background {
            Background::Outline { color: c } => color(c),
            Background::Image { data } => ["data:image/svg+xml;base64,", "data:image/png;base64,"]
                .iter()
                .any(|prefix| {
                    data.strip_prefix(prefix).is_some_and(|s| {
                        !s.is_empty()
                            && s.len() <= 349524
                            && s.len() % 4 == 0
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
                    })
                }),
        },
        "",
        0,
        "background",
    )?;
    let mut names = std::collections::HashSet::new();
    for (i, p) in v.pins.iter().enumerate() {
        check(
            i < 256 && label(&p.name) && names.insert(&p.name),
            "pins",
            i,
            "name",
        )?;
        check(label(&p.number), "pins", i, "number")?;
        check(point(&p.at), "pins", i, "at")?;
        check(
            matches!(p.side.as_str(), "left" | "right"),
            "pins",
            i,
            "side",
        )?;
        check(
            match p.kind.as_str() {
                "gpio" => p.gpio.is_some_and(|g| {
                    g < 64 && caps.gpio_drive_mask & (1 << g) != 0 && board.pin_label(g) == p.name
                }),
                "ground" | "power" => p.gpio.is_none(),
                _ => {
                    return Err(format!(
                        "line {}: pins[{i}].kind",
                        source
                            .lines()
                            .position(|l| l.contains(&p.kind))
                            .unwrap_or(0)
                            + 1
                    ));
                }
            },
            "pins",
            i,
            "gpio",
        )?;
    }
    let count = match board.led_states() {
        LedStates::None => 0,
        LedStates::Single { .. } => 1,
        LedStates::Quad(_) => 4,
        _ => 3,
    };
    for (i, l) in v.leds.iter().enumerate() {
        check(
            l.index < count && !v.leds[..i].iter().any(|x| x.index == l.index),
            "leds",
            i,
            "index",
        )?;
        check(color(&l.color), "leds", i, "color")?;
        check(
            matches!(l.shape.as_str(), "circle" | "square"),
            "leds",
            i,
            "shape",
        )?;
        check(point(&l.at), "leds", i, "at")?;
    }
    for (i, b) in v.buttons.iter().enumerate() {
        check(
            i < 32
                && (caps.buttons.contains(&b.name) || b.name == "RESET" && caps.reset)
                && !v.buttons[..i].iter().any(|x| x.name == b.name),
            "buttons",
            i,
            "name",
        )?;
        check(point(&b.at), "buttons", i, "at")?;
        check(fits(&b.at, &b.size), "buttons", i, "size")?;
    }
    for (i, c) in v.connectors.iter().enumerate() {
        check(
            (c.kind == "usb" && caps.usb || c.kind == "rj45" && caps.ethernet)
                && !v.connectors[..i].iter().any(|x| x.kind == c.kind),
            "connectors",
            i,
            "kind",
        )?;
        check(point(&c.at), "connectors", i, "at")?;
        check(fits(&c.at, &c.size), "connectors", i, "size")?;
    }
    for (i, u) in v.uarts.iter().enumerate() {
        check(
            u.port < 8
                && caps.paced_uart_ports & (1 << u.port) != 0
                && !v.uarts[..i].iter().any(|x| x.port == u.port),
            "uarts",
            i,
            "port",
        )?;
        check(u.label.as_deref().is_none_or(label), "uarts", i, "label")?;
    }
    Ok(v)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_contract() {
        // RM0383 §8.4.1 GPIOx_MODER, §8.4.6 GPIOx_ODR.
        let board = crate::web_json::Emulator::new("nucleo-f411re").unwrap();
        let source = include_str!("../../../examples/custom-board/src/panel.toml");
        let parse = |s: &str| parse_view(s, board.scenario_board_ref());
        let view = parse(source).unwrap();
        assert_eq!(view.pins.len(), 10);
        assert_eq!(
            serde_json::to_value(view).unwrap(),
            serde_json::from_str::<serde_json::Value>(include_str!(
                "../../../web/src/panel.fixture.json"
            ))
            .unwrap()
        );
        for bad in [
            source.replace("version = 1", "version = 2"),
            source.replace("PA1", "PA0"),
            source.replace("gpio = 0", "gpio = 77"),
            source.replace("x = 2.5", "x = -1"),
        ] {
            assert!(parse(&bad).unwrap_err().contains("line"));
        }
    }
}
