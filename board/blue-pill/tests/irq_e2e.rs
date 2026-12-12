use essiun_blue_pill::BluePillSystem;
use essiun_core::{
    board::{BoardControl, BoardSystem, UartRxAccept},
    board_io::{BoardInput, BoardSignals},
    time::Tick,
};
use essiun_stm32f103::gpio::PortId;

#[test]
fn echo_and_falling_edges_wake_wfi() {
    let Some(elf) = essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "irq_demo")
    else {
        return;
    };
    let run = |chunk: u64| {
        let mut b = BluePillSystem::new();
        b.load_elf(&elf).unwrap();
        b.soc_mut().bus_mut().set_pad_edge_recording(true);
        for tick in [1000, 3000, 3500, 4000, 6000, 7000] {
            while b.current_tick().0 < tick {
                if chunk == 0 {
                    assert!(b.step_one(), "{:?}", b.halt_reason());
                } else {
                    b.run_until(Tick((b.current_tick().0 + chunk).min(tick)));
                    assert!(!b.is_halted(), "{:?}", b.halt_reason());
                }
            }
            assert!(b.soc().is_sleeping());
            match tick {
                1000 | 4000 => {
                    assert_eq!(b.uart_rx_line_config(0).unwrap().bit_ticks_num, 69);
                    assert_eq!(
                        b.push_uart_rx_paced(0, if tick == 1000 { b'x' } else { b'y' }),
                        UartRxAccept::Accepted {
                            due_tick: Some(tick + 690)
                        }
                    );
                }
                3000 | 6000 => b.drive_gpio(0, Some(false)).unwrap(),
                3500 => b.drive_gpio(0, None).unwrap(),
                _ => (),
            }
        }
        (
            b.snapshot(),
            b.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 9),
            b.soc_mut().bus_mut().take_pad_edges(),
        )
    };
    let reference = run(0);
    for chunk in [1, 7, 1009, 7000] {
        assert_eq!(run(chunk), reference);
    }
    let (_, frames, edges) = reference;
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"xy"
    );
    for (frame, start) in frames.iter().zip([1000, 4000]) {
        assert_eq!(frame.end.0, start + 2 * 690 + 5);
    }
    let led: Vec<_> = edges
        .iter()
        .filter(|e| e.port == PortId::C && e.pin == 13)
        .map(|e| (e.tick.0, e.level))
        .collect();
    assert_eq!(led, [(3006, true), (6006, false)]);
}
