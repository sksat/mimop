use essiun_blue_pill::BluePillSystem;
use essiun_core::{board::BoardSystem, state::SaveState, time::Tick};
use essiun_stm32f103::gpio::PortId;

#[test]
fn resume_mid_frame_and_mid_blink() {
    let Some(elf) = essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let run = |checkpoints: &[u64]| {
        let mut b = BluePillSystem::new();
        b.load_elf(&elf).unwrap();
        b.soc_mut().bus_mut().set_pad_edge_recording(true);
        let mut edges = Vec::new();
        let mut frames = Vec::new();
        for &tick in checkpoints.iter().chain([40000].iter()) {
            b.run_until(Tick(tick));
            assert!(!b.is_halted());
            edges.extend(b.soc_mut().bus_mut().take_pad_edges());
            frames.extend(b.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 9));
            if tick < 40000 {
                let bytes = b.save_state().unwrap();
                b = BluePillSystem::new();
                b.restore_state(&bytes).unwrap();
                assert_eq!(b.save_state().unwrap(), bytes);
                b.soc_mut().bus_mut().set_pad_edge_recording(true);
            }
        }
        (b.snapshot(), frames, edges)
    };
    assert_eq!(run(&[1000, 7500, 20500]), run(&[]));
}

#[test]
fn three_independent_uart_wires_survive_restore() {
    use essiun_core::{
        board::{BoardControl, UartRxAccept},
        board_io::{BoardInput, BoardSignals},
    };
    use essiun_stm32f103::memory_map::{USART1_BASE, USART2_BASE, USART3_BASE};

    let Some(elf) = essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "clock72")
    else {
        return;
    };
    let mut b = BluePillSystem::new();
    b.drive_gpio(1, Some(true)).unwrap();
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(57000));
    assert_eq!(b.drain_uart_tx(0), b"72 MHz\r\n");
    let soc = b.soc_mut();
    soc.cpu_write32(0x4002_1018, 0x401c).unwrap();
    soc.cpu_write32(0x4002_101c, 3 << 17).unwrap();
    soc.cpu_write32(0x4001_0800, 0x4444_4a44).unwrap();
    soc.cpu_write32(0x4001_0c04, 0x4444_4a44).unwrap();
    let ports = [
        (0, USART1_BASE, 625),
        (1, USART2_BASE, 312),
        (2, USART3_BASE, 312),
    ];
    for (port, base, brr) in ports {
        b.soc_mut().cpu_write32(base + 8, brr).unwrap();
        b.soc_mut().cpu_write32(base + 12, 0x200c).unwrap();
        b.soc_mut()
            .cpu_write32(base + 4, u32::from(b'A' + port))
            .unwrap();
        let bit_ticks = if port == 0 { 625 } else { 624 };
        assert_eq!(
            b.uart_tx_line_config(port).unwrap().bit_ticks_num,
            bit_ticks
        );
        assert_eq!(
            b.push_uart_rx_paced(port, b'x' + port),
            UartRxAccept::Accepted {
                due_tick: Some(57000 + 10 * bit_ticks)
            }
        );
    }
    assert_eq!(b.push_uart_rx_paced(3, 0), UartRxAccept::UnknownPort);
    b.run_until(Tick(58000));
    let mut restored = b.fork().unwrap();
    for board in [&mut b, &mut restored] {
        for (port, _, _) in ports {
            let duration = if port == 0 { 6250 } else { 6240 };
            assert_eq!(
                board.push_uart_rx_paced(port, b'0' + port),
                UartRxAccept::Accepted {
                    due_tick: Some(57000 + 2 * duration)
                }
            );
        }
        board.run_until(Tick(64000));
        for (port, base, _) in ports {
            assert_eq!(
                board.soc_mut().cpu_read32(base + 4).unwrap(),
                u32::from(b'x' + port)
            );
        }
        board.run_until(Tick(70000));
        for (port, base, _) in ports {
            assert_eq!(
                board.soc_mut().cpu_read32(base + 4).unwrap(),
                u32::from(b'0' + port)
            );
            assert_eq!(board.drain_uart_tx(port), [b'A' + port]);
        }
        board.reset().unwrap();
        assert_eq!(board.sys_clk_hz(), 8_000_000);
        assert_ne!(board.gpio_pad_levels().unwrap() & 2, 0);
    }
    assert_eq!(b.save_state().unwrap(), restored.save_state().unwrap());
}
