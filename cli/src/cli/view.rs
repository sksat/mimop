use crate::web_json::WebBoard;
use mimop::board_view::BoardView;

pub(super) fn parse_view(source: &str, board: &dyn WebBoard) -> Result<BoardView, String> {
    let v = mimop::definition::BoardConfig::parse("board.toml", source)?.into_view()?;
    validate(v, board)
}

pub(super) fn validate(v: BoardView, board: &dyn WebBoard) -> Result<BoardView, String> {
    use mimop::{board::LedStates, board_view::*};
    let caps = board.input_capabilities();
    let check = |ok: bool, section: &str, index: usize, field: &str| {
        if ok {
            return Ok(());
        }
        let path = if section.is_empty() {
            format!("look.{field}")
        } else {
            format!("{section}[{index}].{field}")
        };
        Err(format!("board.toml: invalid {path}"))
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
                        let body = s.trim_end_matches('=');
                        !body.is_empty()
                            && s.len() - body.len() <= 2
                            && s.len() <= 349524
                            && s.len() % 4 == 0
                            && body
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
                    })
                }),
        },
        "",
        0,
        "background",
    )?;
    let mut names = std::collections::HashMap::new();
    for (i, p) in v.pins.iter().enumerate() {
        check(
            i < 256
                && label(&p.name)
                && names
                    .insert(&p.name, p.gpio)
                    .is_none_or(|prev| prev == p.gpio),
            "pins",
            i,
            "name",
        )?;
        check(label(&p.number), "pins", i, "number")?;
        check(
            point(&p.at)
                && !v.pins[..i]
                    .iter()
                    .any(|other| other.at.x == p.at.x && other.at.y == p.at.y),
            "pins",
            i,
            "at",
        )?;
        check(
            matches!(p.side.as_str(), "left" | "right"),
            "pins",
            i,
            "side",
        )?;
        match p.kind.as_str() {
            "gpio" => {
                check(p.gpio.is_some_and(|g| caps.can_drive(g)), "pins", i, "gpio")?;
                check(
                    p.gpio.is_some_and(|g| {
                        board.pin_label(g) == p.name || board.pin_by_name(&p.name) == Some(g)
                    }),
                    "pins",
                    i,
                    "name",
                )?;
            }
            "ground" | "power" => check(p.gpio.is_none(), "pins", i, "gpio")?,
            _ => check(false, "pins", i, "kind")?,
        }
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
        let bad = source
            .replace("[[connectors.pads]]", "[[connectors.pads]] # header")
            .replace("gpio = 1\n", "gpio = 88\n");
        assert_eq!(parse(&bad).unwrap_err(), "board.toml: invalid pins[1].gpio");
        let bad = source.replace(
            r##"kind = "outline", color = "#176b50""##,
            r#"kind = "image", data = "data:image/png;base64,AA=A""#,
        );
        assert_eq!(
            parse(&bad).unwrap_err(),
            "board.toml: invalid look.background"
        );
        let bad = source.replace("version = 1", "version = 2");
        assert_eq!(
            parse(&bad).unwrap_err(),
            "board.toml: line 1: invalid version"
        );
        for bad in [
            source.replace("version = 1", "version = 2"),
            source.replace("PA1", "PA0"),
            source.replace("gpio = 0", "gpio = 77"),
            source.replace("x = 2.5", "x = -1"),
        ] {
            assert!(parse(&bad).unwrap_err().contains("board.toml"));
        }
    }
}
