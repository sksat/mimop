use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_core::board::{BoardControl, UartRxAccept};
use essiun_core::fault::UartLineError;
use essiun_core::state::SaveState;

#[test]
fn noise_is_an_unsupported_line_error() {
    let mut board = ArduinoUnoSystem::new();
    assert_eq!(
        board.push_uart_rx_paced_error(0, b'N', UartLineError::Noise),
        UartRxAccept::UnsupportedError
    );
}

#[test]
fn parity_requires_upm_and_pending_break_survives_restore() {
    let mut board = ArduinoUnoSystem::new();
    board.soc_mut().usart0.io_write(0xc1, 1 << 4);
    board.soc_mut().usart0.set_rx_baud_override(Some(9_600));
    assert!(
        board
            .push_uart_rx_paced_error(0, b'P', UartLineError::Parity)
            .is_accepted()
    );
    let frame = board.soc().usart0.rx_frame_cycles();
    board.soc_mut().usart0.advance(frame);
    assert_eq!(board.soc().usart0.io_read(0xc0).unwrap() & (1 << 2), 0);
    assert_eq!(board.soc_mut().usart0.io_read(0xc6).unwrap(), b'P');
    board.soc_mut().usart0.consume_rx();
    board.soc_mut().usart0.io_write(0xc2, 0x26);
    assert!(
        board
            .push_uart_rx_paced_error(0, b'P', UartLineError::Parity)
            .is_accepted()
    );
    assert!(
        board
            .push_uart_rx_paced_error(0, 0, UartLineError::Break)
            .is_accepted()
    );
    let bytes = board.save_state().unwrap();
    let mut restored = ArduinoUnoSystem::new();
    restored.restore_state(&bytes).unwrap();
    let frame = board.soc().usart0.rx_frame_cycles();
    board.soc_mut().usart0.advance(frame * 2);
    restored.soc_mut().usart0.advance(frame * 2);
    assert_eq!(board.save_state().unwrap(), restored.save_state().unwrap());
    assert_ne!(board.soc().usart0.io_read(0xc0).unwrap() & (1 << 2), 0);
    board.soc_mut().usart0.consume_rx();
    assert_ne!(board.soc().usart0.io_read(0xc0).unwrap() & (1 << 4), 0);
    assert_eq!(board.soc_mut().usart0.io_read(0xc6).unwrap(), 0);
}
