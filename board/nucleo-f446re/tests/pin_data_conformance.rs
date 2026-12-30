use mimop_core::board_io::BoardSignals;
use mimop_nucleo_f446re::NucleoF446reSystem;
use mimop_stm32f4::{af::Signal, chip::F4Chip, f446::Stm32f446 as Chip, gpio::PortId};
use std::collections::BTreeMap;
const PACKAGE: &str = "mcu/STM32F446R(C-E)Tx.xml";
const MODES: &str = "mcu/IP/GPIO-STM32F446_gpio_v1_0_Modes.xml";
include!("../../nucleo-f411re/tests/support/pin_data.rs");

#[test]
fn nucleo_ioc_matches_board_wiring() {
    let Some(ioc) = source("boards/A42_Nucleo_NUCLEO-F446RE_STM32F446RE_Board_AllConfig.ioc")
    else {
        return;
    };
    let entries: BTreeMap<_, _> = ioc
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let board = NucleoF446reSystem::new();
    for (alias, label, signal) in [
        ("LD2", "LD2 [Green Led]", "GPIO_Output"),
        ("B1", "B1 [Blue PushButton]", "GPXTI13"),
        ("VCP_TX", "USART_TX", "USART2_TX"),
        ("VCP_RX", "USART_RX", "USART2_RX"),
    ] {
        let gpio = board.pin_label(board.pin_by_name(alias).unwrap());
        assert_eq!(entries[format!("{gpio}.GPIO_Label").as_str()], label);
        assert_eq!(entries[format!("{gpio}.Signal").as_str()], signal);
    }
}
