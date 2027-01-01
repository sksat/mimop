use crate::web_json::WebBoard;
use mimop::board_view::BoardView;

pub(super) fn parse_view(source: &str, board: &dyn WebBoard) -> Result<BoardView, String> {
    let v = mimop::definition::Definition::parse("board.toml", source, crate::chips::CHIPS)?
        .into_view()?;
    mimop::board_view::validate(v, board).map_err(|e| format!("board.toml: {e}"))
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
        let unnumbered = source.replacen("pitch =", "unnumbered = true\npitch =", 1);
        assert_eq!(parse(&unnumbered).unwrap().pins[0].number, "");
        let bad = source.replace("stm32f411re", "unknown-chip");
        let err = parse(&bad).unwrap_err();
        assert!(
            err.contains("board.toml")
                && err.contains("unknown-chip")
                && err.contains("stm32f411re")
        );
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
            source.replace("pitch = 8", "pitch = 0"),
            source.replace("PA0", "PX77"),
            source.replace("x = 2.5", "x = -1"),
        ] {
            assert!(parse(&bad).unwrap_err().contains("board.toml"));
        }
    }
}
