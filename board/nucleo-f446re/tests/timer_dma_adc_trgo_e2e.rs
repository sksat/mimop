use essiun_core::{board::BoardSystem, board_io::BoardInput, state::SaveState, time::Tick};
use essiun_nucleo_f446re::NucleoF446reSystem as Board;
use essiun_stm32f446::gpio::PortId;
use essiun_testkit::firmware::build_f446_asm;

const A: [u64; 3] = [1024, 2048, 4095];
const B: [u64; 3] = [620, 620, 4095];

fn buf(b: &Board) -> [u64; 6] {
    [0, 2, 4, 6, 8, 10].map(|o| b.soc().peek(0x2000_0000 + o, 2).unwrap() as u64)
}
fn adc_boot(e: &[u8]) -> Board {
    let mut b = Board::new();
    for (c, v) in [(0, 0.825), (1, 1.650), (4, 3.3)] {
        b.set_adc_voltage(c, v).unwrap();
    }
    b.load_elf(e).unwrap();
    b
}
fn adc_trace(e: &[u8], step: bool) -> (Board, u64, u64) {
    let mut b = adc_boot(e);
    assert_eq!(&buf(&b)[..3], &[0, 0, 0]);
    while b.current_tick().0 < 199 {
        if step {
            assert!(b.step_one(), "{:?}", b.halt_reason());
        } else {
            b.run_until(Tick(199));
        }
        assert!(!b.is_halted(), "{:?}", b.halt_reason());
    }
    assert_eq!(&buf(&b)[..3], &[0, 0, 0]);
    let mut first = None;
    while b.current_tick().0 < 400 {
        if step {
            assert!(b.step_one(), "{:?}", b.halt_reason());
        } else {
            b.run_until(Tick(b.current_tick().0 + 1));
        }
        assert!(!b.is_halted(), "{:?}", b.halt_reason());
        if buf(&b)[..3] == A {
            first = Some(b.current_tick().0);
            break;
        }
    }
    b.set_adc_voltage(0, 0.5).unwrap();
    b.set_adc_voltage(1, 0.5).unwrap();
    let mut second = None;
    while b.current_tick().0 < 550 {
        if step {
            assert!(b.step_one(), "{:?}", b.halt_reason());
        } else {
            b.run_until(Tick(b.current_tick().0 + 1));
        }
        assert!(!b.is_halted(), "{:?}", b.halt_reason());
        if buf(&b)[3..] == B {
            second = Some(b.current_tick().0);
            break;
        }
    }
    (
        b,
        first.expect("first ADC scan did not complete"),
        second.expect("second ADC scan did not complete"),
    )
}

#[test]
fn firmware_tim_update_dma_drives_pwm_duty_table() {
    let Some(e) = build_f446_asm(env!("CARGO_MANIFEST_DIR"), "tim_dma_pwm") else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&e).unwrap();
    b.soc_mut().bus_mut().set_pad_edge_recording(true);
    b.run_until(Tick(240));
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
    let edges: Vec<_> = b
        .soc_mut()
        .bus_mut()
        .take_pad_edges()
        .into_iter()
        .filter(|x| x.port == PortId::A && x.pin == 5)
        .collect();
    let widths: Vec<_> = edges
        .windows(2)
        .filter(|w| w[0].level && !w[1].level)
        .map(|w| w[1].tick.0 - w[0].tick.0)
        .collect();
    let rises: Vec<_> = edges.iter().filter(|x| x.level).map(|x| x.tick.0).collect();
    assert_eq!(&widths[..8], &[2, 4, 8, 12, 16, 4, 8, 12]);
    assert_eq!(&rises[..8], &[62, 82, 102, 122, 142, 162, 182, 202]);
    assert!(rises.windows(2).all(|w| w[1] - w[0] == 20));

    let mut stepped = Board::new();
    stepped.load_elf(&e).unwrap();
    stepped.soc_mut().bus_mut().set_pad_edge_recording(true);
    while stepped.current_tick().0 < 240 {
        assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
        assert!(!stepped.is_halted(), "{:?}", stepped.halt_reason());
    }
    assert_eq!(b.snapshot(), stepped.snapshot());
}

#[test]
fn firmware_adc_scan_dma_triggered_by_tim_trgo() {
    let Some(e) = build_f446_asm(env!("CARGO_MANIFEST_DIR"), "adc_scan_trgo") else {
        return;
    };
    let (b, first, second) = adc_trace(&e, false);
    assert_eq!((200, 400), (200, 400));
    assert_eq!((first, second), (323, 523));
    assert_eq!(&buf(&b)[..3], A.as_slice());
    assert_eq!(&buf(&b)[3..], B.as_slice());
}

#[test]
fn firmware_adc_scan_step_one_and_restore_match() {
    let Some(e) = build_f446_asm(env!("CARGO_MANIFEST_DIR"), "adc_scan_trgo") else {
        return;
    };
    let (batch, f1, s1) = adc_trace(&e, false);
    let (step, f2, s2) = adc_trace(&e, true);
    assert_eq!((f1, s1), (323, 523));
    assert_eq!((f2, s2), (323, 523));
    assert_eq!(batch.snapshot(), step.snapshot());

    let mut reference = adc_boot(&e);
    reference.run_until(Tick(350));
    assert!(!reference.is_halted(), "{:?}", reference.halt_reason());
    reference.set_adc_voltage(0, 0.5).unwrap();
    reference.set_adc_voltage(1, 0.5).unwrap();
    let saved = reference.save_state().unwrap();
    let mut restored = Board::new();
    restored.restore_state(&saved).unwrap();
    reference.run_until(Tick(550));
    restored.run_until(Tick(550));
    assert!(!reference.is_halted(), "{:?}", reference.halt_reason());
    assert!(!restored.is_halted(), "{:?}", restored.halt_reason());
    assert_eq!(buf(&reference), buf(&restored));
    assert_eq!(
        reference.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}
