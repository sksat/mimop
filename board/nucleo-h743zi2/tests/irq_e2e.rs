mod common;
use common::*;
use mimop_core::board::{BoardInput, UartRxAccept};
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

#[test]
fn dma_copy_serial_and_tcm_fault() {
    let Some(mut b) = boot("dma") else { return };
    run(&mut b, 100000);
    assert_eq!(b.drain_uart_tx(0), b"DMA3\n");
    assert_eq!(b.soc().peek(0x30000000, 4), Some(0x12345678));
    assert_eq!(b.soc().peek(0x30000004, 4).unwrap() & 0x28, 0x20);
    assert_eq!(b.soc().peek(0x30000008, 4), Some(8));
    assert_eq!(b.soc_mut().cpu_read32(0x40020410).unwrap() & 1, 0);
    assert_eq!(
        b.soc_mut().cpu_read32(0x40020000).unwrap() & (32 << 6),
        32 << 6
    );
}

#[test]
fn memmanage_returns_to_thread() {
    let Some(mut b) = boot("mpu") else { return };
    run(&mut b, 150000);
    assert_eq!(b.drain_uart_tx(0), b"00000082 24000000\n");
}

use mimop_core::board::BoardSignals as _;
