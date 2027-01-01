use mimop::board_io::BoardSignals;

/// Function names of every pin, up to the last pin that has any. Signals that
/// share one multiplexer setting are joined with a slash.
pub fn pin_functions(board: &(impl BoardSignals + ?Sized)) -> Vec<Vec<String>> {
    let mut pins: Vec<Vec<String>> = (0..pin_limit(board))
        .map(|pin| {
            board
                .pin_functions(pin)
                .iter()
                .map(|function| function.signals.join(" / "))
                .collect()
        })
        .collect();
    let len = pins
        .iter()
        .rposition(|functions| !functions.is_empty())
        .map_or(0, |last| last + 1);
    pins.truncate(len);
    pins
}

/// Selected functions of every pin, up to the last pin that selects one.
pub fn selected_pin_functions(board: &(impl BoardSignals + ?Sized)) -> Vec<u32> {
    let mut pins: Vec<u32> = (0..pin_limit(board))
        .map(|pin| board.selected_pin_functions(pin))
        .collect();
    let len = pins
        .iter()
        .rposition(|&selected| selected != 0)
        .map_or(0, |last| last + 1);
    pins.truncate(len);
    pins
}

fn pin_limit(board: &(impl BoardSignals + ?Sized)) -> u8 {
    board
        .gpio_upper_state()
        .map_or(64, |high| 64 + high.pin_count)
}
