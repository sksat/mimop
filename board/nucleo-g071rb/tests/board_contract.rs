use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::bus::BusAccessor;
use essiun_core::state::{SaveState, StateError};
use essiun_nucleo_g071rb::NucleoG071rbSystem;

#[test]
fn um2324_fixed_wires_and_unsupported_state() {
    let mut board = NucleoG071rbSystem::new();
    assert_eq!(board.board_name(), "nucleo-g071rb");
    assert_eq!(board.sys_clk_hz(), 16_000_000);
    assert_eq!(board.pin_by_name("LD4"), Some(5));
    assert_eq!(board.pin_by_name("B1"), Some(45));
    assert_eq!(board.pin_by_name("VCP_TX"), Some(2));
    assert_eq!(board.pin_by_name("VCP_RX"), Some(3));
    board
        .soc_mut()
        .bus_mut()
        .write32(&(), 0x4002_1034, 1 << 2)
        .unwrap();
    let moder = board.soc().bus().gpio[2].config(0);
    board
        .soc_mut()
        .bus_mut()
        .write32(&(), 0x5000_0800, moder & !(3 << 26))
        .unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 45), 0);
    assert_ne!(
        board.soc().bus().peek(0x5000_0810, 4).unwrap() & (1 << 13),
        0
    );
    board.set_button("B1", true).unwrap();
    assert_eq!(board.gpio_pad_levels().unwrap() & (1 << 45), 0);
    assert_eq!(
        board.soc().bus().peek(0x5000_0810, 4).unwrap() & (1 << 13),
        0
    );
    assert!(matches!(
        board.save_state(),
        Err(StateError::Unsupported(_))
    ));
    assert!(matches!(
        board.restore_state(&[]),
        Err(StateError::Unsupported(_))
    ));
    assert!(matches!(
        board.push_uart_rx_paced(1, b'x'),
        essiun_core::board::UartRxAccept::UnknownPort
    ));
}

#[test]
fn usart2_rx_is_routed_from_pa3_af1() {
    let mut board = NucleoG071rbSystem::new();
    let bus = board.soc_mut().bus_mut();
    bus.write32(&(), 0x4002_1034, 1).unwrap();
    bus.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    let moder = bus.gpio[0].config(0);
    bus.write32(&(), 0x5000_0000, (moder & !(3 << 6)) | (2 << 6))
        .unwrap();
    bus.write32(&(), 0x5000_0020, 1 << 12).unwrap();
    bus.write32(&(), 0x4000_440c, 139).unwrap();
    bus.write32(&(), 0x4000_4400, 5).unwrap();
    assert!(matches!(
        board.push_uart_rx_paced(0, b'X'),
        essiun_core::board::UartRxAccept::Accepted {
            due_tick: Some(1390)
        }
    ));
    board
        .soc_mut()
        .bus_mut()
        .set_tick(essiun_core::time::Tick(1390));
    assert_ne!(
        board.soc().bus().peek(0x4000_441c, 4).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        board.soc().bus().peek(0x4000_4424, 4).unwrap() & 255,
        u32::from(b'X')
    );
}
