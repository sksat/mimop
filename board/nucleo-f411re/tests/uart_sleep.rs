use mimop::{
    board::{Board, BoardInput, UartRxAccept},
    fault::UartLineError,
    state::SaveState,
    time::Tick,
};
use mimop_nucleo_f411re::NucleoF411re;

fn board() -> NucleoF411re {
    let mut board = NucleoF411re::new();
    let s = board.soc_mut();
    let mut image = [0xff; 0x120];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[(16 + 38) * 4..(16 + 38) * 4 + 4].copy_from_slice(&0x0800_00a1u32.to_le_bytes());
    image[0x40..0x42].copy_from_slice(&0xbf30u16.to_le_bytes());
    image[0x42..0x44].copy_from_slice(&0xe7feu16.to_le_bytes());
    for (i, insn) in [0x6808u16, 0x6010, 0x4770].iter().enumerate() {
        image[0xa0 + 2 * i..0xa2 + 2 * i].copy_from_slice(&insn.to_le_bytes());
    }
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s.cpu_mut().r[1] = 0x4000_4404;
    s.cpu_mut().r[2] = 0x2000_0000;
    s.cpu_write32(0x4002_3830, 1).unwrap();
    s.cpu_write32(0x4002_3840, 1 << 17).unwrap();
    s.cpu_write32(0x4002_0000, 0xa800_00a0).unwrap();
    s.cpu_write32(0x4002_0020, 0x7700).unwrap();
    s.cpu_write32(0x4000_4408, 10).unwrap();
    s.cpu_write32(0x4000_440c, (1 << 13) | (1 << 2) | (1 << 5))
        .unwrap();
    s.cpu_write32(0xe000_e104, 1 << 6).unwrap();
    board
}

#[test]
fn noise_frame_pending_wire_restores_identically() {
    let mut stepped = board();
    stepped.step_one();
    let UartRxAccept::Accepted {
        due_tick: Some(due),
    } = stepped.push_uart_rx_paced_error(0, b'N', UartLineError::Noise)
    else {
        panic!()
    };
    let bytes = stepped.save_state().unwrap();
    let mut batch = NucleoF411re::new();
    batch.restore_state(&bytes).unwrap();
    while stepped.current_tick().0 < due + 3 {
        assert!(Board::step_one(&mut stepped));
    }
    batch.run_until(stepped.current_tick());
    assert_eq!(stepped.save_state().unwrap(), batch.save_state().unwrap());
    assert_eq!(batch.soc().peek(0x2000_0000, 4), Some(b'N' as u32));
}

#[test]
fn paced_board_rx_wakes_wfi_at_frame_complete_tick() {
    let run = |chunk: u64| {
        let mut b = board();
        b.step_one();
        assert!(b.soc().is_sleeping());
        let UartRxAccept::Accepted {
            due_tick: Some(due),
        } = b.push_uart_rx_paced(0, b'Q')
        else {
            panic!("paced RX rejected");
        };
        while b.current_tick().0 < due {
            b.run_until(Tick((b.current_tick().0 + chunk).min(due)));
        }
        assert_eq!(b.soc().cpu().pc(), 0x0800_00a0);
        b.run_until(Tick(due + 3));
        assert_eq!(b.soc().peek(0x2000_0000, 4), Some(b'Q' as u32));
        b.snapshot()
    };
    let reference = run(1);
    for chunk in [2, 7, 1000] {
        assert_eq!(run(chunk), reference);
    }
    let mut stepped = board();
    stepped.step_one();
    let UartRxAccept::Accepted {
        due_tick: Some(due),
    } = stepped.push_uart_rx_paced(0, b'Q')
    else {
        panic!("paced RX rejected");
    };
    while stepped.current_tick() < Tick(due + 3) {
        stepped.step_one();
    }
    assert_eq!(stepped.snapshot(), reference);
}

// RM0383 §19.3 hardware flow control. The host waits for RTS between frames.
#[test]
fn paced_input_obeys_rts_and_override() {
    let mut b = board();
    b.soc_mut().cpu_write32(0x4000_4414, 1 << 8).unwrap();
    b.set_uart_rx_baud_override(0, Some(1_000_000));
    assert_eq!(
        b.push_uart_rx_paced(0, 1),
        UartRxAccept::Accepted {
            due_tick: Some(160)
        }
    );
    assert_eq!(
        b.push_uart_rx_paced(0, 2),
        UartRxAccept::QueueFull { retry_tick: 160 }
    );
    b.run_until(Tick(200));
    b.set_uart_rx_baud_override(0, None);
    assert_eq!(
        b.push_uart_rx_paced(0, 2),
        UartRxAccept::Accepted {
            due_tick: Some(300)
        }
    );
}
