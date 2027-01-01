use super::*;
use mimop::board::LedStates;

pub(crate) fn inventory(
    board: &(impl mimop::board_io::BoardInput + mimop::board::Board + ?Sized),
    profile: &str,
) -> Value {
    let caps = board.input_capabilities();
    let leds = match board.led_states() {
        LedStates::None => 0,
        LedStates::Single { .. } => 1,
        LedStates::Quad(_) => 4,
        _ => 3,
    };
    let ports: Vec<_> = (0..8)
        .filter(|i| caps.paced_uart_ports & (1 << i) != 0)
        .collect();
    let mut names = mimop::scenario::runner::pin_aliases(board.board_name(), board);
    for alias in ["LED", "USER", "TX", "RX", "VCP_TX", "VCP_RX", "B1", "LD2"] {
        if let Some(pin) = board.pin_by_name(alias) {
            names.push((alias.into(), pin));
        }
    }
    let mut pins = vec![];
    for gpio in 0..128 {
        if !caps.can_drive(gpio) {
            continue;
        }
        let name = board.pin_label(gpio);
        let port = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let aliases: Vec<_> = names
            .iter()
            .filter(|(alias, pin)| *pin == gpio && *alias != name)
            .map(|(alias, _)| alias)
            .collect();
        pins.push(json!({"gpio":gpio,"name":name,"port":port,"aliases":aliases,"kind":"gpio"}));
    }
    json!({"stateId":board.state_id(),"pins":pins,"ports":ports,"leds":leds,"profile":profile})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenario_tokens_include_the_reported_nordic_pad_name() {
        // nRF52840 Product Specification, Pin assignments, GPIO port 1.
        let board = crate::web_json::Emulator::new("nrf52840-dk").unwrap();
        let board = board.scenario_board_ref();
        let pins = mimop::scenario::runner::pin_aliases("panel", board);
        assert!(pins.contains(&("P1_01".into(), 33)));
        let inventory = inventory(board, "nrf52840-dk");
        assert!(
            inventory["pins"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "P1_01" && p["gpio"] == 33 && p["port"] == "P1_")
        );
    }
}
