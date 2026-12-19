use essiun_core::{board::BoardSystem, board_io::BoardInput, state::SaveState, time::Tick};
use essiun_nucleo_f411re::NucleoF411reSystem as Board;
use essiun_stm32f411::gpio::PortId;
use essiun_testkit::firmware::build_m4_asm;

const PWM_PERIOD: u64 = 20;
const ADC_TRGO_TICKS: [u64; 2] = [200, 400];
const ADC_VALUES_A: [u64; 3] = [1024, 2048, 4095];
const ADC_VALUES_B: [u64; 3] = [620, 620, 4095];

fn pwm_trace(elf: &[u8], step: bool) -> (Vec<u64>, Vec<u64>, Board) {
    let mut board = Board::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    while board.current_tick().0 < 240 {
        if step {
            assert!(board.step_one(), "{:?}", board.halt_reason());
        } else {
            board.run_until(Tick(240));
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
    }
    let edges: Vec<_> = board
        .soc_mut()
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|e| e.port == PortId::A && e.pin == 5)
        .collect();
    let widths = edges
        .windows(2)
        .filter(|w| w[0].level && !w[1].level)
        .map(|w| w[1].tick.0 - w[0].tick.0)
        .collect();
    let rises = edges.iter().filter(|e| e.level).map(|e| e.tick.0).collect();
    (widths, rises, board)
}

fn boot_adc(elf: &[u8]) -> Board {
    let mut board = Board::new();
    board.set_adc_voltage(0, 0.825).unwrap();
    board.set_adc_voltage(1, 1.650).unwrap();
    board.set_adc_voltage(4, 3.3).unwrap();
    board.load_elf(elf).unwrap();
    board
}

fn adc_buf(board: &Board) -> [u64; 6] {
    [0, 2, 4, 6, 8, 10].map(|o| board.soc().peek(0x2000_0000 + o, 2).unwrap() as u64)
}

fn adc_run(elf: &[u8], step: bool) -> (Board, u64, u64, u64) {
    let mut board = boot_adc(elf);
    assert_eq!(&adc_buf(&board)[..3], &[0, 0, 0]);
    while board.current_tick().0 < 199 {
        if step {
            assert!(board.step_one(), "{:?}", board.halt_reason());
        } else {
            board.run_until(Tick(199));
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
    }
    assert_eq!(&adc_buf(&board)[..3], &[0, 0, 0]);
    let mut first_end = None;
    while board.current_tick().0 < 400 {
        if step {
            assert!(board.step_one(), "{:?}", board.halt_reason());
        } else {
            board.run_until(Tick(board.current_tick().0 + 1));
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        if adc_buf(&board)[..3] == ADC_VALUES_A {
            first_end = Some(board.current_tick().0);
            break;
        }
    }
    let first_end = first_end.expect("first ADC scan did not complete");
    board.set_adc_voltage(0, 0.5).unwrap();
    board.set_adc_voltage(1, 0.5).unwrap();
    let mut second_end = None;
    while board.current_tick().0 < 550 {
        if step {
            assert!(board.step_one(), "{:?}", board.halt_reason());
        } else {
            board.run_until(Tick(board.current_tick().0 + 1));
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        if adc_buf(&board)[3..] == ADC_VALUES_B {
            second_end = Some(board.current_tick().0);
            break;
        }
    }
    let second_end = second_end
        .unwrap_or_else(|| panic!("second ADC scan did not complete at {:?}", adc_buf(&board)));
    (board, first_end, second_end, 0)
}

#[test]
fn firmware_tim_update_dma_drives_pwm_duty_table() {
    let Some(elf) = build_m4_asm(env!("CARGO_MANIFEST_DIR"), "tim_dma_pwm") else {
        return;
    };
    let (widths, rises, fast) = pwm_trace(&elf, false);
    let (stepped, step_rises, stepped_board) = pwm_trace(&elf, true);
    assert_eq!(&widths[..8], &[2, 4, 8, 12, 16, 4, 8, 12]);
    assert_eq!(&rises[..8], &[62, 82, 102, 122, 142, 162, 182, 202]);
    assert!(rises.windows(2).all(|w| w[1] - w[0] == PWM_PERIOD));
    assert_eq!(widths, stepped);
    assert_eq!(rises, step_rises);
    assert_eq!(fast.snapshot(), stepped_board.snapshot());

    let mut restored = Board::new();
    let mut reference = Board::new();
    reference.load_elf(&elf).unwrap();
    reference.soc_mut().bus_mut().set_pad_edge_recording(true);
    reference.run_until(Tick(73));
    assert!(!reference.is_halted(), "{:?}", reference.halt_reason());
    let state = reference.save_state().unwrap();
    restored.restore_state(&state).unwrap();
    reference.soc_mut().bus_mut().take_pad_edges();
    restored.soc_mut().bus_mut().set_pad_edge_recording(true);
    reference.run_until(Tick(240));
    restored.run_until(Tick(240));
    assert!(!reference.is_halted(), "{:?}", reference.halt_reason());
    assert!(!restored.is_halted(), "{:?}", restored.halt_reason());
    assert_eq!(
        reference.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}

#[test]
fn firmware_adc_scan_dma_triggered_by_tim_trgo() {
    let Some(elf) = build_m4_asm(env!("CARGO_MANIFEST_DIR"), "adc_scan_trgo") else {
        return;
    };
    let (board, first_end, second_end, _) = adc_run(&elf, false);
    assert_eq!(ADC_TRGO_TICKS, [200, 400]);
    assert_eq!((first_end, second_end), (323, 523));
    assert_eq!(&adc_buf(&board)[3..], ADC_VALUES_B.as_slice());
}

#[test]
fn firmware_adc_scan_step_one_matches_run_until_and_restore() {
    let Some(elf) = build_m4_asm(env!("CARGO_MANIFEST_DIR"), "adc_scan_trgo") else {
        return;
    };
    let (batch, batch_first_end, batch_second_end, _) = adc_run(&elf, false);
    let (step, step_first_end, step_second_end, _) = adc_run(&elf, true);
    assert_eq!((batch_first_end, batch_second_end), (323, 523));
    assert_eq!((step_first_end, step_second_end), (323, 523));
    assert_eq!(batch.snapshot(), step.snapshot());

    let mut reference = boot_adc(&elf);
    reference.run_until(Tick(350));
    assert!(!reference.is_halted(), "{:?}", reference.halt_reason());
    reference.set_adc_voltage(0, 0.5).unwrap();
    reference.set_adc_voltage(1, 0.5).unwrap();
    let state = reference.save_state().unwrap();
    let mut restored = Board::new();
    restored.restore_state(&state).unwrap();
    reference.run_until(Tick(550));
    restored.run_until(Tick(550));
    assert!(!reference.is_halted(), "{:?}", reference.halt_reason());
    assert!(!restored.is_halted(), "{:?}", restored.halt_reason());
    assert_eq!(adc_buf(&reference), adc_buf(&restored));
    assert_eq!(
        reference.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}
