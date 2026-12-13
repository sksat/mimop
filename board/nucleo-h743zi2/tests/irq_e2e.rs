mod common;
use common::*;
use essiun_core::board::{BoardControl, UartRxAccept};
#[test]
fn usart3_beats_systick_by_one_priority_bit() {
    let Some(mut b) = boot("irq") else { return };
    run(&mut b, 500);
    b.push_uart_rx(0, b'X');
    run(&mut b, 20000);
    assert_eq!(b.snapshot().scs.nvic_priority[39], 0x40);
    assert_eq!(b.drain_uart_tx(0), b"XS");
    for (i, byte) in b"abc".iter().enumerate() {
        assert_eq!(
            b.push_uart_rx_paced(0, *byte),
            UartRxAccept::Accepted {
                due_tick: Some(20000 + (i as u64 + 1) * 5560)
            }
        );
    }
    run(&mut b, 50000);
    assert_eq!(b.drain_uart_tx(0), b"abc");
}
