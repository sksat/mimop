use super::*;
use mimop::board::LedStates;

pub(crate) fn inventory(
    board: &(impl mimop::board_io::BoardInput + mimop::board_io::BoardSignals + ?Sized),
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
    let mut pins = vec![];
    for gpio in 0..64 {
        if caps.gpio_drive_mask & (1 << gpio) == 0 {
            continue;
        }
        let name = board.pin_label(gpio);
        let port = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let aliases: Vec<_> = ["LED", "USER", "TX", "RX"]
            .into_iter()
            .map(String::from)
            .chain(
                ["A", "D", "GP"]
                    .into_iter()
                    .flat_map(|p| (0..48).map(move |i| format!("{p}{i}"))),
            )
            .filter(|a| a != &name && board.pin_by_name(a) == Some(gpio))
            .collect();
        pins.push(json!({"gpio":gpio,"name":name,"port":port,"aliases":aliases,"kind":"gpio"}));
    }
    json!({"pins":pins,"ports":ports,"leds":leds,"profile":profile})
}
