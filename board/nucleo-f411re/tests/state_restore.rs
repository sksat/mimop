use essiun_core::{
    board::{BoardControl, BoardSystem},
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use essiun_nucleo_f411re::NucleoF411reSystem;

#[test]
fn host_inputs_round_trip() {
    let mut board = NucleoF411reSystem::new();
    board.drive_gpio(2, Some(true)).unwrap();
    board.set_button("B1", true).unwrap();
    board.set_adc_voltage(4, 1.234).unwrap();
    BoardControl::push_uart_rx_paced(&mut board, 0, b'A');
    let bytes = board.save_state().unwrap();
    println!("Nucleo-F411RE saved bytes: {}", bytes.len());
    let mut restored = NucleoF411reSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.external_gpio_drive(), board.external_gpio_drive());
    assert_eq!(restored.host_adc_millivolts(4), Some(1234));
    assert_eq!(restored.fork().unwrap().save_state().unwrap(), bytes);
    BoardSystem::run_until(&mut board, Tick(3));
    BoardSystem::run_until(&mut restored, Tick(3));
    assert_eq!(restored.save_state().unwrap(), board.save_state().unwrap());
}

fn firmware_continuity(
    elf: &[u8],
    name: &str,
    checkpoint: Option<u64>,
) -> (
    essiun_stm32f411::snapshot::Stm32f411Snapshot,
    Vec<essiun_stm32f411::bus::PadEdge>,
    Vec<essiun_stm32f411::usart::TxFrame>,
) {
    use essiun_stm32f411::gpio::PortId;
    let end = if name == "capture_demo" {
        58_000
    } else if name == "adc_demo" {
        3_000
    } else {
        2_000
    };
    let mut board = NucleoF411reSystem::new();
    if name == "adc_demo" {
        for (ch, volts) in [(0, 0.825), (1, 1.650), (4, 3.3)] {
            board.set_adc_voltage(ch, volts).unwrap();
        }
    }
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    let mut edges = Vec::new();
    let mut frames = Vec::new();
    let mut points = vec![end];
    if name == "capture_demo" {
        points.extend([5_000, 20_000, 40_000]);
    }
    if let Some(tick) = checkpoint {
        points.push(tick);
    }
    points.sort_unstable();
    points.dedup();
    for tick in points {
        while board.current_tick().0 < tick {
            let next = if checkpoint.is_some() {
                (board.current_tick().0 + 137).min(tick)
            } else {
                tick
            };
            board.run_until(Tick(next));
        }
        assert!(
            !board.is_halted(),
            "{name} at {tick}: {:?}",
            board.halt_reason()
        );
        if name == "capture_demo" {
            let level = match tick {
                5_000 => Some(true),
                20_000 => Some(false),
                40_000 => Some(true),
                _ => None,
            };
            if let Some(level) = level {
                board.drive_gpio(0, Some(level)).unwrap();
            }
        }
        if checkpoint == Some(tick) {
            if name == "adc_demo" && tick == 100 {
                assert!(board.snapshot().adc.next_event().is_some());
            }
            if name == "pwm_led" && tick == 150 {
                assert!(board.snapshot().tim[1].output(0).is_some());
            }
            if name == "capture_demo" && tick == 5_000 {
                assert_ne!(board.snapshot().tim[1].peek(0x10) & 2, 0);
            }
            edges.extend(board.soc_mut().bus_mut().take_pad_edges());
            frames.extend(board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2));
            let bytes = board.save_state().unwrap();
            let mut restored = NucleoF411reSystem::new();
            restored.restore_state(&bytes).unwrap();
            assert_eq!(restored.save_state().unwrap(), bytes, "{name} at {tick}");
            board = restored;
            board.soc_mut().bus_mut().set_pad_edge_recording(true);
        }
    }
    edges.extend(board.soc_mut().bus_mut().take_pad_edges());
    frames.extend(board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2));
    (board.snapshot(), edges, frames)
}

#[test]
fn adc_pwm_and_capture_firmware_continue_after_many_restores() {
    for (name, checkpoints) in [
        ("adc_demo", &[100, 200, 300, 500, 900, 1_700][..]),
        ("pwm_led", &[50, 150, 350, 700, 1_200][..]),
        (
            "capture_demo",
            &[100, 4_999, 5_000, 5_001, 20_000, 40_000, 40_001][..],
        ),
    ] {
        let Some(elf) = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), name)
        else {
            continue;
        };
        let reference = firmware_continuity(&elf, name, None);
        for &tick in checkpoints {
            let actual = firmware_continuity(&elf, name, Some(tick));
            assert_eq!(actual.1, reference.1, "edges: {name} at {tick}");
            assert_eq!(actual.2, reference.2, "TX: {name} at {tick}");
            assert_eq!(actual.0, reference.0, "snapshot: {name} at {tick}");
        }
    }
}
